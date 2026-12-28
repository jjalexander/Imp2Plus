//! Back buffers, and showing them scaled.
//!
//! The game draws each window at its original size into a back buffer. The parts it changed are
//! scaled onto the real window whenever the game waits for input, and at least every 30 ms or so.

use alloc::vec;
use alloc::vec::Vec;
use core::cell::RefCell;
use core::sync::atomic::{AtomicU32, Ordering};

use crate::log::{self, log};
use crate::state::MainThread;
use crate::win32::{
    BitmapInfo, CreateCompatibleDC, CreateDIBSection, DCB_ENABLE, DCB_RESET, DCB_SET, DeleteDC, DeleteObject,
    GdiFlush, GetBoundsRect, GetDC, GetTickCount, Handle, IsWindowVisible, Rect, ReleaseDC, RestoreDC,
    SaveDC, SelectObject, SetBoundsRect, SetDIBitsToDevice, logical_to_device,
};
use crate::window::{self, LAYOUT, Win, ceil, floor, physical_client, physical_origin, virtual_client};

const DIB_RGB_COLORS: u32 = 0;

/// Longest time between two updates of the screen while the game keeps drawing, in milliseconds.
const UPDATE_INTERVAL: u32 = 30;

/// A picture of a window's client area at the game's own size, 32 bits per pixel, top row first.
#[derive(Clone, Copy)]
pub struct Back {
    pub dc: Handle,
    bitmap: Handle,
    /// What the DC held before; it has to be put back before the bitmap can be deleted.
    default_bitmap: Handle,
    pixels: *mut u32,
    w: i32,
    h: i32,
}

impl Back {
    fn new(w: i32, h: i32) -> Option<Self> {
        let screen = GetDC(0);
        let dc = CreateCompatibleDC(screen);
        ReleaseDC(0, screen);
        if dc == 0 {
            return None;
        }
        let mut pixels = core::ptr::null_mut();
        let bitmap =
            CreateDIBSection(dc, &BitmapInfo::top_down_32bit(w, h), DIB_RGB_COLORS, &mut pixels, 0, 0);
        if bitmap == 0 {
            DeleteDC(dc);
            return None;
        }
        let default_bitmap = SelectObject(dc, bitmap);
        SetBoundsRect(dc, None, DCB_ENABLE | DCB_RESET);
        Some(Self { dc, bitmap, default_bitmap, pixels, w, h })
    }

    pub fn free(self) {
        SelectObject(self.dc, self.default_bitmap);
        DeleteDC(self.dc);
        DeleteObject(self.bitmap);
    }

    /// The pixels, as they are after all drawing so far.
    fn pixels(&self) -> &[u32] {
        GdiFlush();
        // SAFETY: the bitmap has w * h pixels and exists as long as this value is in use.
        unsafe { core::slice::from_raw_parts(self.pixels, (self.w * self.h) as usize) }
    }

    fn copy_from(&self, other: &Self) {
        let (w, h) = (self.w.min(other.w) as usize, self.h.min(other.h) as usize);
        let source = other.pixels();
        // SAFETY: as in `pixels`; this is another bitmap, so the two do not overlap.
        let target = unsafe { core::slice::from_raw_parts_mut(self.pixels, (self.w * self.h) as usize) };
        let rows = target.chunks_exact_mut(self.w as usize).zip(source.chunks_exact(other.w as usize));
        for (to, from) in rows.take(h) {
            to[..w].copy_from_slice(&from[..w]);
        }
    }
}

/// Size a window's back buffer should have.
fn wanted_size(w: &Win) -> (i32, i32) {
    let (cw, ch) = virtual_client(w);
    (cw.max(1), ch.max(1))
}

fn resize_back(w: &Win) {
    w.resize_pending.set(false);
    let (cw, ch) = wanted_size(w);
    let Some(old) = w.back.get() else { return };
    if (cw, ch) == (old.w, old.h) {
        return;
    }
    if let Some(new) = Back::new(cw, ch) {
        new.copy_from(&old);
        w.back.set(Some(new));
        old.free();
    }
}

/// Keeps the back buffer the size of the window's client area.
pub fn check_back(w: &Win) {
    let Some(back) = w.back.get() else { return };
    if w.draw.get() && wanted_size(w) != (back.w, back.h) {
        if w.users.get() == 0 {
            resize_back(w);
        } else {
            w.resize_pending.set(true);
        }
    }
}

/// Marks a virtual client rectangle as changed.
pub fn add_dirty(w: &Win, r: &Rect) {
    let (cw, ch) = virtual_client(w);
    let r = r.intersection(&Rect::new(0, 0, cw, ch));
    if !r.is_empty() {
        w.dirty.set(Some(w.dirty.get().map_or(r, |d| d.union(&r))));
    }
}

/// Marks what the game has drawn since the last time as changed. GDI keeps track of it.
fn collect_drawing(w: &Win, back: &Back) {
    let mut r = Rect::default();
    if GetBoundsRect(back.dc, &mut r, DCB_RESET) & DCB_SET == DCB_SET {
        logical_to_device(back.dc, &mut r);
        let r = Rect::new(r.left.min(r.right), r.top.min(r.bottom), r.left.max(r.right), r.top.max(r.bottom));
        add_dirty(w, &r);
    }
}

/// How to compute one row or column of the scaled picture: mix source pixels `a` and `b`, with
/// `weight` / 256 of `b`.
#[derive(Clone, Copy)]
struct Tap {
    a: u32,
    b: u32,
    weight: u32,
}

/// What a set of taps was computed for.
#[derive(Clone, Copy, PartialEq, Eq)]
struct TapsKey {
    layout: u32,
    virtual_origin: (i32, i32),
    physical_origin: (i32, i32),
    source: (i32, i32),
    target: (i32, i32),
}

/// The taps for all columns and rows of a window.
pub struct Taps {
    key: Option<TapsKey>,
    columns: Vec<Tap>,
    rows: Vec<Tap>,
}

impl Taps {
    pub const fn new() -> Self {
        Self { key: None, columns: Vec::new(), rows: Vec::new() }
    }

    fn update(&mut self, key: TapsKey) {
        if self.key != Some(key) {
            let l = LAYOUT.get();
            let offset = (key.physical_origin.0 - l.x, key.physical_origin.1 - l.y);
            self.columns = build_taps(key.target.0, offset.0, l.sx, key.virtual_origin.0, key.source.0);
            self.rows = build_taps(key.target.1, offset.1, l.sy, key.virtual_origin.1, key.source.1);
            self.key = Some(key);
        }
    }
}

/// Taps for `count` screen pixels that start `offset` pixels into the picture, for a window whose
/// client area starts at `origin` in the game's coordinates and has `source` pixels.
fn build_taps(count: i32, offset: i32, scale: f64, origin: i32, source: i32) -> Vec<Tap> {
    (0..count)
        .map(|i| {
            // Position in the source picture, in pixels from the first pixel's centre.
            let u = (f64::from(offset + i) + 0.5) / scale - f64::from(origin) - 0.5;
            let mut first = floor(u);
            let mut weight = ((u - f64::from(first)) * 256.0 + 0.5) as u32;
            if weight >= 256 {
                first += 1;
                weight = 0;
            }
            let (a, b) = (first.clamp(0, source - 1) as u32, (first + 1).clamp(0, source - 1) as u32);
            Tap { a, b, weight: if a == b { 0 } else { weight } }
        })
        .collect()
}

#[inline]
fn mix(a: u32, b: u32, weight: u32) -> u32 {
    let inverse = 256 - weight;
    let red_blue = (((a & 0x00FF_00FF) * inverse + (b & 0x00FF_00FF) * weight) >> 8) & 0x00FF_00FF;
    let green = (((a & 0x0000_FF00) * inverse + (b & 0x0000_FF00) * weight) >> 8) & 0x0000_FF00;
    red_blue | green
}

/// A colour as a 15-bit display shows it.
///
/// The game was made for a 16-bit display, and nearly everything it draws has been reduced to 15 bits
/// first. The tile behind the selected unit has not, every other time the unit flashes. On a 16-bit
/// display that makes no difference, but here it would show as a faint flashing square.
#[inline]
fn to_15_bit(color: u32) -> u32 {
    let high = color & 0x00F8_F8F8;
    high | ((high >> 5) & 0x0007_0707)
}

/// The scaled part on its way to the screen; kept to save allocating it for every update.
static SCALED: MainThread<RefCell<Vec<u32>>> = MainThread::new(RefCell::new(Vec::new()));

/// Shows a virtual rectangle of a window's back buffer on the real window.
fn present(w: &Win, back: &Back, changed: &Rect) {
    let l = LAYOUT.get();
    let (virt, phys) = (window::virtual_origin(w), physical_origin(w));
    let (pw, ph) = physical_client(w);
    let (vw, vh) = virtual_client(w);
    let (sw, sh) = (vw.min(back.w), vh.min(back.h));
    if pw <= 0 || ph <= 0 || sw <= 0 || sh <= 0 {
        return;
    }

    // Screen pixels that any changed pixel can affect, with some to spare.
    let first = |v: i32, origin: i32, scale: f64, offset: i32| {
        (floor((f64::from(v) - 0.5 + f64::from(origin)) * scale - 0.5 - f64::from(offset)) - 1).max(0)
    };
    let last = |v: i32, origin: i32, scale: f64, offset: i32, size: i32| {
        (ceil((f64::from(v) + 0.5 + f64::from(origin)) * scale - 0.5 - f64::from(offset)) + 2).min(size)
    };
    let part = Rect {
        left: first(changed.left, virt.x, l.sx, phys.x - l.x),
        top: first(changed.top, virt.y, l.sy, phys.y - l.y),
        right: last(changed.right, virt.x, l.sx, phys.x - l.x, pw),
        bottom: last(changed.bottom, virt.y, l.sy, phys.y - l.y, ph),
    };
    if part.is_empty() {
        return;
    }

    let mut taps = w.taps.borrow_mut();
    taps.update(TapsKey {
        layout: l.version,
        virtual_origin: (virt.x, virt.y),
        physical_origin: (phys.x, phys.y),
        source: (sw, sh),
        target: (pw, ph),
    });
    let columns = &taps.columns[part.left as usize..part.right as usize];
    let rows = &taps.rows[part.top as usize..part.bottom as usize];

    let mut scaled = SCALED.borrow_mut();
    let size = columns.len() * rows.len();
    if scaled.len() < size {
        *scaled = vec![0; size];
    }
    let pixels = back.pixels();
    let stride = back.w as usize;
    for (out, tap) in scaled.chunks_exact_mut(columns.len()).zip(rows) {
        let row = |i: u32| &pixels[i as usize * stride..(i as usize + 1) * stride];
        scale_row(out, columns, row(tap.a), row(tap.b), tap.weight);
    }

    let dc = GetDC(w.h.get());
    if dc != 0 {
        let (cw, ch) = (part.width(), part.height());
        // SAFETY: `scaled` holds at least cw * ch pixels, as the description says.
        unsafe {
            SetDIBitsToDevice(
                dc,
                part.left,
                part.top,
                cw as u32,
                ch as u32,
                0,
                0,
                0,
                ch as u32,
                scaled.as_ptr(),
                &BitmapInfo::top_down_32bit(cw, ch),
                DIB_RGB_COLORS,
            );
        }
        ReleaseDC(w.h.get(), dc);
    }
}

fn scale_row(out: &mut [u32], columns: &[Tap], row_a: &[u32], row_b: &[u32], weight: u32) {
    // SAFETY: `build_taps` limits every tap to the source width, which is at most the row's length.
    let at = |row: &[u32], i: u32| to_15_bit(unsafe { *row.get_unchecked(i as usize) });
    let across =
        |row, t: &Tap| if t.weight == 0 { at(row, t.a) } else { mix(at(row, t.a), at(row, t.b), t.weight) };
    if weight == 0 {
        for (pixel, t) in out.iter_mut().zip(columns) {
            *pixel = across(row_a, t);
        }
    } else {
        for (pixel, t) in out.iter_mut().zip(columns) {
            *pixel = mix(across(row_a, t), across(row_b, t), weight);
        }
    }
}

/// Shows everything that changed in a window.
pub fn flush(w: &Win) {
    let Some(back) = w.back.get() else { return };
    if w.users.get() > 0 {
        collect_drawing(w, &back);
    }
    if let Some(changed) = w.dirty.take()
        && IsWindowVisible(w.h.get()) != 0
    {
        present(w, &back, &changed);
    }
}

/// When the screen was updated last. Another thread uses this to see whether the game still does anything.
pub static LAST_FLUSH: AtomicU32 = AtomicU32::new(0);

pub fn flush_all() {
    LAST_FLUSH.store(GetTickCount(), Ordering::Relaxed);
    window::all().filter(|w| w.draw.get()).for_each(flush);
}

/// Gives the game a device context on a window's back buffer. None if there is no memory for one; the
/// game then has to draw on the window itself.
pub fn acquire(w: &Win) -> Option<Handle> {
    if w.back.get().is_none() {
        let (cw, ch) = wanted_size(w);
        w.back.set(Back::new(cw, ch));
        if w.back.get().is_none() && log::count(acquire as fn(_) -> _ as usize).is_some() {
            log!("no memory for a picture of {cw}x{ch}");
        }
    }
    let dc = w.back.get()?.dc;
    if w.users.replace(w.users.get() + 1) == 0 {
        w.saved_dc.set(SaveDC(dc));
    }
    Some(dc)
}

/// The game is done with a device context from `acquire`.
pub fn release(w: &Win) {
    let Some(back) = w.back.get() else { return };
    collect_drawing(w, &back);
    match w.users.get() {
        0 => {}
        1 => {
            w.users.set(0);
            RestoreDC(back.dc, w.saved_dc.get());
            SetBoundsRect(back.dc, None, DCB_ENABLE);
            if w.resize_pending.get() {
                resize_back(w);
            }
        }
        users => w.users.set(users - 1),
    }
    if GetTickCount().wrapping_sub(LAST_FLUSH.load(Ordering::Relaxed)) > UPDATE_INTERVAL {
        flush_all();
    }
}
