//! Shows the whole picture of a regiment that attacks to the left.
//!
//! The pictures of the regiments look to the right. For the side that looks to the left the game mirrors them
//! and draws them up to 20 pixels further to the left. When such a regiment attacks, though, it repaints only
//! the place where the picture would be if it looked to the right. So the tips of spears and pikes and part of
//! the smoke are missing.

use crate::map::call_to;
use crate::win32::{Rect, overwrite};

/// Where the game repaints an attacking regiment: for each picture, and once more afterwards.
const REPAINT_CALLS: [usize; 2] = [0x0062_3589, 0x0062_35f0];
/// The jump to the function that these call, and the function.
const REPAINT_JUMP: usize = 0x0040_8a49;
const REPAINT: usize = 0x0049_fbf0;

/// In the game's data, a byte: whether the attacking regiment looks to the left.
const LOOKS_LEFT: usize = 0x0076_0ad4;
/// How much further to the left the game draws it then, at most.
const FURTHER_LEFT: i32 = 20;

/// Marks a part of a view to be painted again.
type Repaint = unsafe extern "thiscall" fn(usize, *const Rect, u32);

/// Makes the game call `repaint`.
pub fn install() -> bool {
    // SAFETY: the exe has been checked, so these are in its code.
    let as_expected =
        REPAINT_CALLS.iter().all(|&at| unsafe { *(at as *const [u8; 5]) } == call_to(at, REPAINT_JUMP));
    let new: Repaint = repaint;
    // SAFETY: likewise, and the new function has the type of the old one.
    as_expected && REPAINT_CALLS.iter().all(|&at| unsafe { overwrite(at, &call_to(at, new as usize)) })
}

/// The game repaints the regiment that is attacking.
unsafe extern "thiscall" fn repaint(view: usize, place: *const Rect, erase: u32) {
    // SAFETY: the game calls this with a view and the address of a rectangle, and the byte is in its data.
    unsafe {
        let original: Repaint = core::mem::transmute(REPAINT);
        let mut place = *place;
        if *(LOOKS_LEFT as *const u8) != 0 {
            place.left -= FURTHER_LEFT;
        }
        original(view, &raw const place, erase);
    }
}
