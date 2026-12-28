//! Writes down what happens, so that a player can attach it to a report of a problem.
//!
//! The file is `Imp2Plus-log.txt` in the game folder, or in `%LOCALAPPDATA%\Imp2Plus` if Windows doesn't let the game
//! write there. It holds the last few sessions.
//!
//! Reports are public. So nothing that is written here may contain a name, an address on a network, a path, or a text
//! that a player can have typed: only numbers, names of DLLs, and texts that are fixed in the code.
//!
//! Writing works from any thread and in the middle of a crash. It needs neither the heap nor a lock, and if there is
//! no file, it does nothing.

use alloc::vec;
use alloc::vec::Vec;
use core::ffi::{CStr, c_char};
use core::fmt::{self, Write};
use core::sync::atomic::{AtomicIsize, AtomicU32, Ordering::Relaxed};

use crate::win32::*;

const FOLDER: &str = "\\Imp2Plus";
const NAME: &str = "\\Imp2Plus-log.txt";

/// When the file is larger than this at the start, only its end is kept.
const LARGE: u32 = 512 * 1024;
const KEPT: u32 = 256 * 1024;
/// The most that one session writes, except for how it ends.
const MOST: u32 = 1024 * 1024;

/// How long a path can be here.
const PATH: u32 = 1024;
const NO_FILE: Handle = -1;

static FILE: AtomicIsize = AtomicIsize::new(NO_FILE);
/// How many bytes this session has written.
static WRITTEN: AtomicU32 = AtomicU32::new(0);

/// Writes a line, like `println!`.
macro_rules! log {
    ($($text:tt)*) => { $crate::log::write(format_args!($($text)*)) };
}
pub(crate) use log;

/// A line on its way to the file. What doesn't fit is left out.
struct Line {
    bytes: [u8; 600],
    length: usize,
}

impl Write for Line {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        for byte in text.bytes() {
            // Two bytes are for the end of the line.
            if self.length < self.bytes.len() - 2 {
                self.bytes[self.length] = if matches!(byte, b' '..=b'~') { byte } else { b'?' };
                self.length += 1;
            }
        }
        Ok(())
    }
}

/// Writes a line that starts with the time and the number of the process.
pub fn write(text: fmt::Arguments) {
    let file = FILE.load(Relaxed);
    if file == NO_FILE || WRITTEN.load(Relaxed) > MOST {
        return;
    }
    // The caller can be in the place of one of Windows' functions, whose error the game looks at.
    let error = GetLastError();
    let mut time = [0; 8];
    GetLocalTime(&mut time);
    let [_, _, _, _, hour, minute, second, _] = time;
    let mut line = Line { bytes: [0; 600], length: 0 };
    let _ = write!(line, "{hour:02}:{minute:02}:{second:02} {} {text}", GetCurrentProcessId());
    line.bytes[line.length] = b'\r';
    line.bytes[line.length + 1] = b'\n';
    let mut done = 0;
    // SAFETY: the line has this length. Windows adds each line in one piece, also if two copies of the game run.
    unsafe { WriteFile(file, line.bytes.as_ptr(), line.length as u32 + 2, &mut done, 0) };
    WRITTEN.fetch_add(done, Relaxed);
    SetLastError(error);
}

/// Lets the next lines be written even if this session has written a lot: they say how it ends.
pub fn make_room() {
    WRITTEN.store(0, Relaxed);
}

/// Counts something that can happen many times a second. Returns the number if it is worth a line: the 1st, 2nd, 4th,
/// 8th time and so on. `what` is any number that stands for it, such as an address.
pub fn count(what: usize) -> Option<u32> {
    // Two things can share a place in the list. The numbers are then too high, and a line can be left out.
    static COUNTS: [AtomicU32; 509] = [const { AtomicU32::new(0) }; 509];
    let times = COUNTS[what % COUNTS.len()].fetch_add(1, Relaxed).wrapping_add(1);
    times.is_power_of_two().then_some(times)
}

/// Opens the file and writes about the PC. `dll` is this DLL.
pub fn open(dll: Handle) {
    let mut path = vec![0; PATH as usize];
    // SAFETY: the memory has the size that is passed.
    let length = unsafe { GetModuleFileNameW(dll, path.as_mut_ptr(), PATH) } as usize;
    path.truncate(path[..length].iter().rposition(|&c| c == u16::from(b'\\')).unwrap_or(0));
    if let Some(file) = open_in(path).or_else(open_in_own_folder) {
        FILE.store(file, Relaxed);
        describe_system();
    }
}

fn open_in_own_folder() -> Option<Handle> {
    let mut path = vec![0; PATH as usize];
    let variable: Vec<u16> = "LOCALAPPDATA\0".encode_utf16().collect();
    // SAFETY: the name ends with a nul, and the memory has the size that is passed.
    let length = unsafe { GetEnvironmentVariableW(variable.as_ptr(), path.as_mut_ptr(), PATH) };
    // If there is not enough memory, this is the size that it needs.
    if length == 0 || length >= PATH {
        return None;
    }
    path.truncate(length as usize);
    path.extend(FOLDER.encode_utf16());
    // SAFETY: the path ends with a nul.
    unsafe { CreateDirectoryW([&path[..], &[0]].concat().as_ptr(), 0) };
    open_in(path)
}

/// Opens the file in a folder, if Windows lets the game write there.
fn open_in(mut path: Vec<u16>) -> Option<Handle> {
    path.extend(NAME.encode_utf16());
    path.push(0);
    shorten(&path);
    // SAFETY: the path ends with a nul, and the memory has the size that is passed.
    unsafe {
        let file = CreateFileW(path.as_ptr(), FILE_APPEND_DATA, FILE_SHARE_ALL, 0, OPEN_ALWAYS, 0, 0);
        if file == NO_FILE {
            return None;
        }
        // For a program as old as the game, Windows can put the file elsewhere without a word: in a folder named
        // VirtualStore, where nobody would find it.
        let mut place = vec![0; PATH as usize];
        let length = GetFinalPathNameByHandleW(file, place.as_mut_ptr(), PATH, 0).min(PATH);
        let elsewhere: Vec<u16> = "\\VirtualStore\\".encode_utf16().collect();
        if place[..length as usize].windows(elsewhere.len()).any(|part| part == elsewhere) {
            CloseHandle(file);
            return None;
        }
        Some(file)
    }
}

/// Cuts off the start of a large file. Does nothing while another copy of the game has it open.
fn shorten(path: &[u16]) {
    // SAFETY: the path ends with a nul, and the memory has the size that is passed.
    unsafe {
        let file = CreateFileW(path.as_ptr(), GENERIC_READ_WRITE, FILE_SHARE_READ, 0, OPEN_EXISTING, 0, 0);
        if file == NO_FILE {
            return;
        }
        let none = core::ptr::null_mut();
        if SetFilePointer(file, 0, none, FILE_END) > LARGE {
            let mut rest = vec![0; KEPT as usize];
            let mut done = 0;
            SetFilePointer(file, -(KEPT as i32), none, FILE_END);
            ReadFile(file, rest.as_mut_ptr(), KEPT, &mut done, 0);
            rest.truncate(done as usize);
            let first_line = rest.iter().position(|&byte| byte == b'\n').map_or(0, |end| end + 1);
            let rest = &rest[first_line..];
            SetFilePointer(file, 0, none, FILE_BEGIN);
            WriteFile(file, rest.as_ptr(), rest.len() as u32, &mut done, 0);
            SetEndOfFile(file);
        }
        CloseHandle(file);
    }
}

fn describe_system() {
    let mut time = [0; 8];
    GetLocalTime(&mut time);
    let [year, month, _, day, ..] = time;
    log!("==== Imp2Plus {}, {year}-{month:02}-{day:02} ====", env!("CARGO_PKG_VERSION"));
    let (mut major, mut minor, mut build) = (0, 0, 0);
    // The better known functions name an older Windows if the game runs in a compatibility mode.
    RtlGetNtVersionNumbers(&mut major, &mut minor, &mut build);
    let build = build & 0xffff; // The highest bits say which kind of build it is.
    let (mut dep, mut permanent) = (0, 0);
    let mut layers = [0; 200];
    // SAFETY: the names are C strings, the memory has the size that is passed, less one for a nul, and the function
    // has this type.
    unsafe {
        GetProcessDEPPolicy(GetCurrentProcess(), &mut dep, &mut permanent);
        GetEnvironmentVariableA(c"__COMPAT_LAYER".as_ptr(), layers.as_mut_ptr(), 199);
        let dep = if dep & 1 == 0 { "off" } else { "on" };
        let layers = text_in(&layers);
        log!("Windows {major}.{minor}.{build}, DEP {dep}, compatibility modes: {layers}");
        let wine = GetProcAddress(GetModuleHandleA(c"ntdll.dll".as_ptr()), c"wine_get_version".as_ptr());
        if wine != 0 {
            let wine: extern "C" fn() -> *const c_char = core::mem::transmute(wine);
            log!("Wine {}", CStr::from_ptr(wine()).to_str().unwrap_or_default());
        }
    }
}

/// Writes about the monitors.
pub fn describe_displays() {
    for number in 0.. {
        // SAFETY: both are plain values, for which zeros are fine. The names are C strings.
        unsafe {
            let mut display: DisplayDevice = core::mem::zeroed();
            display.size = size_of::<DisplayDevice>() as u32;
            if EnumDisplayDevicesA(core::ptr::null(), number, &mut display, 0) == 0 {
                break;
            }
            if display.flags & DISPLAY_DEVICE_ACTIVE == 0 {
                continue;
            }
            let mut mode: DisplayMode = core::mem::zeroed();
            mode.size = size_of::<DisplayMode>() as u16;
            EnumDisplaySettingsA(display.name.as_ptr(), ENUM_CURRENT_SETTINGS, &mut mode);
            let DisplayMode { x, y, width, height, bits_per_pixel, frequency, .. } = mode;
            let card = text_in(&display.card);
            log!("monitor {width}x{height} at {x},{y}, {bits_per_pixel} bits, {frequency} Hz, on {card}");
        }
    }
}

/// The text in some memory, up to the nul.
fn text_in(memory: &[u8]) -> &str {
    CStr::from_bytes_until_nul(memory).ok().and_then(|text| text.to_str().ok()).unwrap_or("?")
}
