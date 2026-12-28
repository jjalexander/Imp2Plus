//! The map that fills the monitor: the main map and the screen for placing the capital cover all of it
//! instead of the 4:3 part in the middle. They are shown pixel for pixel, so a larger monitor shows more of
//! the world, up to the largest view that the game's code can handle. Beyond that, the picture is enlarged.
//!
//! The game's own code draws everything, on a view that is larger than 800x600 pixels. For that, this
//! changes the numbers in the game's code that hold the size of the map, moves the parts of these screens
//! that belong on their right side or at the bottom, and lengthens the picture of the frame around the
//! map. The game's other screens stay as they are.
//!
//! "Extra" is how much wider than 800 or taller than 600 the view is.

use alloc::vec::Vec;
use core::arch::naked_asm;
use core::ops::Range;

use crate::events;
use crate::frame::refresh_layout;
use crate::state::{Global, MainThread};
use crate::win32::{Rect, overwrite};
use crate::window::{VIEW, VIEW_H, VIEW_W, view_h, view_w};

/// The numbers the game gives the screens that get larger: the main map, and placing the capital.
const MAP_SCREEN: u16 = 0x7dc;
const CAPITAL_SCREEN: u16 = 0x3b8;

/// Widest and tallest view. On a wider one, the zoomed-out map would show more columns than the world has.
/// The table of drawn tiles below does not have room for both at once, see `fits`.
const MAX_VIEW_W: i32 = 1920;
const MAX_VIEW_H: i32 = 1920;

/// Size of the map on a view of 800x600 pixels, and where it is.
const MAP_W: i32 = 576;
const MAP_H: i32 = 512;
const MAP_X: i32 = 10;
const MAP_Y: i32 = 58;
/// Size of a map tile, and of one on the zoomed-out map.
const TILE: i32 = 64;
const SMALL_TILE: i32 = 16;
/// Size of the world in tiles.
const WORLD_COLUMNS: i32 = 108;
const WORLD_ROWS: i32 = 60;

/* ------------------------------------------ the game ------------------------------------------ */

/// Pointers in the game's data.
const VIEW_MANAGER: usize = 0x0075_a668;
const DISPLAY_MANAGER: usize = 0x0075_a60c;

/// Functions of the game.
const TPICTURE_DRAW: usize = 0x0040_4967;
const READ_VIEWS: usize = 0x0040_1f32;
const SHOW_SCREEN: usize = 0x0040_74ff;
const RECT_RGN: usize = 0x0040_2059;
const SET_SCREEN_SIZE: usize = 0x0060_ecd0;
const DRAW_MAP: usize = 0x0055_d070;
const DRAW_ZOOMED_OUT_MAP: usize = 0x005b_5e00;
const DRAW_CORNERS: usize = 0x0060_a240;
const SCROLL_MAP: usize = 0x0055_aa30;
const SCROLL_CAPITAL_MAP: usize = 0x0055_b140;
const FORE_COLOR: usize = 0x004a_8cc0;
const BACK_COLOR: usize = 0x004a_8ea0;
const PAINT_RECT: usize = 0x004a_c4a0;
const COPY_BITS: usize = 0x004a_aa40;

/// Pointers to the port the game draws in now, and to an object with some of its pictures.
const PORT: usize = 0x0075_9f90;
const PICTURES: usize = 0x0075_a650;
/// Offset in that object: the picture with the ornaments in the map's corners.
const CORNERS: usize = 0x314;

/// 1 while the map is scrolled down by half a tile, as one of the game's preferences allows.
const HALF_TILE_DOWN: usize = 0x0075_c04c;

/// Offsets of a view's methods in its method table.
const FIND_SUB_VIEW: usize = 0x98;
pub const LOCATE: usize = 0xf4;
pub const RESIZE: usize = 0xf8;

/// Offsets in a view.
const VIEW_WIDTH: usize = 0x34;
const VIEW_HEIGHT: usize = 0x38;
/// Offsets in the map view, how far it is scrolled down in pixels, and in the zoomed-out one, in tiles.
const SCROLLED_DOWN: usize = 0x68;
const FIRST_ROW: usize = 0x84;
const PICTURE_NUMBER: usize = 0x88;
const PICTURE_DIB: usize = 0x90;
/// Offsets in the main view of a map screen.
const MAIN_OFF_LIMITS: usize = 0x94;
const MAIN_ZOOMED_IN: usize = 0x98;
const MAIN_MAP: usize = 0xac;
const MAIN_MINIMAP: usize = 0xc4;
/// Offsets in the map view for placing the capital: between which columns and rows of the world its top left
/// corner stays, so that the player's country is in view.
const FIRST_COLUMN: usize = 0x40c;
const LAST_COLUMN: usize = 0x410;
const FIRST_LINE: usize = 0x414;
const LAST_LINE: usize = 0x418;
/// Offsets in the game's picture object.
const DIB_BITS: usize = 0x0c;
const DIB_HEADER: usize = 0x10;

pub const fn tag(name: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*name)
}

type FindSubView = unsafe extern "thiscall" fn(usize, u32) -> usize;
type SetPoint = unsafe extern "thiscall" fn(usize, *const [i32; 2], u32);
type SetScreenSize = unsafe extern "thiscall" fn(usize, *const [i32; 2]);
type RectRgn = unsafe extern "C" fn(usize, *const Rect) -> i32;
type SetColor = unsafe extern "C" fn(u32);
type PaintRect = unsafe extern "C" fn(*const Rect);
type CopyBits = unsafe extern "C" fn(usize, usize, *const Rect, *const Rect, u32, usize);
type DrawCorners = unsafe extern "thiscall" fn(usize, i32, i32);
type ScrollMap = unsafe extern "thiscall" fn(usize, i32, i32, u32);
/// Draws a part of a view.
type Draw = unsafe extern "thiscall" fn(usize, *const Rect);
type ShowScreen = unsafe extern "thiscall" fn(usize, u32, u32);
type ReadViews = unsafe extern "thiscall" fn(usize, usize, usize, u32, *const [i32; 2]) -> usize;

/// # Safety
/// `at` must be the address of a 32-bit value in the game's memory.
pub unsafe fn read(at: usize) -> usize {
    // SAFETY: as the caller guarantees.
    unsafe { *(at as *const usize) }
}

/// Address of a method of one of the game's objects.
///
/// # Safety
/// `object` must be an object with a method table that reaches `offset`.
pub unsafe fn method(object: usize, offset: usize) -> usize {
    // SAFETY: as the caller guarantees; an object starts with the address of its method table.
    unsafe { read(read(object) + offset) }
}

/// One of the game's views, by its four-letter name, inside another.
///
/// # Safety
/// `parent` must be a view.
pub unsafe fn sub_view(parent: usize, name: &[u8; 4]) -> Option<usize> {
    // SAFETY: `parent` is a view, and this is the type of the method.
    let found = unsafe {
        let find: FindSubView = core::mem::transmute(method(parent, FIND_SUB_VIEW));
        find(parent, tag(name))
    };
    (found != 0).then_some(found)
}

/// Moves (`LOCATE`) or resizes (`RESIZE`) a view, without drawing anything.
///
/// # Safety
/// `view` must be a view.
pub unsafe fn set_point(view: usize, which: usize, x: i32, y: i32) {
    // SAFETY: `view` is a view, and both methods have this type.
    unsafe {
        let set: SetPoint = core::mem::transmute(method(view, which));
        set(view, &[x, y], 0);
    }
}

/* ------------------------------------- changes to the code ------------------------------------- */

/// How many tiles the game can keep ready. The shipped game has room for 110, just enough for its own
/// view. The changes below test one bit to find the end of the table, so this is a power of two.
const TABLE_LEN: u32 = 512;
/// Where the table of ready tiles is in the map view: behind everything else, instead of at 0x84.
const TABLE_AT: u32 = 0x420;
const MAP_VIEW_SIZE: u32 = TABLE_AT + 8 * TABLE_LEN;
/// Width of the picture that holds the ready tiles side by side. The game has 16-bit numbers for places in
/// it, so there is no room for the last tile. `fits` makes sure that it is never needed.
const TILES_W: u32 = (TABLE_LEN - 1) * 64;
const _: () = assert!(TABLE_LEN == 1 << 9 && TILES_W <= i16::MAX as u32);

/// 32-bit numbers in the game's code that are changed once: address, value in the game, new value.
const NUMBERS: [(usize, u32, u32); 50] = [
    // Memory for a map view: the main map, choosing a city site, the map editor.
    (0x0044_e9e9, 0x40c, MAP_VIEW_SIZE),
    (0x0055_95a7, 0x40c, MAP_VIEW_SIZE),
    (0x0055_acf8, 0x41c, MAP_VIEW_SIZE),
    (0x0055_b8f9, 0x418, MAP_VIEW_SIZE),
    (0x0045_fe58, 0x41c, MAP_VIEW_SIZE),
    // Offsets into the table of ready tiles.
    (0x0055_cfb3, 0x86, TABLE_AT + 2),
    (0x0055_d021, 0x84, TABLE_AT),
    (0x0055_d02a, 0x86, TABLE_AT + 2),
    (0x0055_d032, 0x88, TABLE_AT + 4),
    (0x0055_d03a, 0x8a, TABLE_AT + 6),
    (0x0055_d21d, 0x88, TABLE_AT + 4),
    (0x0055_d3cc, 0x84, TABLE_AT),
    (0x0055_d3ea, 0x8a, TABLE_AT + 6),
    (0x0055_d3f1, 0x8a, TABLE_AT + 6),
    (0x0055_d41a, 0x84, TABLE_AT),
    (0x0055_d423, 0x86, TABLE_AT + 2),
    (0x0055_d430, 0x88, TABLE_AT + 4),
    (0x0056_2845, 0x8a, TABLE_AT + 6),
    (0x0056_2866, 0x84, TABLE_AT),
    (0x0056_287d, 0x8a, TABLE_AT + 6),
    (0x0056_28b4, 0x84, TABLE_AT),
    (0x0056_28d0, 0x86, TABLE_AT + 2),
    (0x0056_28dc, 0x88, TABLE_AT + 4),
    (0x0055_9b23, 0x84, TABLE_AT),
    (0x0055_9c07, 0x84, TABLE_AT),
    (0x0055_b2bf, 0x84, TABLE_AT),
    (0x0055_b3a3, 0x84, TABLE_AT),
    // Length of the table, and width of the picture that holds the tiles side by side.
    (0x0055_cfb8, 110, TABLE_LEN),
    (0x0055_d211, 110, TABLE_LEN),
    (0x0055_9932, 110 * 64, TILES_W),
    (0x0055_ae44, 110 * 64, TILES_W),
    (0x0055_ba2f, 110 * 64, TILES_W),
    // Rivers and other drawings that the game turns into code for a picture of exactly that width.
    (0x0054_97ce, 110 * 64, TILES_W),
    (0x0054_9805, 110 * 64, TILES_W),
    (0x0054_9822, 110 * 64, TILES_W),
    (0x0054_9838, 110 * 64, TILES_W),
    (0x0054_9852, 110 * 64, TILES_W),
    (0x0054_988b, 110 * 64, TILES_W),
    // Terrain and icons are drawn into that picture, and copied from it, by code that takes only the lower
    // 14 bits of a picture's width.
    (0x0054_a4f1, 0x3fff, 0x7fff),
    (0x0054_a513, 0x3fff, 0x7fff),
    (0x0054_a787, 0x3fff, 0x7fff),
    (0x0054_a7a7, 0x3fff, 0x7fff),
    (0x0054_a9b3, 0x3fff, 0x7fff),
    (0x0054_a9da, 0x3fff, 0x7fff),
    (0x0054_aab7, 0x3fff, 0x7fff),
    (0x0054_aad8, 0x3fff, 0x7fff),
    (0x0055_dbd7, 0x3fff, 0x7fff),
    (0x0055_dc39, 0x3fff, 0x7fff),
    (0x0056_27d2, 0x3fff, 0x7fff),
    (0x0056_27fe, 0x3fff, 0x7fff),
];

/// cmp bx, 110; jl
const SHORT_TEST: [u8; 5] = [0x66, 0x83, 0xfb, 0x6e, 0x7c];
/// test bh, 2; nop; jz
const LONG_TEST: [u8; 5] = [0xf6, 0xc7, 0x02, 0x90, 0x74];

/// Other changes that are made once: address, code in the game, new code.
const CODE: [(usize, &[u8], &[u8]); 7] = [
    // The end of the table: a number below 512 does not have the bit for 512.
    (0x0055_d3bc, &[0x66, 0x83, 0xfa, 0x6e, 0x7d], &[0xf6, 0xc6, 0x02, 0x90, 0x75]), // test dh, 2; jnz
    (0x0055_d3d9, &[0x66, 0x83, 0xfa, 0x6e, 0x7c], &[0xf6, 0xc6, 0x02, 0x90, 0x74]), // test dh, 2; jz
    // The same in the routine that draws a single tile.
    (0x0056_284c, &SHORT_TEST, &LONG_TEST),
    (0x0056_2852, &SHORT_TEST, &LONG_TEST),
    (0x0056_2871, &SHORT_TEST, &LONG_TEST),
    // The buffer in which the map is put together, 64 pixels larger than the view on each side.
    (0x0053_2eac, &[0xa1, 0x88, 0xbc, 0x75, 0x00], &load_eax(MAX_VIEW_W as u32 + 64)),
    (0x0053_2eba, &[0xa1, 0x8c, 0xbc, 0x75, 0x00], &load_eax(MAX_VIEW_H as u32)), // it adds 64 itself
];

/// For each tile of the world, its place in the table of ready tiles.
///
/// The game has only a byte for this in what it stores about a tile, 40 bytes for each. That byte still
/// says whether the tile is ready: 255 if it is not.
static PLACES: Global<[u16; (WORLD_COLUMNS * WORLD_ROWS) as usize]> =
    Global::new([0; (WORLD_COLUMNS * WORLD_ROWS) as usize]);

/// Code that takes the place of an instruction in the game. It is not called like a function: it uses the
/// registers that the game's code has there, and changes no others than that instruction did.
type Patch = unsafe extern "C" fn();

/// Defines such code. Where it uses a tile's number, it gets that number times 5, or times 40. To divide by
/// 5, it multiplies by 0xcccccccd: 5 times that is 1 in 32 bits.
macro_rules! patch {
    ($name:ident, $($line:literal),+) => {
        #[unsafe(naked)]
        unsafe extern "C" fn $name() {
            naked_asm!($($line),+, places = sym PLACES)
        }
    };
}

patch!(
    load_cx_from_esi, // movsx cx, byte ptr [esi + ecx*8 + 0x13]
    "cmp byte ptr [esi + ecx*8 + 0x13], 0xff",
    "je 2f",
    "imul ecx, ecx, 0xcccccccd",
    "mov cx, word ptr [ecx*2 + {places}]",
    "ret",
    "2: or ecx, -1",
    "ret"
);
patch!(
    load_cx_from_edx, // movsx cx, byte ptr [edx + ecx*8 + 0x13]
    "cmp byte ptr [edx + ecx*8 + 0x13], 0xff",
    "je 2f",
    "imul ecx, ecx, 0xcccccccd",
    "mov cx, word ptr [ecx*2 + {places}]",
    "ret",
    "2: or ecx, -1",
    "ret"
);
patch!(
    load_bx_from_ecx, // movsx bx, byte ptr [ecx + edx*8 + 0x13]
    "cmp byte ptr [ecx + edx*8 + 0x13], 0xff",
    "je 2f",
    "push edx",
    "imul edx, edx, 0xcccccccd",
    "mov bx, word ptr [edx*2 + {places}]",
    "pop edx",
    "ret",
    "2: or bx, -1",
    "ret"
);
patch!(
    load_dx_from_edx, // movsx dx, byte ptr [edx + eax + 0x13]
    "cmp byte ptr [edx + eax + 0x13], 0xff",
    "je 2f",
    "imul edx, eax, 0xcccccccd",
    "shr edx, 2",
    "mov dx, word ptr [edx + {places}]",
    "ret",
    "2: or edx, -1",
    "ret"
);
patch!(
    load_ecx_for_ebp, // movsx ecx, byte ptr [eax + ebp + 0x13], for a tile that is ready
    "imul ecx, ebp, 0xcccccccd",
    "shr ecx, 2",
    "movzx ecx, word ptr [ecx + {places}]",
    "ret"
);
patch!(
    load_ecx_for_edi, // movsx ecx, byte ptr [eax + edi + 0x13], for a tile that is ready
    "imul ecx, edi, 0xcccccccd",
    "shr ecx, 2",
    "movzx ecx, word ptr [ecx + {places}]",
    "ret"
);
patch!(
    load_ax_from_ecx, // movsx ax, byte ptr [ecx + 0x13], with the address of the tile
    "cmp byte ptr [ecx + 0x13], 0xff",
    "je 2f",
    "mov eax, dword ptr [0x007606f4]", // the object with the world's tiles
    "mov eax, dword ptr [eax + 0x10]",
    "neg eax",
    "add eax, ecx",
    "imul eax, eax, 0xcccccccd",
    "shr eax, 2",
    "mov ax, word ptr [eax + {places}]",
    "ret",
    "2: or eax, -1",
    "ret"
);
patch!(
    load_ax_from_edi, // movsx ax, byte ptr [edi + 0x13], with the address of the tile
    "cmp byte ptr [edi + 0x13], 0xff",
    "je 2f",
    "mov eax, dword ptr [0x007606f4]",
    "mov eax, dword ptr [eax + 0x10]",
    "neg eax",
    "add eax, edi",
    "imul eax, eax, 0xcccccccd",
    "shr eax, 2",
    "mov ax, word ptr [eax + {places}]",
    "ret",
    "2: or eax, -1",
    "ret"
);
patch!(
    store_dx, // mov byte ptr [eax + ebp + 0x13], dl; mov eax, dword ptr [esi]
    "mov byte ptr [eax + ebp + 0x13], 0",
    "imul eax, ebp, 0xcccccccd",
    "shr eax, 2",
    "mov word ptr [eax + {places}], dx",
    "mov eax, dword ptr [esi]",
    "ret"
);
patch!(
    store_bx, // mov byte ptr [eax + edi + 0x13], bl; mov edx, dword ptr [esi]
    "mov byte ptr [eax + edi + 0x13], 0",
    "imul edx, edi, 0xcccccccd",
    "shr edx, 2",
    "mov word ptr [edx + {places}], bx",
    "mov edx, dword ptr [esi]",
    "ret"
);

/// Every place where the game reads or writes that byte, other than to compare it with 255 or to set it to
/// that: address, code in the game, and what is called instead.
const PLACE_USES: [(usize, &[u8], Patch); 12] = [
    (0x0055_9b0d, &[0x66, 0x0f, 0xbe, 0x4c, 0xce, 0x13], load_cx_from_esi),
    (0x0055_9bf1, &[0x66, 0x0f, 0xbe, 0x4c, 0xce, 0x13], load_cx_from_esi),
    (0x0055_b2a9, &[0x66, 0x0f, 0xbe, 0x4c, 0xca, 0x13], load_cx_from_edx),
    (0x0055_b38d, &[0x66, 0x0f, 0xbe, 0x4c, 0xca, 0x13], load_cx_from_edx),
    (0x0056_2fa9, &[0x66, 0x0f, 0xbe, 0x5c, 0xd1, 0x13], load_bx_from_ecx),
    (0x0055_d009, &[0x66, 0x0f, 0xbe, 0x54, 0x02, 0x13], load_dx_from_edx),
    (0x0055_d53d, &[0x0f, 0xbe, 0x4c, 0x28, 0x13], load_ecx_for_ebp),
    (0x0056_2937, &[0x0f, 0xbe, 0x4c, 0x38, 0x13], load_ecx_for_edi),
    (0x0056_3536, &[0x66, 0x0f, 0xbe, 0x41, 0x13], load_ax_from_ecx), // the selected fleet, while it flashes
    (0x0054_3a07, &[0x66, 0x0f, 0xbe, 0x47, 0x13], load_ax_from_edi), // the window about a tile
    (0x0055_d441, &[0x88, 0x54, 0x28, 0x13, 0x8b, 0x06], store_dx),
    (0x0056_28f7, &[0x88, 0x5c, 0x38, 0x13, 0x8b, 0x16], store_bx),
];

/// Widths and heights of the buffers in which the game puts its whole view together.
const BUFFER_WIDTHS: [usize; 2] = [0x0049_615e, 0x004a_d539];
const BUFFER_HEIGHTS: [usize; 2] = [0x0049_6166, 0x004a_d541];

/// mov eax, value
const fn load_eax(value: u32) -> [u8; 5] {
    let v = value.to_le_bytes();
    [0xb8, v[0], v[1], v[2], v[3]]
}

/// Where the game calls the drawing of a picture for the map screen's frame.
const DRAW_FRAME_CALL: usize = 0x005c_8828;
/// The jumps through which the game reaches these functions.
const DRAW_MAP_JUMP: usize = 0x0040_9ade;
const DRAW_ZOOMED_OUT_MAP_JUMP: usize = 0x0040_4e53;
const DRAW_CORNERS_JUMP: usize = 0x0040_28a1;
const SCROLL_CAPITAL_MAP_JUMP: usize = 0x0040_320b;
/// The entries for `READ_VIEWS` and `SHOW_SCREEN` in method tables.
const READ_VIEWS_ENTRY: usize = 0x006f_6208;
const SHOW_SCREEN_ENTRY: usize = 0x0071_66a0;

/// Whether the changes below are in place.
static INSTALLED: Global<bool> = Global::new(false);

/// Makes the changes that a larger map needs. Returns whether they are in place.
pub fn install() -> bool {
    let original = |at: usize, bytes: &[u8]| {
        // SAFETY: the exe has been checked, so `at` is inside its code or read-only data.
        unsafe { core::slice::from_raw_parts(at as *const u8, bytes.len()) == bytes }
    };
    let as_expected = NUMBERS.iter().all(|&(at, old, _)| original(at, &old.to_le_bytes()))
        && CODE.iter().all(|&(at, old, _)| original(at, old))
        && PLACE_USES.iter().all(|&(at, old, _)| original(at, old))
        && original(READY_ROWS, &[(MAP_H / TILE + 1) as u8])
        && BUFFER_WIDTHS.iter().all(|&at| original(at, &VIEW_W.to_le_bytes()))
        && BUFFER_HEIGHTS.iter().all(|&at| original(at, &VIEW_H.to_le_bytes()))
        && WIDTHS.iter().all(|s| original(s.at, &(s.value)(MAP_W).to_le_bytes()[..s.len]))
        && HEIGHTS.iter().all(|s| original(s.at, &(s.value)(MAP_H).to_le_bytes()[..s.len]))
        && original(READ_VIEWS_ENTRY, &READ_VIEWS.to_le_bytes())
        && original(SHOW_SCREEN_ENTRY, &SHOW_SCREEN.to_le_bytes())
        && original(DRAW_FRAME_CALL, &call_to(DRAW_FRAME_CALL, TPICTURE_DRAW))
        && original(DRAW_MAP_JUMP, &jump_to(DRAW_MAP_JUMP, DRAW_MAP))
        && original(DRAW_ZOOMED_OUT_MAP_JUMP, &jump_to(DRAW_ZOOMED_OUT_MAP_JUMP, DRAW_ZOOMED_OUT_MAP))
        && original(DRAW_CORNERS_JUMP, &jump_to(DRAW_CORNERS_JUMP, DRAW_CORNERS))
        && original(SCROLL_CAPITAL_MAP_JUMP, &jump_to(SCROLL_CAPITAL_MAP_JUMP, SCROLL_CAPITAL_MAP));
    if !as_expected {
        return false; // not the code this was written for
    }
    let (frame_picture, map, zoomed_out_map): (Draw, Draw, Draw) =
        (draw_frame_picture, draw_map, draw_zoomed_out_map);
    let corners: DrawCorners = draw_corners;
    let scroll: ScrollMap = scroll_capital_map;
    let read_views: ReadViews = read_views;
    let show_screen: ShowScreen = show_screen;
    let mut done = true;
    let mut change = |at: usize, bytes: &[u8]| {
        // SAFETY: the code there is what this was written for, and nothing runs there yet: the DLL
        // loads before the game creates its first window.
        done &= unsafe { overwrite(at, bytes) };
    };
    for (at, _, new) in NUMBERS {
        change(at, &new.to_le_bytes());
    }
    for (at, _, new) in CODE {
        change(at, new);
    }
    for (at, old, new) in PLACE_USES {
        let mut code = [0x90; 6]; // nop
        code[..5].copy_from_slice(&call_to(at, new as usize));
        change(at, &code[..old.len()]);
    }
    for at in BUFFER_WIDTHS {
        change(at, &MAX_VIEW_W.to_le_bytes());
    }
    for at in BUFFER_HEIGHTS {
        change(at, &MAX_VIEW_H.to_le_bytes());
    }
    change(DRAW_FRAME_CALL, &call_to(DRAW_FRAME_CALL, frame_picture as usize));
    change(DRAW_MAP_JUMP, &jump_to(DRAW_MAP_JUMP, map as usize));
    change(DRAW_ZOOMED_OUT_MAP_JUMP, &jump_to(DRAW_ZOOMED_OUT_MAP_JUMP, zoomed_out_map as usize));
    change(DRAW_CORNERS_JUMP, &jump_to(DRAW_CORNERS_JUMP, corners as usize));
    change(SCROLL_CAPITAL_MAP_JUMP, &jump_to(SCROLL_CAPITAL_MAP_JUMP, scroll as usize));
    change(READ_VIEWS_ENTRY, &(read_views as usize).to_le_bytes());
    change(SHOW_SCREEN_ENTRY, &(show_screen as usize).to_le_bytes());
    INSTALLED.set(done);
    done
}

/// A call instruction at `at` to `target`.
pub fn call_to(at: usize, target: usize) -> [u8; 5] {
    let distance = target.wrapping_sub(at + 5).to_le_bytes();
    [0xe8, distance[0], distance[1], distance[2], distance[3]]
}

/// A jump instruction at `at` to `target`.
pub fn jump_to(at: usize, target: usize) -> [u8; 5] {
    let mut jump = call_to(at, target);
    jump[0] = 0xe9;
    jump
}

/// Makes one of the game's jumps go to `new` instead of `function`. Returns whether it could.
///
/// # Safety
/// `jump` must be in the game's code, and `new` must be a function of the same type.
pub unsafe fn redirect(jump: usize, function: usize, new: usize) -> bool {
    // SAFETY: as the caller guarantees.
    unsafe { *(jump as *const [u8; 5]) == jump_to(jump, function) && overwrite(jump, &jump_to(jump, new)) }
}

/// A number in the game that depends on the width or the height of the map.
struct Size {
    at: usize,
    len: usize,
    value: fn(i32) -> i32,
}

const fn size(at: usize, len: usize, value: fn(i32) -> i32) -> Size {
    Size { at, len, value }
}

/// In the game's code, from the width.
const WIDTHS: [Size; 18] = [
    size(0x0055_a756, 2, |w| w),        // a tile left of this is drawn at once
    size(0x0055_a8da, 4, |w| w - 1),    // redraw after centring
    size(0x0055_aaee, 4, |w| w),        // redraw after scrolling
    size(0x0055_ab1a, 4, |w| w + TILE), // animations beyond this are dropped
    size(0x0055_db92, 4, |w| w),        // the map's own rectangle
    size(0x0060_a252, 4, |w| w - 58),   // the ornament in the right corners
    // Borders of sea zones: a line is not drawn if both ends are beyond this, in half tiles.
    size(0x0056_1db5, 1, |w| (w + 31) / 32),
    size(0x0056_1dbb, 1, |w| (w + 31) / 32),
    // The zoomed-out map, which has tiles of 16 pixels.
    size(0x005b_95e0, 4, |w| w - 1),                  // redraw after scrolling
    size(0x005b_62fd, 4, |w| w + 24),                 // terrain beyond this is not drawn
    size(0x005b_7c0e, 1, |w| (w + 7) / 16),           // last column to draw
    size(0x005b_97c4, 1, |w| w / 32),                 // columns from the left edge to the centre
    size(0x005b_96f1, 1, |w| -(w / 32)),              // and back
    size(0x005b_952e, 2, |w| WORLD_COLUMNS - w / 16), // first column at most, if the world has edges
    size(0x005b_9533, 4, |w| WORLD_COLUMNS - w / 16),
    size(0x005b_5edb, 2, |w| WORLD_COLUMNS - w / 16 - 2), // from here on the edge can be in view
    size(0x0060_e3bb, 4, |w| w / 16),                     // its part of the small map
    size(0x0060_e686, 4, |w| w / 16),
];

/// In the game's code, from the height.
const HEIGHTS: [Size; 24] = [
    size(0x0055_a75c, 2, |h| h),               // a tile below this is not drawn at once
    size(0x0055_a8a4, 1, |h| -(h / TILE / 2)), // rows from the centre to the top edge
    size(0x0055_a95c, 1, |h| h / TILE / 2),    // and back
    size(0x0055_a8e2, 4, |h| h - 1),           // redraw after centring
    size(0x0055_aa9e, 1, |h| WORLD_ROWS - h / TILE), // first row at most
    size(0x0055_aaa2, 4, |h| WORLD_ROWS - h / TILE),
    size(0x0055_aaf6, 4, |h| h),            // redraw after scrolling
    size(0x0055_ab1f, 4, |h| h + TILE),     // animations beyond this are dropped
    size(0x0055_db9c, 4, |h| h),            // the map's own rectangle
    size(0x0055_af3a, 1, |h| h / TILE - 2), // from the capital's last row to the first shown
    // Borders of sea zones, as above, but in whole tiles.
    size(0x0056_1dd4, 2, |h| (h + TILE - 1) / TILE),
    size(0x0056_1ddb, 1, |h| (h + TILE - 1) / TILE),
    // The part of the small map, which shows one row more than fits.
    size(0x0060_e237, 4, |h| h / TILE + 1),
    size(0x0060_e55c, 4, |h| h / TILE + 1),
    size(0x0060_eb0d, 4, |h| h / TILE + 1),
    size(0x0060_ebcb, 4, |h| h / TILE + 1),
    // The zoomed-out map. The whole world can fit into its height.
    size(0x005b_95f1, 4, |h| h - 1),                // redraw after scrolling
    size(0x005b_630e, 4, |h| h + SMALL_TILE),       // terrain beyond this is not drawn
    size(ZOOMED_OUT_ROWS, 1, |h| small_rows(h, 0)), // rows to draw
    size(0x005b_97b3, 2, |h| h / 32),               // rows from the top edge to the centre
    size(0x005b_96fb, 1, |h| -(h / 32)),            // and back
    size(0x005b_9598, 4, |h| (WORLD_ROWS - h / 16).max(0)), // first row at most
    size(0x0060_e3c0, 4, |h| (h / 16).min(WORLD_ROWS)), // its part of the small map
    size(0x0060_e68b, 4, |h| (h / 16).min(WORLD_ROWS)),
];

/// Where the code has how many rows of tiles are kept ready below the first.
const READY_ROWS: usize = 0x0055_d22c;

/// How many columns of tiles the game keeps ready. Every other row is half a tile further to the right.
const fn ready_columns(map_w: i32) -> i32 {
    (map_w + TILE / 2 + TILE - 1) / TILE + 1
}

/// How many rows of tiles can be in view, with the map scrolled down by half a tile.
const fn visible_rows(map_h: i32) -> i32 {
    (map_h + TILE / 2 + TILE - 1) / TILE
}

/// The number for `READY_ROWS`: the game's own, unless the table is too short for that many.
fn ready_rows(map: (i32, i32)) -> i32 {
    (map.1 / TILE + 1).min(TABLE_LEN as i32 / ready_columns(map.0) - 1)
}

/// Whether the game can handle a view of this size.
fn fits(view: (i32, i32)) -> bool {
    let map = map_size(view);
    view.0 <= MAX_VIEW_W && view.1 <= MAX_VIEW_H && visible_rows(map.1) <= ready_rows(map) + 1
}

/// Where the code has the number of rows of the zoomed-out map.
const ZOOMED_OUT_ROWS: usize = 0x005b_7c35;

/// How many rows of the zoomed-out map to draw from this one on: as many as fit, but none beyond the
/// world, where the game would read past the end of its table of tiles.
const fn small_rows(map_h: i32, first: i32) -> i32 {
    let (fit, left) = ((map_h + SMALL_TILE - 1) / SMALL_TILE, WORLD_ROWS - first);
    if fit < left { fit } else { left }
}

/// In the game's data, set when the game starts.
const WIDTH_VARIABLES: [Size; 4] = [
    size(0x0075_c048, 2, |w| w / TILE + 1),         // columns, for centring
    size(0x0075_c0d0, 2, |w| ready_columns(w) - 1), // columns whose tiles are kept ready, after the first
    size(0x0076_091c, 2, |w| w / TILE),             // the map's part of the small map
    size(0x0075_c090, 4, |w| w),                    // the map's own rectangle, once it is set
];
const HEIGHT_VARIABLES: [Size; 1] = [size(0x0075_c094, 4, |h| h)]; // likewise

/* ---------------------------------------- the map screen ---------------------------------------- */

/// Whether the screen that the game shows is one that gets larger.
static ON_MAP: Global<bool> = Global::new(false);

const fn is_map_screen(number: u16) -> bool {
    matches!(number, MAP_SCREEN | CAPITAL_SCREEN)
}

/// The view's size for a client area of the frame: as large as that, so that nothing is scaled, or the
/// largest one of the same shape that the game can handle.
fn wanted_size(client_w: i32, client_h: i32) -> (i32, i32) {
    if !INSTALLED.get() || !ON_MAP.get() || client_w <= 0 || client_h <= 0 {
        return (VIEW_W, VIEW_H);
    }
    let with_width = |w: i32| (w, ((client_h * w + client_w / 2) / client_w).max(VIEW_H));
    let mut sizes = (VIEW_W..=client_w.min(MAX_VIEW_W)).rev().map(with_width);
    sizes.find(|&size| fits(size)).unwrap_or_else(|| {
        let (w, h) = with_width(VIEW_W);
        (w, h.min(MAX_VIEW_H))
    })
}

/// The map's size on a view of this size.
fn map_size(view: (i32, i32)) -> (i32, i32) {
    (MAP_W + view.0 - VIEW_W, MAP_H + view.1 - VIEW_H)
}

/// Sets the view's size for a new client area of the frame, or a new screen.
pub fn update(client_w: i32, client_h: i32) {
    let (old, new) = (VIEW.get(), wanted_size(client_w, client_h));
    if new == old {
        return;
    }
    VIEW.set(new);
    let (width, height) = new;
    let (map_w, map_h) = map_size(new);
    let from_width = WIDTHS.iter().chain(&WIDTH_VARIABLES).map(|s| (s, map_w));
    let from_height = HEIGHTS.iter().chain(&HEIGHT_VARIABLES).map(|s| (s, map_h));
    for (s, size) in from_width.chain(from_height) {
        // SAFETY: `install` has checked these places. The game's thread is here, not in that code.
        unsafe { overwrite(s.at, &(s.value)(size).to_le_bytes()[..s.len]) };
    }
    // SAFETY: likewise.
    unsafe { overwrite(READY_ROWS, &[ready_rows((map_w, map_h)) as u8]) };
    // SAFETY: both are pointers in the game's data, 0 while there is no object.
    unsafe {
        let display = read(DISPLAY_MANAGER);
        let window = if display == 0 { 0 } else { read(display + 4) };
        if window != 0 {
            set_point(window, RESIZE, width, height);
            // The view that holds a screen; a new screen gets its own, in the window's size.
            if let Some(holder) = sub_view(window, b"Incl") {
                set_point(holder, RESIZE, width, height);
            }
        }
        let manager = read(VIEW_MANAGER);
        let main = if manager == 0 { 0 } else { read(manager + 0x130) };
        if main != 0 {
            let screen = read(manager + 4) as u16;
            arrange(main, screen);
            update_open_map(main);
            if screen == CAPITAL_SCREEN {
                let (map, (old_w, old_h)) = (read(main + MAIN_MAP), map_size(old));
                *((map + LAST_COLUMN) as *mut i32) += old_w / TILE - map_w / TILE;
                *((map + LAST_LINE) as *mut i32) += old_h / TILE - map_h / TILE;
            }
        }
    }
}

/// Puts the parts of a map screen where they belong in a view of the current size.
///
/// # Safety
/// `root` must be that screen's main view, or the view around it.
unsafe fn arrange(root: usize, screen: u16) {
    let (extra_w, extra_h) = (view_w() - VIEW_W, view_h() - VIEW_H);
    let (map_w, map_h) = map_size(VIEW.get());
    // SAFETY: `root` is a view.
    unsafe {
        let place = |name: &[u8; 4], which: usize, x: i32, y: i32| {
            if let Some(view) = sub_view(root, name) {
                set_point(view, which, x, y);
            }
        };
        place(b"main", RESIZE, view_w(), view_h());
        place(b"DLOG", RESIZE, map_w, map_h); // the map
        if screen == CAPITAL_SCREEN {
            place(b"tool", LOCATE, 607 + extra_w, 29); // the buttons and the small map
            place(b"curs", RESIZE, 532 + extra_w, 18); // text above the map
            return;
        }
        place(b"DOOG", RESIZE, map_w, map_h); // the zoomed-out map
        place(b"tool", LOCATE, 607 + extra_w, 25); // the panel on the right
        place(b"tool", RESIZE, 189, 569 + extra_h);
        place(b"DONE", LOCATE, 160, 524 + extra_h); // the end of the turn, in that panel
        place(b"tbr4", LOCATE, 585 + extra_w, 549 + extra_h); // help
        place(b"send", LOCATE, 661 + extra_w, 281);
        place(b"curs", LOCATE, 270 + extra_w, 30); // text about what the mouse points at
        place(b"topB", LOCATE, 225 + extra_w / 2, 574 + extra_h); // the buttons on the ribbon
    }
}

/// Updates what the game worked out from the sizes when it opened a map screen.
///
/// # Safety
/// `main` must be the main view of the open map screen.
unsafe fn update_open_map(main: usize) {
    let (map_w, map_h) = map_size(VIEW.get());
    // SAFETY: `main` is that view. Both fields hold 0 or an object of the kind used here.
    unsafe {
        let off_limits = read(main + MAIN_OFF_LIMITS);
        if off_limits != 0 {
            let set: RectRgn = core::mem::transmute(RECT_RGN);
            set(off_limits, &Rect::new(MAP_X, MAP_Y, MAP_X + map_w, MAP_Y + map_h));
        }
        let minimap = read(main + MAIN_MINIMAP);
        if minimap != 0 {
            let zoomed_in = *((main + MAIN_ZOOMED_IN) as *const u8) != 0;
            let set: SetScreenSize = core::mem::transmute(SET_SCREEN_SIZE);
            let part = if zoomed_in {
                [map_w / TILE, map_h / TILE + 1]
            } else {
                [map_w / SMALL_TILE, (map_h / SMALL_TILE).min(WORLD_ROWS)]
            };
            set(minimap, &part);
        }
    }
}

/// The game changes to another screen.
unsafe extern "thiscall" fn show_screen(manager: usize, number: u32, detail: u32) {
    ON_MAP.set(is_map_screen(number as u16));
    refresh_layout();
    events::screen(number as u16);
    // SAFETY: this is the function that was in the method table, with the parameters it was called with.
    unsafe {
        let original: ShowScreen = core::mem::transmute(SHOW_SCREEN);
        original(manager, number, detail);
    }
}

/// The game builds the views of a screen or a popup from its number.
unsafe extern "thiscall" fn read_views(
    server: usize,
    document: usize,
    parent: usize,
    number: u32,
    at: *const [i32; 2],
) -> usize {
    events::window(number as u16);
    // SAFETY: as above, and the game has just made the view.
    unsafe {
        let original: ReadViews = core::mem::transmute(READ_VIEWS);
        let view = original(server, document, parent, number, at);
        if view != 0 && is_map_screen(number as u16) {
            arrange(view, number as u16);
            if let Some(parked) = sub_view(view, b"DOOG") {
                // The game keeps it at 1001,56, which is not outside a wide view.
                set_point(parked, LOCATE, -2000, MAP_Y);
            }
        }
        view
    }
}

/// The game scrolls the map for placing the capital so that this tile is in its top left corner, or the
/// nearest one that keeps the player's country in view. On a map with room for the whole country, the game
/// would put the country at the right edge and at the bottom. This puts it in the middle.
unsafe extern "thiscall" fn scroll_capital_map(map: usize, column: i32, row: i32, by_player: u32) {
    // SAFETY: `map` is that view, and this is the function that the game calls next, with its type.
    unsafe {
        let within = |at: i32, first: usize, last: usize| {
            let (first, last) = (read(map + first) as i32, read(map + last) as i32);
            // The game passes 16-bit numbers.
            if first < last { i32::from(at as i16).clamp(first, last) } else { (first + last).div_euclid(2) }
        };
        let original: ScrollMap = core::mem::transmute(SCROLL_MAP);
        let (column, row) = (within(column, FIRST_COLUMN, LAST_COLUMN), within(row, FIRST_LINE, LAST_LINE));
        original(map, column, row, by_player);
    }
}

/* ------------------------------------- the end of the world ------------------------------------- */

/// Blackens the part of `area` below `bottom`. The game draws nothing beyond the world, and shows none of
/// it on a map of its own height.
///
/// # Safety
/// The game must be drawing the view that `area` belongs to.
unsafe fn blacken_below(bottom: i32, area: &Rect) {
    let rest = Rect { top: area.top.max(bottom), ..*area };
    if view_h() == VIEW_H || rest.is_empty() {
        return;
    }
    // SAFETY: these are the types of the two functions, which draw where the game draws now.
    unsafe {
        let fore_color: SetColor = core::mem::transmute(FORE_COLOR);
        let paint_rect: PaintRect = core::mem::transmute(PAINT_RECT);
        fore_color(0);
        paint_rect(&rest);
    }
}

/// The game draws a part of the map.
unsafe extern "thiscall" fn draw_map(view: usize, area: *const Rect) {
    // SAFETY: this is the function the game would have called, with its parameters.
    unsafe {
        let original: Draw = core::mem::transmute(DRAW_MAP);
        original(view, area);
        let scrolled = read(view + SCROLLED_DOWN) + read(HALF_TILE_DOWN) * (TILE / 2) as usize;
        blacken_below(WORLD_ROWS * TILE - scrolled as i32, &*area);
    }
}

/// The game draws a part of the zoomed-out map.
unsafe extern "thiscall" fn draw_zoomed_out_map(view: usize, area: *const Rect) {
    // SAFETY: as above. The number of rows is in the code of that function, which is not running yet.
    unsafe {
        let first = i32::from(*((view + FIRST_ROW) as *const i16));
        let rows = small_rows(map_size(VIEW.get()).1, first) as u8;
        if *(ZOOMED_OUT_ROWS as *const u8) != rows {
            overwrite(ZOOMED_OUT_ROWS, &[rows]);
        }
        let original: Draw = core::mem::transmute(DRAW_ZOOMED_OUT_MAP);
        original(view, area);
        blacken_below((WORLD_ROWS - first) * SMALL_TILE, &*area);
    }
}

/* ------------------------------------ the frame around the map ------------------------------------ */

/// The game draws the ornaments in the corners of the map, whose top left corner is at `x`, `y`. It has
/// one picture as high as its map for each side, with nothing but the outline of the pillar in the middle.
/// On a taller map, what is below the middle belongs further down, and the outline gets longer.
unsafe extern "thiscall" fn draw_corners(map: usize, x: i32, y: i32) {
    const WIDTH: i32 = 58;
    const OUTLINE: Range<i32> = 280..350;
    const TRANSPARENT: u32 = 0x24;
    let (map_w, map_h) = map_size(VIEW.get());
    // SAFETY: these are the functions' types, and the values are those the game's own function uses.
    unsafe {
        if map_h == MAP_H {
            let original: DrawCorners = core::mem::transmute(DRAW_CORNERS);
            return original(map, x, y);
        }
        let fore_color: SetColor = core::mem::transmute(FORE_COLOR);
        let back_color: SetColor = core::mem::transmute(BACK_COLOR);
        let copy_bits: CopyBits = core::mem::transmute(COPY_BITS);
        back_color(0xfd);
        fore_color(0);
        let (picture, port) = (read(read(PICTURES) + CORNERS) + 4, read(PORT) + 4);
        for (from_x, to_x) in [(0, x), (WIDTH, x + map_w - WIDTH)] {
            let copy = |top: i32, bottom: i32, to_top: i32| {
                let from = Rect::new(from_x, top, from_x + WIDTH, bottom);
                let to = Rect::new(to_x, y + to_top, to_x + WIDTH, y + to_top + bottom - top);
                copy_bits(picture, port, &from, &to, TRANSPARENT, 0);
            };
            copy(0, OUTLINE.end, 0);
            let lower = OUTLINE.end + map_h - MAP_H;
            for at in (OUTLINE.end..lower).step_by(OUTLINE.len()) {
                copy(OUTLINE.start, OUTLINE.end.min(OUTLINE.start + lower - at), at);
            }
            copy(OUTLINE.end, MAP_H, lower);
        }
        back_color(0xff);
    }
}

/// The start of the header of a picture in memory, `BITMAPINFOHEADER`.
#[repr(C)]
#[derive(Clone, Copy)]
struct Header {
    size: u32,
    width: i32,
    height: i32,
    planes: u16,
    bits_per_pixel: u16,
    compression: u32,
    image_size: u32,
    resolution: [i32; 2],
    colors: u32,
    important_colors: u32,
}

/// A picture in the game's memory, 8 or 16 bits per pixel.
struct Picture {
    header: Header,
    header_at: usize,
    bits: usize,
}

impl Picture {
    fn bytes_per_pixel(&self) -> usize {
        usize::from(self.header.bits_per_pixel / 8)
    }

    fn stride(&self, width: usize) -> usize {
        (width * self.bytes_per_pixel()).next_multiple_of(4)
    }

    /// The row in memory that holds a row counted from the top.
    fn row(&self, y: usize) -> usize {
        if self.header.height > 0 { self.header.height as usize - 1 - y } else { y }
    }

    /// The size of everything in front of the pixels: header and colour table.
    fn header_size(&self) -> usize {
        let colors = match (self.header.colors, self.header.bits_per_pixel) {
            (0, 8) => 256,
            (0, _) if self.header.compression == 3 => 3,
            (n, _) => n as usize,
        };
        self.header.size as usize + 4 * colors
    }

    fn color(&self, x: usize, y: usize) -> [i32; 3] {
        let at = self.bits + self.row(y) * self.stride(VIEW_W as usize) + x * self.bytes_per_pixel();
        // SAFETY: x and y are inside the picture, and an 8-bit picture has a colour table.
        unsafe {
            if self.bytes_per_pixel() == 1 {
                let entry = self.header_at + self.header.size as usize + 4 * usize::from(*(at as *const u8));
                let c = *(entry as *const [u8; 4]);
                [i32::from(c[0]), i32::from(c[1]), i32::from(c[2])]
            } else {
                let c = i32::from(*(at as *const u16));
                [(c & 31) << 3, (c >> 5 & 31) << 3, (c >> 10 & 31) << 3]
            }
        }
    }

    /// How different two pixels are.
    fn difference(&self, a: (usize, usize), b: (usize, usize)) -> u32 {
        let (p, q) = (self.color(a.0, a.1), self.color(b.0, b.1));
        p.iter().zip(&q).map(|(p, q)| p.abs_diff(*q)).sum()
    }

    /// How visible the seam is if column `b` and what follows it is put behind the columns before `a`.
    fn seam(&self, rows: &Range<usize>, a: usize, b: usize) -> u32 {
        let beside =
            |y| (0..2 * MARGIN).map(move |i| self.difference((a + i - MARGIN, y), (b + i - MARGIN, y)));
        rows.clone().flat_map(beside).sum()
    }

    /// The same for row `b` below the rows before `a`, in the panel on the right.
    fn row_seam(&self, a: usize, b: usize) -> u32 {
        let beside =
            |x| (0..2 * MARGIN).map(move |i| self.difference((x, a + i - MARGIN), (x, b + i - MARGIN)));
        PANEL.flat_map(beside).sum()
    }
}

/// How many pixels on each side of a seam are compared.
const MARGIN: usize = 4;

/// The picture has five bands that can be lengthened separately. For each: its rows, and the columns
/// between which it has nothing but a pattern, with the share of the extra width that goes there, in
/// halves.
type Band = (Range<usize>, &'static [(usize, usize, usize)]);
const BANDS: [Band; 5] = [
    (0..29, &[(60, 560, 2)]),
    (29..51, &[(40, 560, 2)]),
    (51..58, &[(60, 560, 2)]),
    (58..570, &[(100, 500, 2)]),                // behind the map
    (570..600, &[(38, 126, 1), (476, 560, 1)]), // on both sides of the ribbon
];

/// For each column of a band of the wide picture, the column of the original that it shows. Where the
/// band is lengthened, this goes back to an earlier column once or more, each time at the place where
/// the seam is least visible.
fn lengthen(picture: &Picture, (rows, patterns): &Band, extra: usize) -> Vec<usize> {
    let mut columns = Vec::with_capacity(VIEW_W as usize + extra);
    let mut next = 0;
    let mut halves_done = 0;
    for &(from, to, halves) in *patterns {
        let here = extra * (halves_done + halves) / 2 - extra * halves_done / 2;
        halves_done += halves;
        let jumps = (here * 5).div_ceil((to - from) * 3);
        for i in 0..jumps {
            let jump = here * (i + 1) / jumps - here * i / jumps;
            let first = (from + jump).max(next) + MARGIN;
            let cut = (first..to - MARGIN).min_by_key(|&a| picture.seam(rows, a, a - jump)).unwrap_or(first);
            columns.extend(next..cut);
            next = cut - jump;
        }
    }
    columns.extend(next..VIEW_W as usize);
    columns
}

/// The columns of the panel on the right, between its two pillars. From this row on, the panel has nothing
/// but a pattern for a while, which repeats after as many rows as are in `REPEATED`.
const PANEL: Range<usize> = 607..768;
const PATTERN_TOP: usize = 328;
const REPEATED: Range<usize> = 428..474;

/// For each row of the tall picture, the row of the original that it shows. Whole repeats of the pattern
/// cannot be seen. To make up for the rest, some rows are left out first, where that is least visible.
fn stack(picture: &Picture, extra: usize) -> Vec<usize> {
    let mut rows = Vec::with_capacity(VIEW_H as usize + extra);
    let repeats = extra.div_ceil(REPEATED.len());
    let skip = repeats * REPEATED.len() - extra;
    let mut next = 0;
    if skip > 0 {
        let cuts = PATTERN_TOP + MARGIN..REPEATED.start - skip;
        let cut = cuts.min_by_key(|&a| picture.row_seam(a, a + skip)).unwrap_or(PATTERN_TOP);
        rows.extend(0..cut);
        next = cut + skip;
    }
    for _ in 0..repeats {
        rows.extend(next..REPEATED.end);
        next = REPEATED.start;
    }
    rows.extend(next..VIEW_H as usize);
    rows
}

/// The columns of the pillars, on the left of the map and on both sides of the panel, and the rows between
/// which they have nothing but stone.
const PILLARS: [(Range<usize>, Range<usize>); 3] =
    [(0..10, 180..470), (585..607, 340..505), (768..800, 340..505)];

/// The same for a pillar. It has no pattern, only shading, so this goes back and forth: where it turns
/// round, the shading does not change.
fn stack_pillar(stone: &Range<usize>, extra: usize) -> Vec<usize> {
    let mut rows = Vec::with_capacity(VIEW_H as usize + extra);
    rows.extend(0..stone.end);
    let turns = extra.div_ceil(2 * stone.len());
    for i in 0..turns {
        let here = extra * (i + 1) / turns - extra * i / turns;
        rows.extend((stone.end - here.div_ceil(2)..stone.end).rev());
        rows.extend(stone.end - here / 2..stone.end);
    }
    rows.extend(stone.end..VIEW_H as usize);
    rows
}

/// The picture of the frame for the current size.
struct LargePicture {
    /// What it was made from: the original's number, header and pixels.
    source: [usize; 3],
    size: (i32, i32),
    header: Vec<u32>,
    bits: Vec<u32>,
}

static LARGE_PICTURE: MainThread<core::cell::RefCell<Option<LargePicture>>> =
    MainThread::new(core::cell::RefCell::new(None));

/// Makes the picture of the frame larger.
fn enlarge(picture: &Picture, source: [usize; 3], size: (i32, i32)) -> LargePicture {
    let (width, height) = (size.0 as usize, size.1 as usize);
    let (old_stride, new_stride) = (picture.stride(VIEW_W as usize), picture.stride(width));
    let bpp = picture.bytes_per_pixel();
    let mut header = alloc::vec![0u32; picture.header_size().div_ceil(4)];
    let mut bits = alloc::vec![0u32; new_stride * height / 4];
    // SAFETY: the header and its colour table are this long, and so is the copy.
    let bottom_up = unsafe {
        core::ptr::copy_nonoverlapping(picture.header_at as *const u32, header.as_mut_ptr(), header.len());
        let new = &mut *header.as_mut_ptr().cast::<Header>();
        new.width = size.0;
        new.height = size.1 * new.height.signum();
        new.image_size = (new_stride * height) as u32;
        new.height > 0
    };
    let target = bits.as_mut_ptr() as usize;
    let rows = stack(picture, height - VIEW_H as usize);
    let pillars = PILLARS.map(|(columns, stone)| (columns, stack_pillar(&stone, height - VIEW_H as usize)));
    for band in &BANDS {
        let columns = lengthen(picture, band, width - VIEW_W as usize);
        for (y, &row) in rows.iter().enumerate().filter(|(_, row)| band.0.contains(row)) {
            let new_row = if bottom_up { height - 1 - y } else { y };
            let to = target + new_row * new_stride;
            for (x, column) in columns.iter().enumerate() {
                let pillar = pillars.iter().find(|(columns, _)| columns.contains(column));
                let row = pillar.map_or(row, |(_, rows)| rows[y]);
                let from = picture.bits + picture.row(row) * old_stride;
                // SAFETY: there is one column for each pixel of a row, all inside both pictures.
                unsafe {
                    core::ptr::copy_nonoverlapping(
                        (from + column * bpp) as *const u8,
                        (to + x * bpp) as *mut u8,
                        bpp,
                    );
                }
            }
        }
    }
    LargePicture { source, size, header, bits }
}

/// Draws the picture of the map screen's frame.
unsafe extern "thiscall" fn draw_frame_picture(view: usize, area: *const Rect) {
    // SAFETY: the game calls this with a picture view, whose picture is 0 or a picture object. The
    // object gets its own header and pixels back before anything else uses it.
    unsafe {
        let draw: Draw = core::mem::transmute(TPICTURE_DRAW);
        let dib = read(view + PICTURE_DIB);
        let size = (read(view + VIEW_WIDTH) as i32, read(view + VIEW_HEIGHT) as i32);
        if dib == 0 || size == (VIEW_W, VIEW_H) || size != VIEW.get() {
            return draw(view, area);
        }
        let (header_at, bits) = (read(dib + DIB_HEADER), read(dib + DIB_BITS));
        let picture = Picture { header: *(header_at as *const Header), header_at, bits };
        let h = picture.header;
        if (h.width, h.height.abs()) != (VIEW_W, VIEW_H) || !matches!(h.bits_per_pixel, 8 | 16) {
            return draw(view, area);
        }
        let mut large = LARGE_PICTURE.borrow_mut();
        // The two screens have different pictures, which can end up in the same place in memory.
        let source = [read(view + PICTURE_NUMBER) & 0xffff, header_at, bits];
        if !large.as_ref().is_some_and(|p| p.source == source && p.size == size) {
            *large = Some(enlarge(&picture, source, size));
        }
        if let Some(p) = large.as_ref() {
            *((dib + DIB_HEADER) as *mut usize) = p.header.as_ptr() as usize;
            *((dib + DIB_BITS) as *mut usize) = p.bits.as_ptr() as usize;
            draw(view, area);
            *((dib + DIB_HEADER) as *mut usize) = header_at;
            *((dib + DIB_BITS) as *mut usize) = bits;
        }
    }
}
