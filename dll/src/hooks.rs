//! Replacements for the Windows functions the game calls. They translate between the game's 800x600
//! world and the real window, and pass everything else on.
//!
//! The game can call them from any thread. Only calls on its main thread, for windows this DLL knows,
//! are translated; `managed`, `drawn` and `scaling` check that.

#![allow(non_snake_case)]
// Every hook receives what the game passed to the Windows function it replaces, under the same rules.
#![allow(clippy::missing_safety_doc, clippy::too_many_arguments, unsafe_op_in_unsafe_fn)]

use core::ffi::c_char;

use crate::crash::trace_game;
use crate::events::Text;
use crate::frame::{ensure_frame, fix_ex_style, fix_style, pack, sync_frame, unpack};
use crate::log::log;
use crate::on_main;
use crate::scale::{acquire, add_dirty, flush, flush_all, release};
use crate::state::Global;
use crate::win32::{self, *};
use crate::window::{
    self, MAX_PAINTS, VIEW_H, VIEW_W, client_on_virtual_screen, client_to_physical, client_to_virtual, drawn,
    find, find_by_dc, managed, rect_to_physical, rect_to_virtual, scaling, screen_to_physical,
    screen_to_virtual, view_h, view_w, virtual_client,
};

/// Declares the hooked functions: `real::X` calls the function the game would have called, and
/// `install` puts `hook` functions into the import table.
macro_rules! hooks {
    ($($dll:literal: $(fn $name:ident($($arg:ident: $type:ty),*) -> $result:ty;)*)*) => {
        mod slot {
            #![allow(non_upper_case_globals)]
            use core::sync::atomic::AtomicUsize;
            $($(pub static $name: AtomicUsize = AtomicUsize::new(0);)*)*
        }

        /// What the game's import table held before.
        mod real {
            use crate::win32::*;
            $($(pub unsafe fn $name($($arg: $type),*) -> $result {
                let address = super::slot::$name.load(core::sync::atomic::Ordering::Relaxed);
                // SAFETY: `install` stored the address of this very function before any hook could run.
                let function: unsafe extern "system" fn($($type),*) -> $result =
                    unsafe { core::mem::transmute(address) };
                unsafe { function($($arg),*) }
            })*)*
        }

        pub fn install() -> bool {
            let mut done = true;
            $($({
                let hook: unsafe extern "system" fn($($type),*) -> $result = $name;
                let name = unsafe {
                    // SAFETY: `concat!` adds the only nul, at the end.
                    core::ffi::CStr::from_bytes_with_nul_unchecked(concat!(stringify!($name), "\0").as_bytes())
                };
                if !crate::imports::replace($dll, name, hook as usize, &slot::$name) {
                    log!("the game doesn't import {}", stringify!($name));
                    done = false;
                }
            })*)*
            done
        }
    };
}

hooks! {
    c"USER32.dll":
    fn GetDC(h: Handle) -> Handle;
    fn GetWindowDC(h: Handle) -> Handle;
    fn ReleaseDC(h: Handle, dc: Handle) -> i32;
    fn BeginPaint(h: Handle, paint: *mut PaintStruct) -> Handle;
    fn EndPaint(h: Handle, paint: *const PaintStruct) -> i32;
    fn GetClientRect(h: Handle, rect: *mut Rect) -> i32;
    fn GetWindowRect(h: Handle, rect: *mut Rect) -> i32;
    fn ClientToScreen(h: Handle, point: *mut Point) -> i32;
    fn ScreenToClient(h: Handle, point: *mut Point) -> i32;
    fn MapWindowPoints(from: Handle, to: Handle, points: *mut Point, count: u32) -> i32;
    fn GetCursorPos(point: *mut Point) -> i32;
    fn GetMessagePos() -> u32;
    fn WindowFromPoint(x: i32, y: i32) -> Handle;
    fn GetMessageA(msg: *mut Msg, h: Handle, first: u32, last: u32) -> i32;
    fn PeekMessageA(msg: *mut Msg, h: Handle, first: u32, last: u32, flags: u32) -> i32;
    fn WaitMessage() -> i32;
    fn PostMessageA(h: Handle, message: u32, wparam: usize, lparam: isize) -> i32;
    fn MoveWindow(h: Handle, x: i32, y: i32, cx: i32, cy: i32, repaint: i32) -> i32;
    fn SetWindowPos(h: Handle, after: Handle, x: i32, y: i32, cx: i32, cy: i32, flags: u32) -> i32;
    fn DeferWindowPos(d: Handle, h: Handle, after: Handle, x: i32, y: i32, cx: i32, cy: i32, flags: u32) -> Handle;
    fn SetWindowPlacement(h: Handle, placement: *const WindowPlacement) -> i32;
    fn GetWindowPlacement(h: Handle, placement: *mut WindowPlacement) -> i32;
    fn ShowWindow(h: Handle, command: i32) -> i32;
    fn SetWindowLongA(h: Handle, index: i32, value: i32) -> i32;
    fn GetWindowLongA(h: Handle, index: i32) -> i32;
    fn InvalidateRect(h: Handle, rect: *const Rect, erase: i32) -> i32;
    fn InvalidateRgn(h: Handle, region: Handle, erase: i32) -> i32;
    fn ValidateRect(h: Handle, rect: *const Rect) -> i32;
    fn RedrawWindow(h: Handle, rect: *const Rect, region: Handle, flags: u32) -> i32;
    fn ScrollWindow(h: Handle, dx: i32, dy: i32, scroll: *const Rect, clip: *const Rect) -> i32;
    fn ScrollWindowEx(h: Handle, dx: i32, dy: i32, scroll: *const Rect, clip: *const Rect, region: Handle, update: *mut Rect, flags: u32) -> i32;
    fn TrackPopupMenu(menu: Handle, flags: u32, x: i32, y: i32, reserved: i32, h: Handle, rect: *const Rect) -> i32;
    fn MessageBoxA(h: Handle, text: *const core::ffi::c_char, title: *const core::ffi::c_char, kind: u32) -> i32;
    c"GDI32.dll":
    fn GetObjectType(object: Handle) -> u32;
    c"_INMM.dll": // the GOG release's stand-in for WINMM.dll
    fn timeGetTime() -> u32;
    fn mciSendCommandA(device: u32, command: u32, flags: u32, values: *mut u32) -> u32;
}

/* ------------------------------------------- drawing ------------------------------------------- */

unsafe extern "system" fn GetDC(h: Handle) -> Handle {
    match drawn(h).and_then(acquire) {
        Some(dc) => dc,
        None => real::GetDC(h),
    }
}

unsafe extern "system" fn GetWindowDC(h: Handle) -> Handle {
    match drawn(h).and_then(acquire) {
        Some(dc) => dc,
        None => real::GetWindowDC(h),
    }
}

/// The window whose back buffer a device context belongs to.
fn owner(dc: Handle) -> Option<&'static window::Win> {
    if on_main() { find_by_dc(dc) } else { None }
}

unsafe extern "system" fn ReleaseDC(h: Handle, dc: Handle) -> i32 {
    let Some(w) = owner(dc) else { return real::ReleaseDC(h, dc) };
    release(w);
    1
}

unsafe extern "system" fn BeginPaint(h: Handle, paint: *mut PaintStruct) -> Handle {
    let Some(w) = drawn(h).filter(|w| w.paint_depth.get() < MAX_PAINTS) else {
        return real::BeginPaint(h, paint);
    };
    let mut original = PaintStruct::EMPTY;
    if real::BeginPaint(h, &raw mut original) == 0 {
        return 0;
    }
    let Some(dc) = acquire(w) else {
        real::EndPaint(h, &raw const original);
        return real::BeginPaint(h, paint);
    };
    let r = rect_to_virtual(w, &original.paint);
    let depth = w.paint_depth.get();
    w.paints[depth].set((original, SaveDC(dc)));
    w.paint_depth.set(depth + 1);
    IntersectClipRect(dc, r.left, r.top, r.right, r.bottom);
    *paint = PaintStruct { hdc: dc, paint: r, ..original };
    dc
}

unsafe extern "system" fn EndPaint(h: Handle, paint: *const PaintStruct) -> i32 {
    let window = if paint.is_null() { None } else { owner((*paint).hdc) };
    let Some(w) = window.filter(|w| w.paint_depth.get() > 0) else { return real::EndPaint(h, paint) };
    let depth = w.paint_depth.get() - 1;
    w.paint_depth.set(depth);
    let (original, state) = w.paints[depth].get();
    RestoreDC((*paint).hdc, state);
    add_dirty(w, &(*paint).paint);
    release(w);
    real::EndPaint(w.h.get(), &raw const original);
    flush(w);
    1
}

unsafe extern "system" fn InvalidateRect(h: Handle, rect: *const Rect, erase: i32) -> i32 {
    let (Some(w), Some(r)) = (managed(h), rect.as_ref()) else { return real::InvalidateRect(h, rect, erase) };
    let r = rect_to_physical(w, r, 1);
    real::InvalidateRect(h, &raw const r, erase)
}

/// The rectangle around a region, or None if the region is empty.
fn region_box(region: Handle) -> Option<Rect> {
    let mut r = Rect::default();
    (GetRgnBox(region, &mut r) != NULLREGION).then_some(r)
}

unsafe extern "system" fn InvalidateRgn(h: Handle, region: Handle, erase: i32) -> i32 {
    let Some(w) = managed(h).filter(|_| region != 0) else { return real::InvalidateRgn(h, region, erase) };
    let Some(r) = region_box(region) else { return 1 };
    let r = rect_to_physical(w, &r, 1);
    real::InvalidateRect(h, &raw const r, erase)
}

unsafe extern "system" fn ValidateRect(h: Handle, rect: *const Rect) -> i32 {
    let (Some(w), Some(r)) = (managed(h), rect.as_ref()) else { return real::ValidateRect(h, rect) };
    let r = rect_to_physical(w, r, 0);
    real::ValidateRect(h, &raw const r)
}

unsafe extern "system" fn RedrawWindow(h: Handle, rect: *const Rect, region: Handle, flags: u32) -> i32 {
    let Some(w) = managed(h).filter(|_| !rect.is_null() || region != 0) else {
        return real::RedrawWindow(h, rect, region, flags);
    };
    let Some(r) = rect.as_ref().copied().or_else(|| region_box(region)) else { return 1 };
    let r = rect_to_physical(w, &r, 1);
    real::RedrawWindow(h, &raw const r, 0, flags)
}

unsafe extern "system" fn ScrollWindowEx(
    h: Handle,
    dx: i32,
    dy: i32,
    scroll: *const Rect,
    clip: *const Rect,
    region: Handle,
    update: *mut Rect,
    flags: u32,
) -> i32 {
    let Some((w, dc)) = drawn(h).and_then(|w| Some((w, acquire(w)?))) else {
        return real::ScrollWindowEx(h, dx, dy, scroll, clip, region, update, flags);
    };
    let exposed = CreateRectRgn(0, 0, 0, 0);
    let mut exposed_box = Rect::default();
    ScrollDC(dc, dx, dy, scroll, clip, exposed, &raw mut exposed_box);
    let place = w.place.get();
    let area = scroll.as_ref().copied().unwrap_or(Rect::new(0, 0, place.w, place.h));
    add_dirty(w, &clip.as_ref().map_or(area, |clip| area.intersection(clip)));
    if region != 0 {
        CombineRgn(region, exposed, 0, RGN_COPY);
    }
    if !update.is_null() {
        *update = exposed_box;
    }
    let kind = GetRgnBox(exposed, &mut exposed_box);
    DeleteObject(exposed);
    release(w);
    if flags & SW_INVALIDATE != 0 && !exposed_box.is_empty() {
        let r = rect_to_physical(w, &exposed_box, 1);
        real::InvalidateRect(h, &raw const r, i32::from(flags & SW_ERASE != 0));
    }
    if flags & SW_SCROLLCHILDREN != 0 {
        for child in window::all().filter(|c| c.parent.get() == h) {
            let p = child.place.get();
            let r = Rect::new(p.x, p.y, p.x + p.w, p.y + p.h);
            if scroll.as_ref().is_none_or(|scroll| !r.intersection(scroll).is_empty()) {
                let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
                win32::SetWindowPos(child.h.get(), 0, p.x + dx, p.y + dy, 0, 0, flags);
            }
        }
    }
    flush(w);
    kind
}

unsafe extern "system" fn ScrollWindow(
    h: Handle,
    dx: i32,
    dy: i32,
    scroll: *const Rect,
    clip: *const Rect,
) -> i32 {
    if drawn(h).is_none() {
        return real::ScrollWindow(h, dx, dy, scroll, clip);
    }
    let children = if scroll.is_null() { SW_SCROLLCHILDREN } else { 0 };
    let flags = SW_INVALIDATE | SW_ERASE | children;
    i32::from(ScrollWindowEx(h, dx, dy, scroll, clip, 0, core::ptr::null_mut(), flags) != REGION_ERROR)
}

unsafe extern "system" fn GetObjectType(object: Handle) -> u32 {
    // The game treats window and memory DCs differently; a back buffer stands in for a window.
    if owner(object).is_some() { OBJ_DC } else { real::GetObjectType(object) }
}

/* ------------------------------------- sizes and coordinates ------------------------------------- */

unsafe extern "system" fn GetClientRect(h: Handle, rect: *mut Rect) -> i32 {
    let Some(w) = managed(h).filter(|_| !rect.is_null()) else { return real::GetClientRect(h, rect) };
    let (cw, ch) = virtual_client(w);
    *rect = Rect::new(0, 0, cw, ch);
    1
}

unsafe extern "system" fn GetWindowRect(h: Handle, rect: *mut Rect) -> i32 {
    let Some(w) = managed(h).filter(|_| !rect.is_null()) else { return real::GetWindowRect(h, rect) };
    *rect = if w.is_frame() {
        let o = client_on_virtual_screen(h);
        let (window, client, corner) = (window_rect(h), client_rect(h), client_origin(h));
        Rect {
            left: o.x - (corner.x - window.left),
            top: o.y - (corner.y - window.top),
            right: o.x + view_w() + (window.right - (corner.x + client.right)),
            bottom: o.y + view_h() + (window.bottom - (corner.y + client.bottom)),
        }
    } else {
        let (o, p) = (client_on_virtual_screen(w.parent.get()), w.place.get());
        Rect::new(o.x + p.x, o.y + p.y, o.x + p.x + p.w, o.y + p.y + p.h)
    };
    1
}

unsafe extern "system" fn ClientToScreen(h: Handle, point: *mut Point) -> i32 {
    if point.is_null() || managed(h).is_none() {
        return real::ClientToScreen(h, point);
    }
    let o = client_on_virtual_screen(h);
    (*point).x += o.x;
    (*point).y += o.y;
    1
}

unsafe extern "system" fn ScreenToClient(h: Handle, point: *mut Point) -> i32 {
    if point.is_null() || managed(h).is_none() {
        return real::ScreenToClient(h, point);
    }
    let o = client_on_virtual_screen(h);
    (*point).x -= o.x;
    (*point).y -= o.y;
    1
}

unsafe extern "system" fn MapWindowPoints(from: Handle, to: Handle, points: *mut Point, count: u32) -> i32 {
    if managed(from).is_none() && managed(to).is_none() {
        return real::MapWindowPoints(from, to, points, count);
    }
    let (a, b) = (client_on_virtual_screen(from), client_on_virtual_screen(to));
    let (dx, dy) = (a.x - b.x, a.y - b.y);
    for i in 0..count as usize {
        (*points.add(i)).x += dx;
        (*points.add(i)).y += dy;
    }
    SetLastError(0);
    pack(dx, dy) as i32
}

unsafe extern "system" fn GetCursorPos(point: *mut Point) -> i32 {
    let result = real::GetCursorPos(point);
    if result != 0 && !point.is_null() && scaling() {
        *point = screen_to_virtual(*point);
    }
    result
}

unsafe extern "system" fn GetMessagePos() -> u32 {
    let position = real::GetMessagePos();
    if !scaling() {
        return position;
    }
    let p = screen_to_virtual(unpack(position as isize));
    pack(p.x, p.y) as u32
}

unsafe extern "system" fn WindowFromPoint(x: i32, y: i32) -> Handle {
    let p = Point { x, y };
    let p = if scaling() { screen_to_physical(p) } else { p };
    real::WindowFromPoint(p.x, p.y)
}

unsafe extern "system" fn TrackPopupMenu(
    menu: Handle,
    flags: u32,
    x: i32,
    y: i32,
    reserved: i32,
    h: Handle,
    rect: *const Rect,
) -> i32 {
    let p = Point { x, y };
    let p = if scaling() { screen_to_physical(p) } else { p };
    real::TrackPopupMenu(menu, flags, p.x, p.y, reserved, h, rect)
}

/* ------------------------------------------- messages ------------------------------------------- */

/// Mouse messages whose parameter holds client coordinates.
fn has_client_position(message: u32) -> bool {
    matches!(message, WM_MOUSEMOVE..=WM_MBUTTONDBLCLK | WM_XBUTTONDOWN..=WM_XBUTTONDBLCLK | WM_MOUSEHOVER)
}

/// Translates a message the game is about to get.
fn translate(msg: &mut Msg) {
    if !scaling() {
        return;
    }
    msg.pt = screen_to_virtual(msg.pt);
    let position = unpack(msg.lparam);
    let to_virtual_window = || find(msg.hwnd).filter(|w| w.virt.get());
    match msg.message {
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL if to_virtual_window().is_some() => {
            let p = screen_to_virtual(position);
            msg.lparam = pack(p.x, p.y);
        }
        message if has_client_position(message) => {
            if let Some(w) = to_virtual_window() {
                let p = client_to_virtual(w, position);
                msg.lparam = pack(p.x, p.y);
            }
        }
        _ => {}
    }
}

/// The game looks for input: a good moment to show what it has drawn.
fn before_input() {
    if on_main() {
        ensure_frame();
        flush_all();
    }
}

/// Shortest time between two updates of the screen while the game waits for time to pass, in
/// milliseconds. Its animations change at most every 16.
const ANIMATION_INTERVAL: u32 = 8;

static LAST_ANIMATION_UPDATE: Global<u32> = Global::new(0);

/// The game animates battles in loops that draw a step, then ask for the time until the next one is
/// due. They keep the same device context and never look for input, so this is the only sign that a
/// step is ready to be shown.
unsafe extern "system" fn timeGetTime() -> u32 {
    let now = real::timeGetTime();
    if on_main() && now.wrapping_sub(LAST_ANIMATION_UPDATE.get()) >= ANIMATION_INTERVAL {
        LAST_ANIMATION_UPDATE.set(now);
        flush_all();
    }
    now
}

unsafe extern "system" fn GetMessageA(msg: *mut Msg, h: Handle, first: u32, last: u32) -> i32 {
    before_input();
    let result = real::GetMessageA(msg, h, first, last);
    if result != 0
        && result != -1
        && let Some(msg) = msg.as_mut()
    {
        translate(msg);
    }
    result
}

unsafe extern "system" fn PeekMessageA(msg: *mut Msg, h: Handle, first: u32, last: u32, flags: u32) -> i32 {
    before_input();
    let result = real::PeekMessageA(msg, h, first, last, flags);
    if result != 0
        && let Some(msg) = msg.as_mut()
    {
        translate(msg);
    }
    result
}

unsafe extern "system" fn WaitMessage() -> i32 {
    if on_main() {
        flush_all();
    }
    real::WaitMessage()
}

unsafe extern "system" fn PostMessageA(h: Handle, message: u32, wparam: usize, lparam: isize) -> i32 {
    let window = if has_client_position(message) { managed(h).filter(|w| w.virt.get()) } else { None };
    let lparam = window.map_or(lparam, |w| {
        let p = client_to_physical(w, unpack(lparam));
        pack(p.x, p.y)
    });
    real::PostMessageA(h, message, wparam, lparam)
}

/* --------------------------- the frame, which always covers the monitor --------------------------- */

fn is_our_frame(h: Handle) -> bool {
    managed(h).is_some_and(window::Win::is_frame)
}

unsafe extern "system" fn MoveWindow(h: Handle, x: i32, y: i32, cx: i32, cy: i32, repaint: i32) -> i32 {
    if !is_our_frame(h) {
        return real::MoveWindow(h, x, y, cx, cy, repaint);
    }
    if repaint != 0 {
        win32::RedrawWindow(h, None, 0, RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN);
    }
    1
}

fn frame_flags(h: Handle, flags: u32) -> u32 {
    if is_our_frame(h) { flags | SWP_NOMOVE | SWP_NOSIZE } else { flags }
}

unsafe extern "system" fn SetWindowPos(
    h: Handle,
    after: Handle,
    x: i32,
    y: i32,
    cx: i32,
    cy: i32,
    flags: u32,
) -> i32 {
    real::SetWindowPos(h, after, x, y, cx, cy, frame_flags(h, flags))
}

unsafe extern "system" fn DeferWindowPos(
    d: Handle,
    h: Handle,
    after: Handle,
    x: i32,
    y: i32,
    cx: i32,
    cy: i32,
    flags: u32,
) -> Handle {
    real::DeferWindowPos(d, h, after, x, y, cx, cy, frame_flags(h, flags))
}

fn frame_command(command: i32) -> i32 {
    if command == SW_SHOWMAXIMIZED { SW_SHOWNORMAL } else { command }
}

unsafe extern "system" fn SetWindowPlacement(h: Handle, placement: *const WindowPlacement) -> i32 {
    match placement.as_ref().filter(|_| is_our_frame(h)) {
        Some(p) => {
            real::ShowWindow(h, frame_command(p.show));
            1
        }
        None => real::SetWindowPlacement(h, placement),
    }
}

/// The game opens its popups relative to where this says the main view is. On a wide or tall map they
/// move with the middle of the view.
unsafe extern "system" fn GetWindowPlacement(h: Handle, placement: *mut WindowPlacement) -> i32 {
    let result = real::GetWindowPlacement(h, placement);
    if let Some(w) = managed(h).filter(|w| result != 0 && !w.is_frame()) {
        let p = w.place.get();
        let (dx, dy) = if w.pin.get() { ((view_w() - VIEW_W) / 2, (view_h() - VIEW_H) / 2) } else { (0, 0) };
        let (x, y) = (p.x + dx, p.y + dy);
        (*placement).normal = Rect::new(x, y, x + p.w, y + p.h);
    }
    result
}

unsafe extern "system" fn ShowWindow(h: Handle, command: i32) -> i32 {
    ensure_frame();
    real::ShowWindow(h, if is_our_frame(h) { frame_command(command) } else { command })
}

unsafe extern "system" fn SetWindowLongA(h: Handle, index: i32, value: i32) -> i32 {
    let window = if on_main() { find(h) } else { None };
    match (window, index) {
        // The game replaces a window procedure: it goes behind this DLL's own.
        (Some(w), GWL_WNDPROC) => w.inner.replace(value),
        (Some(w), GWL_STYLE | GWL_EXSTYLE) if w.is_frame() => {
            let fix = if index == GWL_STYLE { fix_style } else { fix_ex_style };
            let old = real::SetWindowLongA(h, index, fix(value as u32) as i32);
            sync_frame();
            old
        }
        _ => real::SetWindowLongA(h, index, value),
    }
}

unsafe extern "system" fn GetWindowLongA(h: Handle, index: i32) -> i32 {
    let window = if index == GWL_WNDPROC && on_main() { find(h) } else { None };
    match window {
        Some(w) => w.inner.get(),
        None => real::GetWindowLongA(h, index),
    }
}

/* ------------------------------------------- for the log ------------------------------------------- */

unsafe extern "system" fn MessageBoxA(
    h: Handle,
    text: *const c_char,
    title: *const c_char,
    kind: u32,
) -> i32 {
    log!("message box: {} / {}", Text(title), Text(text));
    trace_game();
    real::MessageBoxA(h, text, title, kind)
}

/// The game plays its music as if from a CD. The DLL that plays the music files of the GOG release instead reports no
/// error if there are none, but it then says that the CD has only one track.
unsafe extern "system" fn mciSendCommandA(device: u32, command: u32, flags: u32, values: *mut u32) -> u32 {
    let result = real::mciSendCommandA(device, command, flags, values);
    if command == MCI_PLAY && flags == MCI_FROM && !values.is_null() {
        // The fields of this question: a window, the answer, what to ask for, and a track.
        let mut question = [0, 0, MCI_STATUS_NUMBER_OF_TRACKS, 0];
        real::mciSendCommandA(device, MCI_STATUS, MCI_STATUS_ITEM, question.as_mut_ptr());
        log!("music: track {} of {}, result {result}", *values.add(1) & 0xff, question[1]);
    }
    result
}
