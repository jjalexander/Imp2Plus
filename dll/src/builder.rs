//! The panel for the selected builder also shows how much lumber and cast iron there is, the only materials
//! that a builder uses, in the way the engineer's panel does.
//!
//! The game has a second panel for the builder that it never shows, left over from an earlier design. It has
//! the views for this, so this moves them to the panel that the game does show.

use core::ops::RangeInclusive;

use crate::map::{LOCATE, RESIZE, method, read, set_point, sub_view, tag};
use crate::win32::overwrite;
use crate::window::{VIEW_H, view_h};

/// The entry for `SET_UP` in the method table of the builder's panel, and the jump to that function.
const SET_UP_ENTRY: usize = 0x0070_fe7c;
const SET_UP_JUMP: usize = 0x0040_4dea;

/// Functions of the game.
const SET_UP: usize = 0x0060_2f10;
const LOAD_ITEM: usize = 0x0060_0be0;
const LOAD_LABEL: usize = 0x0060_0f70;
const PLAYER_COUNTRY: usize = 0x005f_b190;
const AVAILABLE: usize = 0x004d_ab10;

/// In the game's data: a pointer to the object that knows which country the player has, and pointers to the
/// countries. A country has a pointer to its city, where the materials are, at this offset.
const GAME: usize = 0x0075_a5b8;
const COUNTRIES: usize = 0x0076_06a0;
const CITY: usize = 0xb9c;

/// Offsets of a view's methods in its method table.
const MAKE_LAST_SUB_VIEW: usize = 0x9c;
const ADD_SUB_VIEW: usize = 0x174;
const REMOVE_SUB_VIEW: usize = 0x178;
/// Offsets in a view: the view around it, and where it is in that.
const PARENT: usize = 0x20;
const X: usize = 0x24;
const Y: usize = 0x28;
/// Offset in the builder's panel: how many resources it lists.
const COUNT: usize = 0xfe;
/// The last letters of the names of the views in that list.
const LETTERS: RangeInclusive<u8> = b'A'..=b'S';

/// The game's numbers for the materials, and for the text "Available:", which the engineer's panel has too.
const LUMBER: u32 = 12;
const CAST_IRON: u32 = 15;
const TEXTS: u32 = 0xdc9;
const AVAILABLE_TEXT: u32 = 0x1d;
const ALIGN_LEFT: i32 = -2;

type SetUp = unsafe extern "thiscall" fn(usize, usize);
type LoadItem = unsafe extern "thiscall" fn(usize, usize, u32, u32, u32, i32);
type LoadLabel = unsafe extern "thiscall" fn(usize, usize, u32, u32, u32, i32);
type PlayerCountry = unsafe extern "thiscall" fn(usize) -> i16;
type Available = unsafe extern "thiscall" fn(usize, u32) -> i32;
type MakeLast = unsafe extern "thiscall" fn(usize, usize);
type AddSubView = unsafe extern "thiscall" fn(usize, usize, u32);
type RemoveSubView = unsafe extern "thiscall" fn(usize, usize);

/// The views for the materials: the text, and a picture and a number for each. The first places are those in
/// the engineer's panel. The others are beside the portrait, without the text, for a view of 800x600 pixels
/// with a list that leaves no room above it.
const MATERIALS: [(&[u8; 4], [i32; 2], [i32; 2]); 5] = [
    (b"aval", [7, 64], [-2000, 0]),
    (b"lumi", [7, 80], [7, 18]),
    (b"lum#", [27, 93], [27, 31]),
    (b"irni", [45, 80], [121, 18]),
    (b"irn#", [65, 93], [141, 31]),
];

/// The panel's size on a view of 800x600 pixels, and the size of the view around it.
const PANEL: [i32; 2] = [161, 268];
const AROUND: [i32; 2] = [162, 354];
/// How far down the panel the foot of the pillar on its left begins.
const PILLAR_FOOT: i32 = 195;
/// Where the game has the text above the list, the top of the list, and the height of a row in it.
const TEXT_Y: i32 = 62;
const LIST_Y: i32 = 77;
const ROW: i32 = 32;
/// How far the list moves down for the materials. The text above it is then where the engineer's panel has
/// the next text.
const DOWN: i32 = 54;

/// Makes the game call `set_up`.
pub fn install() -> bool {
    let new: SetUp = set_up;
    // SAFETY: the exe has been checked, so this is in its read-only data, and the new function has the type of
    // the old one.
    unsafe { read(SET_UP_ENTRY) == SET_UP_JUMP && overwrite(SET_UP_ENTRY, &(new as usize).to_le_bytes()) }
}

/// The game fills the panel for the builder that the player has selected.
unsafe extern "thiscall" fn set_up(panel: usize, unit: usize) {
    // SAFETY: this is the function that was in the method table, with the parameters it was called with.
    unsafe {
        let original: SetUp = core::mem::transmute(SET_UP);
        original(panel, unit);
        if take_views(panel) {
            arrange(panel);
            show_materials(panel);
        }
    }
}

/// The views of a resource in the list: its picture and its number.
const fn listed(letter: u8) -> [[u8; 4]; 2] {
    [[b'i', b't', b'm', letter], [b'i', b't', b'n', letter]]
}

/// Moves the views for the materials from the unused panel to this one, unless they are there already.
///
/// # Safety
/// `panel` must be the builder's panel, like in the functions below.
unsafe fn take_views(panel: usize) -> bool {
    // SAFETY: the panel is a view inside another, and the methods have these types.
    unsafe {
        if sub_view(panel, MATERIALS[0].0).is_some() {
            return true;
        }
        // The game draws the fourth picture in the list over its number. The last view is drawn on top.
        let make_last: MakeLast = core::mem::transmute(method(panel, MAKE_LAST_SUB_VIEW));
        for view in LETTERS.filter_map(|letter| sub_view(panel, &listed(letter)[1])) {
            make_last(panel, view);
        }
        let Some(unused) = sub_view(read(panel + PARENT), b"obld") else { return false };
        if MATERIALS.iter().any(|(name, ..)| sub_view(unused, name).is_none()) {
            return false;
        }
        let remove: RemoveSubView = core::mem::transmute(method(unused, REMOVE_SUB_VIEW));
        let add: AddSubView = core::mem::transmute(method(panel, ADD_SUB_VIEW));
        for view in MATERIALS.iter().filter_map(|(name, ..)| sub_view(unused, name)) {
            remove(unused, view);
            add(panel, view, 1);
        }
        true
    }
}

/// Puts the materials above the list if there is room, or else beside the portrait.
unsafe fn arrange(panel: usize) {
    // SAFETY: all of these are views, and the panel has the number at that offset.
    unsafe {
        let extra = view_h() - VIEW_H;
        set_point(read(panel + PARENT), RESIZE, AROUND[0], AROUND[1] + extra);
        set_point(panel, RESIZE, PANEL[0], PANEL[1] + extra);

        // Three rows of four resources, then rows of three, which have room for the foot of the left pillar.
        let count = i32::from(*((panel + COUNT) as *const i16));
        let rows = if count <= 12 { (count + 3) / 4 } else { 3 + (count - 10) / 3 };
        let end = |rows: i32| LIST_Y + ROW * rows + DOWN - extra;
        let above = end(rows.min(3)) <= PILLAR_FOOT && end(rows) <= PANEL[1];
        for (name, place, beside) in MATERIALS {
            if let Some(view) = sub_view(panel, name) {
                let [x, y] = if above { place } else { beside };
                set_point(view, LOCATE, x, y);
            }
        }

        let Some(text) = sub_view(panel, b"desc") else { return };
        let down = TEXT_Y + if above { DOWN } else { 0 } - read(text + Y) as i32;
        let list = LETTERS.flat_map(listed).filter_map(|name| sub_view(panel, &name));
        for view in core::iter::once(text).chain(list) {
            set_point(view, LOCATE, read(view + X) as i32, read(view + Y) as i32 + down);
        }
    }
}

/// Shows what the player has of the materials, as the engineer's panel does.
unsafe fn show_materials(panel: usize) {
    // SAFETY: these are the functions' types, and the values are those the engineer's panel uses.
    unsafe {
        let player_country: PlayerCountry = core::mem::transmute(PLAYER_COUNTRY);
        let available: Available = core::mem::transmute(AVAILABLE);
        let load_label: LoadLabel = core::mem::transmute(LOAD_LABEL);
        let load_item: LoadItem = core::mem::transmute(LOAD_ITEM);

        let number = usize::try_from(player_country(read(GAME))).unwrap_or(0);
        let country = read(COUNTRIES + 4 * number);
        let city = if country == 0 { 0 } else { read(country + CITY) };
        if city == 0 {
            return;
        }
        load_label(panel, panel, tag(b"aval"), TEXTS, AVAILABLE_TEXT, ALIGN_LEFT);
        load_item(panel, panel, tag(b"lumi"), LUMBER, tag(b"lum#"), available(city, LUMBER));
        load_item(panel, panel, tag(b"irni"), CAST_IRON, tag(b"irn#"), available(city, CAST_IRON));
    }
}
