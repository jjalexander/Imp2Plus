//! Lets Windows run the code that the game makes out of some of its pictures.
//!
//! To draw parts of the map and the countries on the diplomacy map faster, the game turns their pictures into
//! machine code and runs that. The code is in ordinary memory from the game's heap. Where Windows' protection
//! called Data Execution Prevention (DEP) is on for the game, Windows doesn't run code from there and closes
//! the game as soon as it draws the map. So this makes the memory of each such picture executable once its
//! code is complete. The protection stays on for all other memory.

use crate::map::{read, redirect};
use crate::win32::make_executable;

/// The jumps to the two functions that make the code, and the functions.
const COMPILE_JUMP: usize = 0x0040_a6f0;
const COMPILE: usize = 0x004f_3a10;
const COMPILE_MASK_JUMP: usize = 0x0040_3eae;
const COMPILE_MASK: usize = 0x004f_46c0;

/// Offsets in a compiled picture: the address of its code, and the code's length.
const CODE: usize = 0x04;
const LENGTH: usize = 0x0c;

/// Compiles a picture: its number, width and height, the length of a line on the screen, and the colour that is
/// transparent.
type Compile = unsafe extern "thiscall" fn(usize, u32, u32, u32, i32, u32);
/// Compiles an area to be filled with a colour: its mask, and the port to draw in.
type CompileMask = unsafe extern "thiscall" fn(usize, usize, usize, u32);

/// Makes the game call `compile` and `compile_mask`.
pub fn install() -> bool {
    let (new_compile, new_compile_mask): (Compile, CompileMask) = (compile, compile_mask);
    // SAFETY: the exe has been checked, so these are in its code, and the new functions have the types of the old
    // ones.
    unsafe {
        redirect(COMPILE_JUMP, COMPILE, new_compile as usize)
            & redirect(COMPILE_MASK_JUMP, COMPILE_MASK, new_compile_mask as usize)
    }
}

unsafe extern "thiscall" fn compile(
    picture: usize,
    number: u32,
    width: u32,
    height: u32,
    line: i32,
    transparent: u32,
) {
    // SAFETY: the game calls this as it would its own function, which leaves complete code.
    unsafe {
        let original: Compile = core::mem::transmute(COMPILE);
        original(picture, number, width, height, line, transparent);
        make_executable(read(picture + CODE), read(picture + LENGTH));
    }
}

unsafe extern "thiscall" fn compile_mask(picture: usize, mask: usize, port: usize, option: u32) {
    // SAFETY: likewise.
    unsafe {
        let original: CompileMask = core::mem::transmute(COMPILE_MASK);
        original(picture, mask, port, option);
        make_executable(read(picture + CODE), read(picture + LENGTH));
    }
}
