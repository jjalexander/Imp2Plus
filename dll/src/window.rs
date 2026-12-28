//! The game's windows, and the conversion between the two coordinate systems.
//!
//! "Virtual" coordinates are the game's 800x600 world, which is larger on the map. "Physical"
//! coordinates are real pixels. The game area is the rectangle of the same shape inside the frame's
//! client area that shows the picture.

use alloc::boxed::Box;
use core::cell::{Cell, RefCell};

use crate::on_main;
use crate::scale::{Back, Taps};
use crate::state::{Global, MainThread};
use crate::win32::{
    ClientToScreen, DeleteObject, GetClientRect, GetWindowRect, Handle, PaintStruct, Point, Rect, WndProc,
    client_origin,
};

/// The game's own client size.
pub const VIEW_W: i32 = 800;
pub const VIEW_H: i32 = 600;

/// Size of the client area that the game draws now: `VIEW_W` x `VIEW_H`, or wider or taller on the map.
pub static VIEW: Global<(i32, i32)> = Global::new((VIEW_W, VIEW_H));

pub fn view_w() -> i32 {
    VIEW.get().0
}

pub fn view_h() -> i32 {
    VIEW.get().1
}

const MAX_WINDOWS: usize = 256;
/// How deep windows can be nested.
const MAX_DEPTH: usize = 64;
/// How deep paints of one window can be nested.
pub const MAX_PAINTS: usize = 4;

/// Position of a window in virtual coordinates, relative to its parent's client area.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Place {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

/// What this DLL knows about one of the game's windows.
pub struct Win {
    pub h: Cell<Handle>,
    pub parent: Cell<Handle>,
    /// The window procedure is the game's: give it 800x600-based coordinates.
    pub virt: Cell<bool>,
    /// The game draws into it: redirect the drawing to the back buffer.
    pub draw: Cell<bool>,
    /// The main game view: its client area always covers the whole picture.
    pub pin: Cell<bool>,
    pub place: Cell<Place>,
    /// Widths of the four borders around the client area, the same number of pixels in both worlds.
    pub border: Cell<Rect>,
    /// The window procedure that was there before this DLL's.
    pub inner: Cell<WndProc>,
    /// More than 0 while this DLL moves the window itself.
    pub moving: Cell<u32>,
    /// The user is dragging the window by its title bar.
    pub dragged: Cell<bool>,
    /// Standard controls: the font the game set, the scaled copy in use, and its layout version.
    pub game_font: Cell<Handle>,
    pub scaled_font: Cell<Handle>,
    pub font_version: Cell<u32>,
    pub back: Cell<Option<Back>>,
    /// How many device contexts the game holds on the back buffer.
    pub users: Cell<u32>,
    pub saved_dc: Cell<i32>,
    pub resize_pending: Cell<bool>,
    /// The part of the back buffer that still has to be shown.
    pub dirty: Cell<Option<Rect>>,
    pub paints: [Cell<(PaintStruct, i32)>; MAX_PAINTS],
    pub paint_depth: Cell<usize>,
    pub taps: RefCell<Taps>,
}

impl Win {
    fn new() -> Self {
        Self {
            h: Cell::new(0),
            parent: Cell::new(0),
            virt: Cell::new(false),
            draw: Cell::new(false),
            pin: Cell::new(false),
            place: Cell::new(Place { x: 0, y: 0, w: 0, h: 0 }),
            border: Cell::new(Rect::new(0, 0, 0, 0)),
            inner: Cell::new(0),
            moving: Cell::new(0),
            dragged: Cell::new(false),
            game_font: Cell::new(0),
            scaled_font: Cell::new(0),
            font_version: Cell::new(0),
            back: Cell::new(None),
            users: Cell::new(0),
            saved_dc: Cell::new(0),
            resize_pending: Cell::new(false),
            dirty: Cell::new(None),
            paints: [const { Cell::new((PaintStruct::EMPTY, 0)) }; MAX_PAINTS],
            paint_depth: Cell::new(0),
            taps: RefCell::new(Taps::new()),
        }
    }

    /// Frees what the entry owns and makes it ready for another window.
    fn clear(&self) {
        self.h.set(0);
        self.parent.set(0);
        self.virt.set(false);
        self.draw.set(false);
        self.pin.set(false);
        self.place.set(Place::default());
        self.border.set(Rect::default());
        self.inner.set(0);
        self.moving.set(0);
        self.dragged.set(false);
        self.game_font.set(0);
        if self.scaled_font.get() != 0 {
            DeleteObject(self.scaled_font.replace(0));
        }
        self.font_version.set(0);
        if let Some(back) = self.back.take() {
            back.free();
        }
        self.users.set(0);
        self.resize_pending.set(false);
        self.dirty.set(None);
        self.paint_depth.set(0);
        *self.taps.borrow_mut() = Taps::new();
    }

    pub fn is_frame(&self) -> bool {
        self.h.get() == FRAME.get()
    }
}

type Entries = MainThread<[Cell<Option<&'static Win>>; MAX_WINDOWS]>;

/// All entries made so far; one with `h` 0 is free for the next window. Entries are never deleted, so
/// a window procedure that is still running for a destroyed window finds an empty entry instead of
/// freed memory.
static ENTRIES: Entries = MainThread::new([const { Cell::new(None) }; MAX_WINDOWS]);
/// The entries in use, in the order the windows were created.
static LIST: Entries = MainThread::new([const { Cell::new(None) }; MAX_WINDOWS]);

/// The game's main window, once found.
pub static FRAME: Global<Handle> = Global::new(0);
/// Whether scaling is in effect.
pub static ACTIVE: Global<bool> = Global::new(false);

/// All known windows, oldest first. Windows may come and go during the loop.
pub fn all() -> impl Iterator<Item = &'static Win> {
    LIST.iter().map_while(Cell::get)
}

pub fn find(h: Handle) -> Option<&'static Win> {
    if h == 0 { None } else { all().find(|w| w.h.get() == h) }
}

pub fn find_by_dc(dc: Handle) -> Option<&'static Win> {
    if dc == 0 { None } else { all().find(|w| w.back.get().is_some_and(|b| b.dc == dc)) }
}

/// Whether this call is on the game's thread with scaling in effect.
pub fn scaling() -> bool {
    on_main() && ACTIVE.get()
}

/// A known window, if this call is one to translate.
pub fn managed(h: Handle) -> Option<&'static Win> {
    if scaling() { find(h) } else { None }
}

/// A known window whose drawing goes to a back buffer, if this call is one to redirect.
pub fn drawn(h: Handle) -> Option<&'static Win> {
    managed(h).filter(|w| w.draw.get())
}

pub fn add(h: Handle, parent: Handle) -> Option<&'static Win> {
    let place = LIST.iter().find(|entry| entry.get().is_none())?;
    let free = ENTRIES.iter().find(|entry| entry.get().is_none_or(|w| w.h.get() == 0))?;
    let w = free.get().unwrap_or_else(|| Box::leak(Box::new(Win::new())));
    free.set(Some(w));
    w.h.set(h);
    w.parent.set(parent);
    place.set(Some(w));
    Some(w)
}

pub fn remove(w: &'static Win) {
    if let Some(i) = LIST.iter().position(|entry| entry.get().is_some_and(|e| core::ptr::eq(e, w))) {
        for j in i..MAX_WINDOWS {
            LIST[j].set(LIST.get(j + 1).and_then(Cell::get));
        }
    }
    w.clear();
}

/// Where the picture is inside the frame's client area, and how much it is scaled.
#[derive(Clone, Copy)]
pub struct Layout {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub sx: f64,
    pub sy: f64,
    /// Changes with every new layout, so that anything computed for an old one is recognised.
    pub version: u32,
}

pub static LAYOUT: Global<Layout> =
    Global::new(Layout { x: 0, y: 0, w: VIEW_W, h: VIEW_H, sx: 1.0, sy: 1.0, version: 1 });

pub fn floor(v: f64) -> i32 {
    let i = v as i32;
    if f64::from(i) > v { i - 1 } else { i }
}

pub fn ceil(v: f64) -> i32 {
    -floor(-v)
}

fn to_f(v: i32) -> f64 {
    f64::from(v)
}

/// Origin of a window's client area in virtual frame coordinates.
pub fn virtual_origin(w: &Win) -> Point {
    let (mut w, mut origin) = (w, Point::default());
    for _ in 0..MAX_DEPTH {
        if w.is_frame() {
            break;
        }
        let (place, border) = (w.place.get(), w.border.get());
        origin.x += place.x + border.left;
        origin.y += place.y + border.top;
        match find(w.parent.get()) {
            Some(parent) => w = parent,
            None => break,
        }
    }
    origin
}

/// The borders to leave out when a window's rectangle is scaled. Windows draws the borders and the title
/// bar of the game's own windows in their normal size, around the scaled client area.
fn unscaled_border(w: &Win) -> Rect {
    if w.virt.get() { w.border.get() } else { Rect::default() }
}

/// Physical window rectangle of a child, in frame-client coordinates.
fn physical_rect_in_frame(w: &Win) -> Rect {
    let l = LAYOUT.get();
    let parent = find(w.parent.get()).map_or(Point::default(), virtual_origin);
    let (place, border) = (w.place.get(), unscaled_border(w));
    let x = |v: i32| l.x + floor(to_f(v) * l.sx + 0.5);
    let y = |v: i32| l.y + floor(to_f(v) * l.sy + 0.5);
    Rect {
        left: x(parent.x + place.x + border.left) - border.left,
        top: y(parent.y + place.y + border.top) - border.top,
        right: x(parent.x + place.x + place.w - border.right) + border.right,
        bottom: y(parent.y + place.y + place.h - border.bottom) + border.bottom,
    }
}

/// Where a child is in virtual coordinates if its window is at `p`, a physical position relative to its
/// parent's client area.
pub fn position_to_virtual(w: &Win, p: Point) -> Point {
    let (l, border) = (LAYOUT.get(), unscaled_border(w));
    let (o, a) = find(w.parent.get())
        .map_or_else(Default::default, |parent| (physical_origin(parent), virtual_origin(parent)));
    Point {
        x: floor(to_f(o.x + p.x + border.left - l.x) / l.sx + 0.5) - border.left - a.x,
        y: floor(to_f(o.y + p.y + border.top - l.y) / l.sy + 0.5) - border.top - a.y,
    }
}

/// Origin of a window's client area in physical frame-client coordinates.
pub fn physical_origin(w: &Win) -> Point {
    if w.is_frame() {
        return Point::default();
    }
    let (r, border) = (physical_rect_in_frame(w), w.border.get());
    Point { x: r.left + border.left, y: r.top + border.top }
}

/// Physical window rectangle of a child, relative to its parent's client area.
pub fn physical_rect(w: &Win) -> Rect {
    let r = physical_rect_in_frame(w);
    let o = find(w.parent.get()).map_or(Point::default(), physical_origin);
    Rect::new(r.left - o.x, r.top - o.y, r.right - o.x, r.bottom - o.y)
}

/// Client size as the game sees it.
pub fn virtual_client(w: &Win) -> (i32, i32) {
    if w.is_frame() {
        return VIEW.get();
    }
    let (place, border) = (w.place.get(), w.border.get());
    ((place.w - border.left - border.right).max(0), (place.h - border.top - border.bottom).max(0))
}

/// Real client size of a child.
pub fn physical_client(w: &Win) -> (i32, i32) {
    let (r, border) = (physical_rect_in_frame(w), w.border.get());
    (r.width() - border.left - border.right, r.height() - border.top - border.bottom)
}

/// Keeps the main view on the whole picture. The game's windowed mode, a leftover developer feature,
/// moves the view to 0,0, which shows its 2-pixel border and cuts 4 pixels off the picture. The
/// fullscreen mode places it so that the client area exactly covers 800x600; this does the same.
pub fn pin(w: &Win) {
    if w.pin.get() {
        let b = w.border.get();
        w.place.set(Place {
            x: -b.left,
            y: -b.top,
            w: view_w() + b.left + b.right,
            h: view_h() + b.top + b.bottom,
        });
    }
}

/// Measures a window's borders.
pub fn update_border(w: &Win) {
    let h = w.h.get();
    let (mut window, mut client, mut o) = (Rect::default(), Rect::default(), Point::default());
    if GetWindowRect(h, &mut window) == 0
        || GetClientRect(h, &mut client) == 0
        || ClientToScreen(h, &mut o) == 0
    {
        return;
    }
    let mut border = Rect {
        left: o.x - window.left,
        top: o.y - window.top,
        right: window.right - (o.x + client.right),
        bottom: window.bottom - (o.y + client.bottom),
    };
    if [border.left, border.top, border.right, border.bottom].iter().any(|b| !(0..=64).contains(b)) {
        border = Rect::default();
    }
    w.border.set(border);
    pin(w);
}

pub fn client_to_virtual(w: &Win, p: Point) -> Point {
    let (l, f, a) = (LAYOUT.get(), physical_origin(w), virtual_origin(w));
    Point {
        x: floor((to_f(f.x + p.x - l.x) + 0.5) / l.sx) - a.x,
        y: floor((to_f(f.y + p.y - l.y) + 0.5) / l.sy) - a.y,
    }
}

pub fn client_to_physical(w: &Win, p: Point) -> Point {
    let (l, f, a) = (LAYOUT.get(), physical_origin(w), virtual_origin(w));
    Point {
        x: l.x + floor((to_f(a.x + p.x) + 0.5) * l.sx) - f.x,
        y: l.y + floor((to_f(a.y + p.y) + 0.5) * l.sy) - f.y,
    }
}

/// Converts a client rectangle to physical coordinates, rounded outwards. `margin` is added first,
/// in virtual pixels, because the scaling filter mixes neighbouring pixels.
pub fn rect_to_physical(w: &Win, r: &Rect, margin: i32) -> Rect {
    let (l, f, a) = (LAYOUT.get(), physical_origin(w), virtual_origin(w));
    Rect {
        left: l.x + floor(to_f(a.x + r.left - margin) * l.sx) - f.x,
        top: l.y + floor(to_f(a.y + r.top - margin) * l.sy) - f.y,
        right: l.x + ceil(to_f(a.x + r.right + margin) * l.sx) - f.x,
        bottom: l.y + ceil(to_f(a.y + r.bottom + margin) * l.sy) - f.y,
    }
}

/// Converts a client rectangle to virtual coordinates, rounded outwards and clipped to the client area.
pub fn rect_to_virtual(w: &Win, r: &Rect) -> Rect {
    let (l, f, a) = (LAYOUT.get(), physical_origin(w), virtual_origin(w));
    let (cw, ch) = virtual_client(w);
    Rect {
        left: (floor(to_f(f.x + r.left - l.x) / l.sx) - a.x).max(0),
        top: (floor(to_f(f.y + r.top - l.y) / l.sy) - a.y).max(0),
        right: (ceil(to_f(f.x + r.right - l.x) / l.sx) - a.x).min(cw),
        bottom: (ceil(to_f(f.y + r.bottom - l.y) / l.sy) - a.y).min(ch),
    }
}

/// Screen position of the picture. Screen coordinates the game sees keep this point where it really
/// is, and measure distances from it in the game's own pixels.
fn picture_on_screen() -> Point {
    let (o, l) = (client_origin(FRAME.get()), LAYOUT.get());
    Point { x: o.x + l.x, y: o.y + l.y }
}

pub fn screen_to_virtual(p: Point) -> Point {
    let (o, l) = (picture_on_screen(), LAYOUT.get());
    Point { x: o.x + floor((to_f(p.x - o.x) + 0.5) / l.sx), y: o.y + floor((to_f(p.y - o.y) + 0.5) / l.sy) }
}

pub fn screen_to_physical(p: Point) -> Point {
    let (o, l) = (picture_on_screen(), LAYOUT.get());
    Point { x: o.x + floor((to_f(p.x - o.x) + 0.5) * l.sx), y: o.y + floor((to_f(p.y - o.y) + 0.5) * l.sy) }
}

/// Screen position of a window's client area as the game sees it.
pub fn client_on_virtual_screen(h: Handle) -> Point {
    if h == 0 {
        return Point::default();
    }
    if let Some(w) = find(h) {
        let (o, a) = (picture_on_screen(), virtual_origin(w));
        return Point { x: o.x + a.x, y: o.y + a.y };
    }
    screen_to_virtual(client_origin(h))
}
