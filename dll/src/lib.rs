//! `Imp2Plus.dll`: makes Imperialism II (GOG release, exe built 1999-06-04) use the monitor's own
//! resolution in fullscreen.
//!
//! The patched game exe loads this DLL early in startup. The DLL:
//!  - makes Windows report the monitor's real resolution, whatever the display scaling is,
//!  - switches on the game's built-in windowed mode (flag byte at 0x759880), in which the game leaves the
//!    display's resolution alone, and makes the window cover the whole monitor,
//!  - lets the game keep its original 800x600 layout, but redirects its window drawing into back
//!    buffers of the original size and shows them scaled to the monitor,
//!  - translates window sizes and mouse coordinates between the real size and 800x600,
//!  - makes the map fill a monitor that is wider or taller than 4:3 (see `map.rs`),
//!  - shows the materials that a builder can use in the builder's panel (see `builder.rs`),
//!  - shows the whole picture of a regiment that attacks to the left (see `battle.rs`),
//!  - lets the game draw its map where Windows' Data Execution Prevention is on (see `compiled.rs`),
//!  - shows the host of a multiplayer game all addresses that a guest can use (see `address.rs`, `firewall.rs`,
//!    `networks.rs` and `internet.rs`),
//!  - lets players connect whose router is wrong about its address (see `router.rs`),
//!  - starts the map's own music when the map opens, and plays only the track that the game asks for (see
//!    `music.rs`),
//!  - lets the processor rest while the game waits for input (see `idle.rs`),
//!  - writes a log that helps to find the cause of a problem (see `log.rs`, `events.rs` and `crash.rs`).
//!
//! It hooks the game exe's import table and patches its code in memory, and does the same with DirectPlay's
//! part for the network; nothing outside the game process changes.
//!
//! The DLL uses neither the Rust standard library nor a C runtime, so it builds on any system with
//! only the Rust toolchain. Four things need library code that is not there, and fail to link: showing a
//! floating-point number as text (which `f64::clamp` does too), `format!` (use `write!`), local variables of
//! 4096 bytes or more (use `vec!`), and dividing 64-bit numbers.

#![no_std]

#[cfg(not(all(windows, target_arch = "x86")))]
compile_error!(
    "Imperialism II is a 32-bit Windows program: build this crate for i686-pc-windows-msvc. \
     `cargo build` in the folder above does that."
);

extern crate alloc;

mod address;
mod battle;
mod builder;
mod compiled;
mod crash;
mod events;
mod firewall;
mod frame;
mod hooks;
mod idle;
mod imports;
mod internet;
mod log;
mod map;
mod music;
mod networks;
mod router;
mod runtime;
mod scale;
mod state;
mod win32;
mod window;

use log::log;
use state::Global;
use win32::{DisableThreadLibraryCalls, GetCurrentThreadId, GetModuleHandleA, Handle, use_real_resolution};

const EXE_TIMESTAMP: u32 = 0x3757_fa06;
const EXE_IMAGE_SIZE: u32 = 0x003e_a000;

/// Set while the game runs in a window instead of changing the display's resolution. The shipped game
/// never sets it.
const WINDOWED_FLAG: usize = 0x0075_9880;

/// Base address of the game exe.
static EXE: Global<usize> = Global::new(0);
/// The game's main thread, which owns all its windows.
static MAIN_THREAD: Global<u32> = Global::new(0);

fn on_main() -> bool {
    GetCurrentThreadId() == MAIN_THREAD.get()
}

/// Called by Windows when the DLL is loaded or unloaded.
fn attach(instance: Handle) {
    DisableThreadLibraryCalls(instance);
    log::open(instance);
    // SAFETY: a null name asks for the exe itself.
    let exe = unsafe { GetModuleHandleA(core::ptr::null()) } as usize;
    // SAFETY: `exe` is the base of a loaded module.
    if !unsafe { is_supported_exe(exe) } {
        log!("this is not the exe that Imp2Plus was written for, so nothing is changed");
        return;
    }
    EXE.set(exe);
    MAIN_THREAD.set(GetCurrentThreadId());
    crash::install();
    use_real_resolution();
    // SAFETY: the exe has been checked, so this is the game's flag, a byte in its data section.
    unsafe { *(WINDOWED_FLAG as *mut u8) = 1 };
    let parts = [
        ("map", map::install()),
        ("builder", builder::install()),
        ("battle", battle::install()),
        ("compiled", compiled::install()),
        ("address", address::install()),
        ("router", router::install()),
        ("music", music::install()),
        ("idle", idle::install()),
        ("events", events::install()),
        ("hooks", hooks::install()),
        ("windows", frame::watch_for_windows()),
    ];
    for (name, _) in parts.iter().filter(|(_, in_place)| !in_place) {
        log!("not in place: {name}");
    }
    log!("{} of {} parts are in place", parts.iter().filter(|(_, in_place)| *in_place).count(), parts.len());
}

unsafe fn is_supported_exe(base: usize) -> bool {
    // SAFETY: the caller passes the base of a loaded module, whose headers are mapped.
    unsafe {
        let nt = imports::nt_headers(base);
        imports::read_u32(nt + 0x08) == EXE_TIMESTAMP
            && imports::read_u32(nt + 0x50) == EXE_IMAGE_SIZE
            && imports::read_u32(nt + 0x34) as usize == base
    }
}
