//! Lets the processor rest while the game waits for input.
//!
//! When there is no input, the game calls its function for idle time, which moves what is animated on the screen. That
//! function always asks to be called again, so the game does this without a pause and keeps a processor core busy.
//!
//! So this waits a moment at the end of that function, unless there is input.

use crate::map::call_to;
use crate::win32::{overwrite, wait_for_input};

/// The end of the function for idle time, which returns a 1: "call me again".
const RETURN_ONE: usize = 0x0049_346e;
const RETURN_ONE_CODE: [u8; 5] = [0xb8, 0x01, 0x00, 0x00, 0x00];

/// The longest wait, in milliseconds. The game counts time in steps of a 60th of a second, so this must be shorter than
/// 16 for its animations to be as smooth as before.
const PAUSE: u32 = 5;

pub fn install() -> bool {
    let new: extern "C" fn() -> i32 = rest;
    // SAFETY: the exe has been checked, so this is in its code, and the new function returns the same.
    unsafe {
        *(RETURN_ONE as *const [u8; 5]) == RETURN_ONE_CODE
            && overwrite(RETURN_ONE, &call_to(RETURN_ONE, new as usize))
    }
}

/// The game has done what there is to do in its idle time.
extern "C" fn rest() -> i32 {
    wait_for_input(PAUSE);
    1
}
