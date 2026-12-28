//! Starts the map's own music when the map opens, and plays only the track that the game asks for.
//!
//! The game ranks its music tracks. A new one only cuts off the one that is playing if it ranks higher; otherwise it
//! waits. The first track of the menu ranks above those of the map, so that it cuts them off when the player goes back
//! to the menu. But for the same reason it goes on when the map opens.
//!
//! So this gives the first track of the menu a lower rank while it is the one that is playing, the same as the menu's
//! second track has. The game then fades it out as it does with the others.
//!
//! The game was made to play its music from a CD, and plays a track "from 7 to 8": the music stops where track 8
//! begins. The DLL that plays the music files of the GOG release takes that as "tracks 7 and 8". So a track of the map
//! was followed by one for battles, and the music for a victory by the one for a lost game. This changes it to "from 7
//! to 7", which that DLL plays as one track. Only the menu's first track still goes on with the second one: the game
//! never asks for that by itself while it stays in the menu.

use crate::win32::overwrite;

/// The instruction that compares a new track with the one that is playing, whose rank it takes from the game's list.
const COMPARE: usize = 0x0060_68e7;
const COMPARE_CODE: [u8; 7] = [0x3b, 0x04, 0x95, 0xd8, 0x0d, 0x71, 0x00];
/// Where the instruction holds the address of the list.
const LIST_ADDRESS: usize = COMPARE + 3;

/// The ranks of the tracks 0 to 15 while they are playing: the menu's are 2 and 3, the map's are 4 to 7, those of
/// battles are 8 to 12, and those of the end of a game are 13 and 14. Only track 2 differs from the game's list, which
/// has a 3.
static RANKS: [i32; 16] = [0, 0, 1, 1, 2, 2, 2, 2, 3, 3, 3, 4, 4, 5, 5, 0];

/// The code that gets a track in eax, and leaves it in ecx and the one where the music stops in eax. It also pushes a 4
/// for a later call.
const LAST_TRACK: usize = 0x0067_bd87;
#[rustfmt::skip]
const LAST_TRACK_CODE: [u8; 15] = [
    0x81, 0xe1, 0xff, 0x00, 0x00, 0x00, // and ecx, 0xff (it has the track already)
    0xfe, 0xc0,                         // inc al
    0x6a, 0x04,                         // push 4
    0x25, 0xff, 0x00, 0x00, 0x00,       // and eax, 0xff
];
/// The same, but the music stops after the track, unless that is the menu's first one, number 2.
#[rustfmt::skip]
const NEW_LAST_TRACK_CODE: [u8; 15] = [
    0x0f, 0xb6, 0xc0, // movzx eax, al
    0x89, 0xc1,       // mov ecx, eax
    0x3c, 0x02,       // cmp al, 2
    0x75, 0x01,       // jne past the next instruction
    0x40,             // inc eax
    0x6a, 0x04,       // push 4
    0x0f, 0x1f, 0x00, // nop
];

pub fn install() -> bool {
    // SAFETY: the exe has been checked, so these are in its code, and the new list is as long as the game's.
    unsafe {
        let ranks = *(COMPARE as *const [u8; 7]) == COMPARE_CODE
            && overwrite(LIST_ADDRESS, &(RANKS.as_ptr() as usize).to_ne_bytes());
        let last_track = *(LAST_TRACK as *const [u8; 15]) == LAST_TRACK_CODE
            && overwrite(LAST_TRACK, &NEW_LAST_TRACK_CODE);
        ranks && last_track
    }
}
