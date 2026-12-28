//! What the standard library or a C runtime would normally provide: the entry point, memory
//! allocation, the panic handler and the memory routines the compiler calls.

use core::alloc::{GlobalAlloc, Layout};
use core::arch::asm;
use core::ffi::{c_char, c_void};
use core::panic::PanicInfo;

use crate::log::log;
use crate::win32::{GetProcessHeap, Handle, HeapAlloc, HeapFree, HeapReAlloc};

const DLL_PROCESS_DETACH: u32 = 0;
const DLL_PROCESS_ATTACH: u32 = 1;
const HEAP_ZERO_MEMORY: u32 = 8;

/// The entry point the linker expects in a DLL. When Windows unloads the DLL, `process_ends` is 0 if the game goes
/// on.
#[unsafe(no_mangle)]
extern "system" fn _DllMainCRTStartup(instance: Handle, reason: u32, process_ends: usize) -> i32 {
    match reason {
        DLL_PROCESS_ATTACH => crate::attach(instance),
        DLL_PROCESS_DETACH if process_ends != 0 => crate::crash::ended(),
        _ => {}
    }
    1
}

struct ProcessHeap;

// SAFETY: the process heap returns blocks aligned to 8 bytes, which covers every type used here;
// a request for more is refused.
unsafe impl GlobalAlloc for ProcessHeap {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if layout.align() > 8 {
            return core::ptr::null_mut();
        }
        HeapAlloc(GetProcessHeap(), 0, layout.size())
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if layout.align() > 8 {
            return core::ptr::null_mut();
        }
        HeapAlloc(GetProcessHeap(), HEAP_ZERO_MEMORY, layout.size())
    }

    unsafe fn dealloc(&self, block: *mut u8, _layout: Layout) {
        // SAFETY: the caller passes a block from this allocator.
        unsafe { HeapFree(GetProcessHeap(), 0, block) };
    }

    unsafe fn realloc(&self, block: *mut u8, _layout: Layout, new_size: usize) -> *mut u8 {
        // SAFETY: the caller passes a block from this allocator.
        unsafe { HeapReAlloc(GetProcessHeap(), 0, block, new_size) }
    }
}

#[global_allocator]
static HEAP: ProcessHeap = ProcessHeap;

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    // Without the message: if it is about a text, it has that text in it.
    if let Some(place) = info.location() {
        let file = place.file().rsplit(['/', '\\']).next().unwrap_or_default();
        log!("Imp2Plus failed in {file}, line {}", place.line());
    }
    // SAFETY: raises an exception, so the game crashes here instead of running on in a bad state.
    unsafe { asm!("ud2", options(noreturn)) }
}

/// Tells Microsoft-style linkers that the program uses floating point.
#[unsafe(no_mangle)]
static _fltused: i32 = 0;

#[unsafe(no_mangle)]
unsafe extern "C" fn memcpy(to: *mut c_void, from: *const c_void, n: usize) -> *mut c_void {
    // SAFETY: the caller guarantees both ranges. The compiler reserves esi, so it is swapped in.
    unsafe {
        asm!("xchg esi, {from}", "rep movsb", "xchg esi, {from}", from = inout(reg) from => _,
            inout("edi") to => _, inout("ecx") n => _, options(nostack, preserves_flags));
    }
    to
}

#[unsafe(no_mangle)]
unsafe extern "C" fn memmove(to: *mut c_void, from: *const c_void, n: usize) -> *mut c_void {
    if (to as usize).wrapping_sub(from as usize) >= n {
        // SAFETY: copying upwards never overwrites bytes that are still to be read.
        return unsafe { memcpy(to, from, n) };
    }
    // SAFETY: the caller guarantees both ranges, and n > 0 here.
    unsafe {
        asm!("xchg esi, {from}", "std", "rep movsb", "cld", "xchg esi, {from}",
            from = inout(reg) from.byte_add(n - 1) => _, inout("edi") to.byte_add(n - 1) => _,
            inout("ecx") n => _, options(nostack));
    }
    to
}

#[unsafe(no_mangle)]
unsafe extern "C" fn memset(to: *mut c_void, value: i32, n: usize) -> *mut c_void {
    // SAFETY: the caller guarantees the range.
    unsafe {
        asm!("rep stosb", inout("edi") to => _, inout("ecx") n => _, in("al") value as u8,
            options(nostack, preserves_flags));
    }
    to
}

#[unsafe(no_mangle)]
unsafe extern "C" fn strlen(text: *const c_char) -> usize {
    let mut left = usize::MAX;
    // SAFETY: the caller guarantees that there is a nul, where this stops. The compiler could turn a loop into
    // a call of this very function.
    unsafe {
        asm!("repne scasb", inout("edi") text => _, inout("ecx") left, in("al") 0u8,
            options(nostack, readonly));
    }
    !left - 1
}

#[unsafe(no_mangle)]
unsafe extern "C" fn memcmp(a: *const c_void, b: *const c_void, n: usize) -> i32 {
    for i in 0..n {
        // SAFETY: the caller guarantees both ranges.
        let (x, y) = unsafe { (*a.cast::<u8>().add(i), *b.cast::<u8>().add(i)) };
        if x != y {
            return i32::from(x) - i32::from(y);
        }
    }
    0
}
