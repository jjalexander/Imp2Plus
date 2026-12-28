//! Writes down where the game crashes or hangs, and how it ends.
//!
//! Windows calls `on_exception` for each exception first, before the game can handle it. That matters because the game
//! has a few places that handle any exception and then go on or quit without a word. Windows calls `on_unhandled` if
//! nothing has handled it.
//!
//! When something is wrong, another thread can hold the lock of the heap or the one for loading DLLs. So nothing here
//! allocates memory then, or asks for a module or a function by its name.

use alloc::vec;
use core::arch::asm;
use core::ffi::{CStr, c_void};
use core::fmt::{self, Display, Formatter};
use core::ops::Range;
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};

use crate::events::State;
use crate::log::{self, log};
use crate::map::read;
use crate::scale::LAST_FLUSH;
use crate::win32::*;
use crate::{EXE, MAIN_THREAD, on_main};

/// The exceptions to write about. Others are part of the normal work of Windows' own DLLs.
const ACCESS_VIOLATION: u32 = 0xc000_0005;
const PRIVILEGED_INSTRUCTION: u32 = 0xc000_0096;
const STACK_OVERFLOW: u32 = 0xc000_00fd;
const HEAP_DAMAGED: u32 = 0xc000_0374;
const BREAKPOINT: u32 = 0x8000_0003;
const CPP: u32 = 0xe06d_7363;

/// The game's code, and its fixed data: its texts, and what describes the types of its C++ exceptions.
const GAME_CODE: Range<usize> = 0x0040_1000..0x006e_8a00;
pub const FIXED_DATA: Range<usize> = 0x006e_9000..0x0075_9400;

/// How much of the stack to look at, in values.
const DEPTH: usize = 8192;
/// How long the game can give no sign of life before that is worth a line, in seconds. Players soon close a game that
/// hangs.
const PATIENCE: u32 = 10;

/// The filter that was there before, the one of the game's C runtime.
static PREVIOUS: AtomicUsize = AtomicUsize::new(0);
/// The stack pointer of the exception that was reported last.
static REPORTED: AtomicUsize = AtomicUsize::new(0);
static CRASHED: AtomicBool = AtomicBool::new(false);

/// Watches for exceptions. Runs in the main thread.
pub fn install() {
    AddVectoredExceptionHandler(1, on_exception);
    if let Some(previous) = SetUnhandledExceptionFilter(on_unhandled) {
        PREVIOUS.store(previous as usize, Relaxed);
    }
    // When the stack is full, this much is left for the report.
    SetThreadStackGuarantee(&mut 0x8000);
}

unsafe extern "system" fn on_exception(exception: *const Exception) -> i32 {
    const CONTINUE: i32 = 0;
    static BUSY: AtomicBool = AtomicBool::new(false);
    // SAFETY: Windows passes valid pointers.
    let (record, registers) = unsafe { (&*(*exception).record, &*(*exception).registers) };
    // What tells it apart from others: its place, or the type of the game's C++ exception.
    let what = match record.code {
        ACCESS_VIOLATION..=PRIVILEGED_INSTRUCTION | STACK_OVERFLOW | HEAP_DAMAGED | BREAKPOINT => {
            record.address
        }
        CPP if FIXED_DATA.contains(&record.details[2]) => record.details[2],
        _ => return CONTINUE,
    };
    // An exception in the report itself must not start another one.
    if !BUSY.swap(true, Relaxed) {
        if log::count(what).is_some() {
            // Who handles the exception can look at the error of the function that failed.
            let error = GetLastError();
            // SAFETY: as above.
            unsafe { report(record, registers) };
            SetLastError(error);
        }
        BUSY.store(false, Relaxed);
    }
    CONTINUE
}

unsafe extern "system" fn on_unhandled(exception: *const Exception) -> i32 {
    // SAFETY: Windows passes valid pointers, and the filter has this type.
    unsafe {
        // What the previous filter does can fail too. One report is enough then.
        if !CRASHED.swap(true, Relaxed) {
            log::make_room();
            let (record, registers) = (&*(*exception).record, &*(*exception).registers);
            if REPORTED.load(Relaxed) != registers.esp {
                report(record, registers);
            }
            log!("the game crashed: nothing has handled this exception");
        }
        match PREVIOUS.load(Relaxed) {
            0 => 0,
            previous => core::mem::transmute::<usize, ExceptionFn>(previous)(exception),
        }
    }
}

/// # Safety
/// The parameters must come from Windows. The thread must be the one with the exception.
unsafe fn report(record: &ExceptionRecord, registers: &Registers) {
    let Registers { eax, ebx, ecx, edx, esi, edi, ebp, esp, eip, .. } = *registers;
    REPORTED.store(esp, Relaxed);
    log::make_room();
    let thread = if on_main() { "the main thread" } else { "another thread" };
    log!("exception {:08X} at {} in {thread}, {State}", record.code, Place(record.address));
    match (record.code, record.details) {
        (ACCESS_VIOLATION, [how, at, ..]) => {
            let how = match how {
                0 => "read",
                1 => "write",
                8 => "run",
                _ => "use",
            };
            log!("  it could not {how} {at:08X}");
        }
        // SAFETY: the description of the type is in the game's fixed data. It leads to the type's name.
        (CPP, [_, _, kind, ..]) if FIXED_DATA.contains(&kind) => unsafe {
            let name = CStr::from_ptr((read(read(read(kind + 0xc) + 4) + 4) + 8) as *const _);
            log!("  it is a C++ exception of type {}", name.to_str().unwrap_or("?"));
        },
        _ => {}
    }
    // In a DLL for the network, a register could hold an address.
    if GAME_CODE.contains(&eip) {
        log!("  eax {eax:X} ebx {ebx:X} ecx {ecx:X} edx {edx:X}");
        log!("  esi {esi:X} edi {edi:X} ebp {ebp:X} esp {esp:X}");
    }
    // SAFETY: the stack of this thread, from where it was at the exception.
    write_calls(unsafe { stack_from(esp) }.iter(), 40);
    log!("  other modules:{OtherModules}");
}

/// Writes which functions of the game are running in this thread.
pub fn trace_game() {
    let esp: usize;
    // SAFETY: only reads the register. The rest is the stack of this thread.
    let stack = unsafe {
        asm!("mov {}, esp", out(reg) esp, options(nomem, nostack, preserves_flags));
        stack_from(esp)
    };
    write_calls(stack.iter().filter(|at| GAME_CODE.contains(at)), 12);
}

/// The game ends normally, or after an exception that its C runtime has handled.
pub fn ended() {
    log::make_room();
    let mut code = 0;
    GetExitCodeProcess(GetCurrentProcess(), &mut code);
    if code == STILL_ACTIVE {
        // Wine knows the code only once the process is gone.
        log!("the game ended, exit code not known");
    } else {
        log!("the game ended, exit code {code:X}");
    }
    if code != 0 && !CRASHED.load(Relaxed) {
        trace_game();
    }
}

/* ------------------------------------------- the stack ------------------------------------------- */

/// How many values there are in a stack from this address on, up to `DEPTH`. The block of memory that the address is in
/// ends where the stack ends.
fn stack_size(from: usize) -> usize {
    query(from).map_or(0, |memory| ((memory.base + memory.size - from) / 4).min(DEPTH))
}

/// The part of this thread's stack that is in use, up to `DEPTH`.
///
/// # Safety
/// `esp` must be the thread's stack pointer, now or in a function that is still running.
unsafe fn stack_from(esp: usize) -> &'static [usize] {
    let start = esp.next_multiple_of(4);
    // SAFETY: `stack_size` has checked that this can be read, or it is 0 and the address is not used.
    unsafe { core::slice::from_raw_parts(start as *const usize, stack_size(start)) }
}

/// Writes the addresses in a stack that a function can return to, the last call first. The game has no list of its
/// functions' calls, and doesn't link them on the stack. So this takes each value that is the address of code after a
/// call. Some can be left over from earlier calls.
fn write_calls<'a>(stack: impl Iterator<Item = &'a usize>, most: usize) {
    let mut found = stack.copied().filter(|&at| is_after_call(at)).take(most);
    loop {
        let places: [Option<usize>; 6] = core::array::from_fn(|_| found.next());
        if places[0].is_none() {
            break;
        }
        log!("  called from{}", Places(&places));
    }
}

struct Places<'a>(&'a [Option<usize>]);

impl Display for Places<'_> {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        self.0.iter().flatten().try_for_each(|&at| write!(f, " {}", Place(at)))
    }
}

/// Whether this is an address in code, and the instruction before it is a call.
fn is_after_call(at: usize) -> bool {
    const LONGEST: usize = 7;
    let is_code = |memory: &MemoryInfo| memory.kind == MEM_IMAGE && memory.protect & ANY_EXECUTE != 0;
    if !query(at).is_some_and(|memory| is_code(&memory) && at - memory.base >= LONGEST) {
        return false;
    }
    // SAFETY: the memory can be read, from its start on.
    let byte = |back: usize| unsafe { *((at - back) as *const u8) };
    // A call of a fixed address, or one through a register or memory, whose length depends on the second byte.
    byte(5) == 0xe8
        || [2, 3, 4, 6, 7].into_iter().any(|length| {
            let form = byte(length - 1);
            let (mode, register) = (form >> 6, form & 7);
            let more = usize::from(mode != 3 && register == 4);
            let offset = match mode {
                0 if register == 5 => 4,
                1 => 1,
                2 => 4,
                _ => 0,
            };
            byte(length) == 0xff && form >> 3 & 7 == 2 && length == 2 + more + offset
        })
}

/* ------------------------------------------- modules ------------------------------------------- */

/// The block of memory that an address is in, if it can be read.
fn query(at: usize) -> Option<MemoryInfo> {
    let mut memory = MemoryInfo::default();
    let known = VirtualQuery(at, &mut memory, size_of::<MemoryInfo>()) != 0;
    (known && memory.state == MEM_COMMIT && memory.protect & (PAGE_NOACCESS | PAGE_GUARD) == 0)
        .then_some(memory)
}

/// Whether this many bytes of memory can be read.
pub fn can_read(at: usize, size: usize) -> bool {
    query(at).is_some_and(|memory| memory.base + memory.size - at >= size)
}

/// The file of a loaded exe or DLL, with its folder.
struct Module {
    path: [u16; 300],
    length: usize,
}

impl Module {
    fn at(base: usize) -> Self {
        let mut path = [0; 300];
        // SAFETY: the memory has the size that is passed.
        let length = unsafe { K32GetMappedFileNameW(GetCurrentProcess(), base, path.as_mut_ptr(), 300) };
        Self { path, length: length as usize }
    }

    fn parts(&self) -> impl DoubleEndedIterator<Item = &[u16]> {
        self.path[..self.length.min(300)].split(|&c| c == u16::from(b'\\'))
    }

    /// Whether it is in the folder of Windows. The overlays of graphics drivers are there too, but don't count.
    fn is_part_of_windows(&self) -> bool {
        let same = |c: u16, expected: u8| u8::try_from(c).is_ok_and(|c| c.eq_ignore_ascii_case(&expected));
        let starts_with = |part: &[u16], start: &[u8]| {
            part.len() >= start.len() && part.iter().zip(start).all(|(&c, &expected)| same(c, expected))
        };
        let name = self.parts().next_back().unwrap_or_default();
        self.parts().any(|part| part.len() == 7 && starts_with(part, b"windows"))
            && ![&b"nv"[..], b"amd", b"ati"].iter().any(|start| starts_with(name, start))
    }
}

/// The name without the folder, which can contain the player's name.
impl Display for Module {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        let name = self.parts().next_back().unwrap_or_default();
        char::decode_utf16(name.iter().copied()).try_for_each(|c| write!(f, "{}", c.unwrap_or('?')))
    }
}

/// An address in the code: only the number in the game's exe, which is always in the same place, or a DLL and the
/// distance from its start.
struct Place(usize);

impl Display for Place {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        match query(self.0).filter(|memory| memory.kind == MEM_IMAGE) {
            Some(memory) if memory.allocation == EXE.get() => write!(f, "{:X}", self.0),
            Some(memory) => write!(f, "{}+{:X}", Module::at(memory.allocation), self.0 - memory.allocation),
            None => write!(f, "{:X} (not in a module)", self.0),
        }
    }
}

/// The loaded DLLs that are not from Windows, such as overlays.
struct OtherModules;

impl Display for OtherModules {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        let mut at = 0;
        let mut memory = MemoryInfo::default();
        while VirtualQuery(at, &mut memory, size_of::<MemoryInfo>()) != 0 {
            if memory.kind == MEM_IMAGE && memory.base == memory.allocation {
                let module = Module::at(memory.base);
                if !module.is_part_of_windows() {
                    write!(f, " {module}")?;
                }
            }
            let Some(next) = memory.base.checked_add(memory.size) else { break };
            at = next;
        }
        Ok(())
    }
}

/* ------------------------------------------- hangs ------------------------------------------- */

/// Starts watching whether the game's main thread still does anything.
pub fn watch_for_hangs() {
    CloseHandle(start_thread(watch));
}

extern "system" fn watch(_: *mut c_void) -> u32 {
    let thread = OpenThread(THREAD_SUSPEND_RESUME | THREAD_GET_CONTEXT, 0, MAIN_THREAD.get());
    let mut stack = vec![0; DEPTH];
    let (mut last, mut silent) = (0, 0);
    // Overlays come in once there is a window that gets messages.
    Sleep(10_000);
    log!("other modules:{OtherModules}");
    loop {
        // This counts its own rounds, because time goes on while the PC sleeps.
        Sleep(1000);
        let now = LAST_FLUSH.load(Relaxed);
        if now != last {
            if silent >= PATIENCE {
                log!("the game goes on after {silent} seconds");
            }
            (last, silent) = (now, 0);
            continue;
        }
        silent += 1;
        // After a crash, Windows can show a message about it.
        if silent != PATIENCE || CRASHED.load(Relaxed) {
            continue;
        }
        // SAFETY: a plain structure, for which zeros are fine.
        let mut registers: Registers = unsafe { core::mem::zeroed() };
        registers.flags = CONTEXT_CONTROL | CONTEXT_INTEGER;
        let mut length = 0;
        // Until the thread goes on, this must not wait for anything that it can hold.
        if SuspendThread(thread) != u32::MAX {
            GetThreadContext(thread, &mut registers);
            length = stack_size(registers.esp);
            // SAFETY: this part of that thread's stack can be read, and there is room for it.
            unsafe {
                core::ptr::copy_nonoverlapping(registers.esp as *const usize, stack.as_mut_ptr(), length);
            }
            ResumeThread(thread);
        }
        log::make_room();
        log!("the game has not reacted for {silent} seconds, at {}, {State}", Place(registers.eip));
        write_calls(stack[..length].iter(), 40);
        log!("  other modules:{OtherModules}");
    }
}
