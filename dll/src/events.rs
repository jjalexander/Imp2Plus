//! Writes down what the game does: its screens, its settings, the faults that it notices itself, and its connections to
//! other players.
//!
//! The game's code checks in about 300 places that something is as it must be. If it isn't, it calls a function with
//! the name of the source file and the line. In the released game, that function does nothing with them.

use core::ffi::{CStr, c_char};
use core::fmt::{self, Display, Formatter};
use core::net::Ipv4Addr;

use crate::address::{self, range};
use crate::crash::{FIXED_DATA, can_read, trace_game};
use crate::log::{self, log};
use crate::map::{read, redirect};
use crate::state::Global;
use crate::win32::{free_memory, gdi_objects};
use crate::window::{view_h, view_w};

/// The jumps to these functions, and the functions: the failed check, hosting and joining a game, and what happens
/// when this PC has lost its connection.
const CHECK_JUMP: usize = 0x0040_5222;
const CHECK: usize = 0x0049_9f50;
const HOST_JUMP: usize = 0x0040_1618;
const HOST: usize = 0x0048_ff20;
const JOIN_JUMP: usize = 0x0040_17d0;
const JOIN: usize = 0x0049_0220;
const LOST_JUMP: usize = 0x0040_5781;
const LOST: usize = 0x0059_34c0;

/// In the game's data: a pointer to its state, the player's country, how it converts colours, what DirectPlay returned
/// last, and how many games the search for games has found.
const GAME: usize = 0x0075_a5b8;
const COUNTRY: usize = 0x0076_0710;
const COLOURS: usize = 0x0074_7484;
const DIRECTPLAY_RESULT: usize = 0x0076_6c3c;
const GAMES_FOUND: usize = 0x0076_6d48;

/// Offsets in the state of the game: the phase, the number of the turn, whether the player is alone (0), the host (1)
/// or a guest (2), and the settings.
const PHASE: usize = 0x04;
const TURN: usize = 0x42;
const ROLE: usize = 0x58;
const SETTINGS: usize = 0x5c;
const SETTINGS_COUNT: usize = 49;

/// The number of the popup for messages.
const MESSAGE: u16 = 0x7e4;

type Check = unsafe extern "C" fn(*const c_char, u32);
type Host = unsafe extern "thiscall" fn(usize) -> i32;
/// Joins a game, at an address that is one of the game's texts.
type Join = unsafe extern "thiscall" fn(usize, *const *const c_char) -> i32;
type Lost = unsafe extern "thiscall" fn(usize) -> u8;

/// Makes the game call the functions below.
pub fn install() -> bool {
    let (check, host, join, lost): (Check, Host, Join, Lost) = (check, host, join, lost);
    // SAFETY: the exe has been checked, so these are in its code, and the new functions have the types of the old
    // ones.
    unsafe {
        redirect(CHECK_JUMP, CHECK, check as usize)
            & redirect(HOST_JUMP, HOST, host as usize)
            & redirect(JOIN_JUMP, JOIN, join as usize)
            & redirect(LOST_JUMP, LOST, lost as usize)
    }
}

/// One of the game's checks has failed.
unsafe extern "C" fn check(file: *const c_char, line: u32) {
    if let Some(times) = log::count(file as usize + line as usize) {
        log!("a check of the game failed: {}, line {line} (time {times}), {State}", Text(file));
    }
    // SAFETY: the game calls this as it would its own function.
    unsafe { core::mem::transmute::<usize, Check>(CHECK)(file, line) };
}

unsafe extern "thiscall" fn host(play: usize) -> i32 {
    // SAFETY: likewise, and the value is in the game's data.
    unsafe {
        let done = core::mem::transmute::<usize, Host>(HOST)(play);
        log!("hosting a game: {}, DirectPlay {:08X}", done != 0, read(DIRECTPLAY_RESULT));
        if done != 0 {
            address::hosting();
        }
        done
    }
}

unsafe extern "thiscall" fn join(play: usize, address: *const *const c_char) -> i32 {
    // SAFETY: likewise, and the text ends with a nul.
    unsafe {
        // This comes first, because the game can hang while it tries to join.
        let host = CStr::from_ptr(*address).to_str().ok().and_then(|text| text.parse::<Ipv4Addr>().ok());
        log!("joining a game at this kind of address: {}", host.map_or("none or a name", range));
        let done = core::mem::transmute::<usize, Join>(JOIN)(play, address);
        let (result, games) = (read(DIRECTPLAY_RESULT), read(GAMES_FOUND));
        log!("joined a game: {}, DirectPlay {result:08X}, games found: {games}", done != 0);
        done
    }
}

unsafe extern "thiscall" fn lost(players: usize) -> u8 {
    log!("the connection is lost, {State}");
    // SAFETY: likewise.
    unsafe { core::mem::transmute::<usize, Lost>(LOST)(players) }
}

/// The screen that the game shows.
static SCREEN: Global<u16> = Global::new(0);

/// The game changes to another screen.
pub fn screen(number: u16) {
    SCREEN.set(number);
    let (width, height, free) = (view_w(), view_h(), free_memory() >> 20);
    log!("screen {number:X}, {State}, {width}x{height}, {} GDI objects, {free} MB free", gdi_objects());
    settings();
}

/// The game makes the views of a screen or a popup.
pub fn window(number: u16) {
    if number != SCREEN.get() {
        log!("window {number:X}");
    }
    if number == MESSAGE {
        // This tells which message it is. Its text can have the names of players in it.
        trace_game();
    }
}

/// Writes the settings if they are not the ones that were written last.
fn settings() {
    static LAST: Global<[u16; SETTINGS_COUNT]> = Global::new([u16::MAX; SETTINGS_COUNT]);
    // SAFETY: a pointer in the game's data, and the settings in the object there.
    unsafe {
        let game = read(GAME);
        if game != 0 {
            let now = *((game + SETTINGS) as *const [u16; SETTINGS_COUNT]);
            if now != LAST.get() {
                LAST.set(now);
                log!("settings, colours {:X}:{}", read(COLOURS), Settings(&now));
            }
        }
    }
}

struct Settings<'a>(&'a [u16]);

impl Display for Settings<'_> {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        self.0.iter().enumerate().try_for_each(|(number, value)| write!(f, " {number}={value}"))
    }
}

/// What the game is doing. This can also be written in the middle of a crash.
pub struct State;

impl Display for State {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        // SAFETY: the first is in the game's data. The object is only used if it can be read.
        unsafe {
            let game = read(GAME);
            if !can_read(game, SETTINGS) {
                return f.write_str("no game");
            }
            let (phase, role) = (read(game + PHASE), read(game + ROLE));
            let (turn, country) = (*((game + TURN) as *const u16), *(COUNTRY as *const i16));
            write!(f, "turn {turn}, phase {phase}, role {role}, country {country}")
        }
    }
}

/// A text that the game passes on, without its folder if it is the name of a file. A text that is not fixed in the exe
/// is left out: it can have a name or a path in it.
pub struct Text(pub *const c_char);

impl Display for Text {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        if !FIXED_DATA.contains(&(self.0 as usize)) {
            return f.write_str("(a text that is not written here)");
        }
        // SAFETY: a text in the exe's data, which ends with a nul.
        let text = unsafe { CStr::from_ptr(self.0) }.to_str().unwrap_or("?");
        f.write_str(text.rsplit('\\').next().unwrap_or(text))
    }
}
