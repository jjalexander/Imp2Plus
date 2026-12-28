//! The game's main window (the frame), which covers the whole monitor, and the window procedures that sit
//! in front of the game's own.

use crate::crash::watch_for_hangs;
use crate::log::{self, log};
use crate::scale::{acquire, add_dirty, check_back, flush, flush_all, release};
use crate::state::Global;
use crate::win32::*;
use crate::window::{
    self, ACTIVE, FRAME, LAYOUT, Layout, Place, VIEW, VIEW_H, VIEW_W, Win, find, floor, physical_rect, pin,
    position_to_virtual, rect_to_virtual, update_border, view_h, view_w, virtual_client,
};
use crate::{EXE, MAIN_THREAD, map, on_main};

/// Timer that shows drawing the game does outside its own paint and message handling.
const TIMER_ID: usize = 0x4932;
/// Class of the game's main view, a child of the frame.
const VIEW_CLASS: &core::ffi::CStr = c"AmbitGameWindow";

static HOOK: Global<Handle> = Global::new(0);
/// Whether the user works with the game now, and not with another program.
static IN_FRONT: Global<bool> = Global::new(true);

fn low_word(v: usize) -> i32 {
    i32::from(v as u16 as i16)
}

/// The two signed coordinates packed into a message parameter.
pub fn unpack(lparam: isize) -> Point {
    Point { x: low_word(lparam as usize), y: low_word(lparam as usize >> 16) }
}

pub fn pack(x: i32, y: i32) -> isize {
    ((x as u32 & 0xFFFF) | (y as u32) << 16) as isize
}

fn redraw_all(window: Handle) {
    RedrawWindow(window, None, 0, RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN);
}

/* ------------------------------------------- layout ------------------------------------------- */

/// The frame has no title bar and no borders.
pub fn fix_style(style: u32) -> u32 {
    const DECORATION: u32 = WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_THICKFRAME;
    style & !(DECORATION | WS_MAXIMIZE) | WS_POPUP
}

pub fn fix_ex_style(style: u32) -> u32 {
    style & !(WS_EX_CLIENTEDGE | WS_EX_STATICEDGE | WS_EX_DLGMODALFRAME | WS_EX_WINDOWEDGE)
}

/// Height for a width, and width for a height, in the picture's shape: 4:3, unless the map is wide or tall.
fn height_for(w: i32) -> i32 {
    (w * view_h() + view_w() / 2) / view_w()
}

fn width_for(h: i32) -> i32 {
    (h * view_w() + view_h() / 2) / view_h()
}

/// Fits the picture into the frame's client area.
fn update_layout() {
    let client = client_rect(FRAME.get());
    let (cw, ch) = (client.right, client.bottom);
    if cw <= 0 || ch <= 0 {
        return;
    }
    map::update(cw, ch);
    let (mut w, mut h) =
        if cw * view_h() > ch * view_w() { (width_for(ch), ch) } else { (cw, height_for(cw)) };
    if cw - w <= 1 && ch - h <= 1 {
        (w, h) = (cw, ch);
    }
    let (x, y) = ((cw - w) / 2, (ch - h) / 2);
    let (sx, sy) = (f64::from(w) / f64::from(view_w()), f64::from(h) / f64::from(view_h()));
    let old = LAYOUT.get();
    // On a 4:3 monitor, the picture covers all of it on every screen, and only the scale changes.
    if (x, y, w, h, sx, sy) == (old.x, old.y, old.w, old.h, old.sx, old.sy) {
        return;
    }
    LAYOUT.set(Layout { x, y, w, h, sx, sy, version: old.version + 1 });
}

/// Fits everything into the frame again after the game has changed to a screen that needs another size.
pub fn refresh_layout() {
    let (frame, old) = (FRAME.get(), VIEW.get());
    if frame == 0 {
        return;
    }
    update_layout();
    if VIEW.get() != old {
        relayout_children(frame);
        redraw_all(frame);
    }
}

/// Standard controls, such as the country name box, draw their own text. This gives them the game's
/// font scaled like the picture.
fn apply_font(w: &Win, redraw: bool) {
    let Some(mut font) = font_description(w.game_font.get()) else { return };
    let l = LAYOUT.get();
    let height = f64::from(font.height) * l.sy;
    font.height = floor(height + if font.height < 0 { -0.5 } else { 0.5 });
    font.width = floor(f64::from(font.width) * l.sx + 0.5);
    let scaled = CreateFontIndirectA(&font);
    if scaled == 0 {
        return;
    }
    call_inner(w, WM_SETFONT, scaled as usize, isize::from(redraw));
    let old = w.scaled_font.replace(scaled);
    w.font_version.set(l.version);
    if old != 0 {
        DeleteObject(old);
    }
}

/// Moves a child window to where the current layout puts it.
fn apply_place(w: &Win) {
    let h = w.h.get();
    update_border(w);
    // A new size can change the borders, which moves the pinned view, so this can take a few rounds.
    for _ in 0..3 {
        let wanted = physical_rect(w);
        let mut current = window_rect(h);
        map_rect(0, w.parent.get(), &mut current);
        if current == wanted {
            break;
        }
        move_ourselves(w, wanted.left, wanted.top, wanted.width(), wanted.height(), 0);
        update_border(w);
    }
    check_back(w);
    if w.game_font.get() != 0 && w.font_version.get() != LAYOUT.get().version {
        apply_font(w, true);
    }
}

/// Moves a window without the coordinates being taken for the game's.
fn move_ourselves(w: &Win, x: i32, y: i32, cx: i32, cy: i32, flags: u32) {
    w.moving.set(w.moving.get() + 1);
    SetWindowPos(w.h.get(), 0, x, y, cx, cy, flags | SWP_NOZORDER | SWP_NOACTIVATE);
    w.moving.set(w.moving.get().saturating_sub(1));
}

fn relayout_children(parent: Handle) {
    for w in window::all().filter(|w| w.parent.get() == parent) {
        apply_place(w);
        relayout_children(w.h.get());
    }
}

/// Fills the part of the frame around the picture.
fn paint_bars(dc: Handle) {
    let (client, l) = (client_rect(FRAME.get()), LAYOUT.get());
    let (right, bottom) = (l.x + l.w, l.y + l.h);
    for bar in [
        Rect::new(0, 0, client.right, l.y),
        Rect::new(0, bottom, client.right, client.bottom),
        Rect::new(0, l.y, l.x, bottom),
        Rect::new(right, l.y, client.right, bottom),
    ] {
        if !bar.is_empty() {
            FillRect(dc, &bar, GetStockObject(BLACK_BRUSH));
        }
    }
}

/// The whole monitor that the frame is on.
fn monitor_rect() -> Rect {
    monitor_info(MonitorFromWindow(FRAME.get(), MONITOR_DEFAULTTONEAREST)).monitor
}

/// Makes the frame cover the monitor, without a title bar or borders.
pub fn sync_frame() {
    let frame = FRAME.get();
    let (style, ex_style) = (GetWindowLongA(frame, GWL_STYLE), GetWindowLongA(frame, GWL_EXSTYLE));
    let (new_style, new_ex_style) = (fix_style(style as u32), fix_ex_style(ex_style as u32));
    // SAFETY: styles are plain flags.
    unsafe {
        if new_style != style as u32 {
            SetWindowLongA(frame, GWL_STYLE, new_style as i32);
        }
        if new_ex_style != ex_style as u32 {
            SetWindowLongA(frame, GWL_EXSTYLE, new_ex_style as i32);
        }
    }
    let r = monitor_rect();
    let flags = SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED;
    SetWindowPos(frame, 0, r.left, r.top, r.width(), r.height(), flags);
    update_layout();
    relayout_children(frame);
    redraw_all(frame);
    log_place(&window_rect(frame), &r);
}

/// Writes where the frame is, if that is not what was written last.
fn log_place(frame: &Rect, monitor: &Rect) {
    static LAST: Global<[Rect; 2]> = Global::new([Rect::new(0, 0, 0, 0); 2]);
    if LAST.get() != [*frame, *monitor] {
        LAST.set([*frame, *monitor]);
        let [(w, h, x, y), (mw, mh, mx, my)] =
            [frame, monitor].map(|r| (r.width(), r.height(), r.left, r.top));
        log!("main window {w}x{h} at {x},{y} on a monitor of {mw}x{mh} at {mx},{my}");
    }
}

/* -------------------------------------- window procedures -------------------------------------- */

/// Passes a message on to the window procedure that was there before this DLL's.
fn call_inner(w: &Win, message: u32, wparam: usize, lparam: isize) -> isize {
    call(w.inner.get(), w.h.get(), message, wparam, lparam)
}

fn call(inner: WndProc, h: Handle, message: u32, wparam: usize, lparam: isize) -> isize {
    // SAFETY: `inner` came from Windows or from the game, and the parameters belong to the message.
    unsafe { CallWindowProcA(inner, h, message, wparam, lparam) }
}

/// # Safety
/// `lparam` must be what Windows sends with the message.
unsafe fn frame_proc(w: &'static Win, message: u32, wparam: usize, lparam: isize) -> isize {
    let h = w.h.get();
    match message {
        WM_GETMINMAXINFO => {
            call_inner(w, message, wparam, lparam);
            // SAFETY: WM_GETMINMAXINFO passes a MINMAXINFO to change.
            let limits = unsafe { &mut *(lparam as *mut MinMaxInfo) };
            limits.max_track =
                Point { x: GetSystemMetrics(SM_CXMAXTRACK), y: GetSystemMetrics(SM_CYMAXTRACK) };
            return 0;
        }
        WM_SIZE if wparam != SIZE_MINIMIZED => {
            if window_rect(h) == monitor_rect() {
                update_layout();
                relayout_children(h);
                redraw_all(h);
            } else {
                // The display's resolution changed while the frame was minimised.
                sync_frame();
            }
            return call_inner(w, message, wparam, pack(view_w(), view_h()));
        }
        // The original minimises itself when another program takes over, even for a moment. This one stays.
        WM_ACTIVATEAPP => {
            IN_FRONT.set(wparam != 0);
            log!("in front: {}", wparam != 0);
        }
        WM_ERASEBKGND => {
            paint_bars(wparam as Handle);
            return 1;
        }
        WM_PAINT => {
            let result = call_inner(w, message, wparam, lparam);
            let dc = GetDC(h);
            if dc != 0 {
                paint_bars(dc);
                ReleaseDC(h, dc);
            }
            return result;
        }
        WM_TIMER if wparam == TIMER_ID => {
            flush_all();
            return 0;
        }
        WM_DISPLAYCHANGE if IsIconic(h) == 0 => sync_frame(),
        WM_DESTROY => {
            KillTimer(h, TIMER_ID);
        }
        WM_NCDESTROY => {
            let result = call_inner(w, message, wparam, lparam);
            ACTIVE.set(false);
            FRAME.set(0);
            window::remove(w);
            return result;
        }
        _ => {}
    }
    call_inner(w, message, wparam, lparam)
}

extern "system" fn window_proc(h: Handle, message: u32, wparam: usize, lparam: isize) -> isize {
    let Some(w) = find(h) else {
        // SAFETY: Windows passes parameters that belong to the message.
        return unsafe { DefWindowProcA(h, message, wparam, lparam) };
    };
    // SAFETY: Windows calls this with parameters that belong to the message.
    unsafe {
        if w.is_frame() {
            frame_proc(w, message, wparam, lparam)
        } else {
            child_proc(w, message, wparam, lparam)
        }
    }
}

/// # Safety
/// `lparam` must be what Windows sends with the message.
unsafe fn child_proc(w: &'static Win, message: u32, wparam: usize, lparam: isize) -> isize {
    let h = w.h.get();
    match message {
        WM_NCCREATE | WM_CREATE => {
            // SAFETY: both messages pass a CREATESTRUCT.
            let result = unsafe { create_message(w, message, wparam, lparam) };
            if message == WM_CREATE {
                apply_place(w);
            }
            return result;
        }
        // Otherwise the map scrolls when the mouse crosses the edge of the screen on its way to another one.
        WM_MOUSEMOVE if !IN_FRONT.get() => return 0,
        WM_ENTERSIZEMOVE | WM_EXITSIZEMOVE => w.dragged.set(message == WM_ENTERSIZEMOVE),
        WM_WINDOWPOSCHANGING => {
            // SAFETY: the message passes a WINDOWPOS to change.
            take_new_place(w, unsafe { &mut *(lparam as *mut WindowPos) });
        }
        WM_WINDOWPOSCHANGED => {
            let result = call_inner(w, message, wparam, lparam);
            update_border(w);
            check_back(w);
            if w.moving.get() == 0 {
                relayout_children(h);
            }
            return result;
        }
        WM_STYLECHANGED if w.pin.get() => {
            // The game drops the view's sunken border at startup; apply it now so the picture fits.
            let result = call_inner(w, message, wparam, lparam);
            move_ourselves(w, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE);
            apply_place(w);
            relayout_children(h);
            return result;
        }
        WM_SIZE if w.virt.get() && wparam != SIZE_MINIMIZED => {
            update_border(w);
            let (cw, ch) = virtual_client(w);
            return call_inner(w, message, wparam, pack(cw, ch));
        }
        WM_MOVE if w.virt.get() => {
            let (place, border) = (w.place.get(), w.border.get());
            return call_inner(w, message, wparam, pack(place.x + border.left, place.y + border.top));
        }
        WM_ERASEBKGND if w.draw.get() => {
            let mut clip = Rect::default();
            if GetClipBox(wparam as Handle, &mut clip) == REGION_ERROR {
                clip = client_rect(h);
            }
            let r = rect_to_virtual(w, &clip);
            if let Some(dc) = acquire(w) {
                let state = SaveDC(dc);
                IntersectClipRect(dc, r.left, r.top, r.right, r.bottom);
                let result = call_inner(w, message, dc as usize, lparam);
                RestoreDC(dc, state);
                release(w);
                return result;
            }
        }
        WM_PAINT if w.draw.get() => {
            let mut update = Rect::default();
            let has_update = GetUpdateRect(h, &mut update, 0) != 0;
            let result = call_inner(w, message, wparam, lparam);
            if has_update {
                add_dirty(w, &rect_to_virtual(w, &update));
            }
            flush(w);
            return result;
        }
        WM_SETFONT if !w.virt.get() && wparam != 0 => {
            w.game_font.set(wparam as Handle);
            apply_font(w, lparam & 0xFFFF != 0);
            return 0;
        }
        WM_GETFONT if !w.virt.get() && w.game_font.get() != 0 => return w.game_font.get(),
        WM_NCDESTROY => {
            let result = call_inner(w, message, wparam, lparam);
            window::remove(w);
            return result;
        }
        _ => {}
    }
    call_inner(w, message, wparam, lparam)
}

/// Passes on a creation message with the coordinates the game asked for.
///
/// # Safety
/// `lparam` must point to a `CREATESTRUCT`.
unsafe fn create_message(w: &Win, message: u32, wparam: usize, lparam: isize) -> isize {
    if !w.virt.get() {
        return call_inner(w, message, wparam, lparam);
    }
    let create = lparam as *mut CreateStruct;
    let place = w.place.get();
    // SAFETY: as the caller guarantees. The game gets the struct in between, so no reference is kept.
    unsafe {
        let real = ((*create).x, (*create).y, (*create).cx, (*create).cy);
        ((*create).x, (*create).y, (*create).cx, (*create).cy) = (place.x, place.y, place.w, place.h);
        let result = call_inner(w, message, wparam, lparam);
        ((*create).x, (*create).y, (*create).cx, (*create).cy) = real;
        result
    }
}

/// The game moves or resizes a window, or the user drags it: note where it has to be, and put it where
/// that is on the screen.
fn take_new_place(w: &Win, p: &mut WindowPos) {
    if w.moving.get() != 0 || p.flags & (SWP_NOMOVE | SWP_NOSIZE) == SWP_NOMOVE | SWP_NOSIZE {
        return;
    }
    let mut place = w.place.get();
    if p.flags & SWP_NOMOVE == 0 {
        let to = Point { x: p.x, y: p.y };
        let to = if w.dragged.get() { position_to_virtual(w, to) } else { to };
        (place.x, place.y) = (to.x, to.y);
    }
    if p.flags & SWP_NOSIZE == 0 && !w.dragged.get() {
        (place.w, place.h) = (p.cx, p.cy);
    }
    w.place.set(place);
    pin(w);
    let r = physical_rect(w);
    (p.x, p.y, p.cx, p.cy) = (r.left, r.top, r.width(), r.height());
    p.flags &= !(SWP_NOMOVE | SWP_NOSIZE);
}

/* ------------------------------------- finding the windows ------------------------------------- */

/// Puts this DLL's window procedure in front of a window's own.
fn subclass(w: &Win) {
    let ours: WndProcFn = window_proc;
    // SAFETY: `window_proc` is a window procedure and stays loaded as long as the game runs.
    w.inner.set(unsafe { SetWindowLongA(w.h.get(), GWL_WNDPROC, ours as usize as i32) });
}

/// Works out what kind of window it is: the game's own, or a standard control.
fn classify(w: &Win) {
    let h = w.h.get();
    let games_own = GetClassLongA(h, GCL_HMODULE) as usize == EXE.get();
    w.virt.set(games_own);
    w.draw.set(games_own);
    w.pin.set(w.parent.get() == FRAME.get() && has_class(h, VIEW_CLASS));
}

/// Takes over a window that already existed when the frame was found. Its rectangle is unscaled.
fn adopt(h: Handle, skip: Handle) {
    if h == skip || find(h).is_some() || GetWindowLongA(h, GWL_STYLE) as u32 & WS_CHILD == 0 {
        return;
    }
    let parent = GetParent(h);
    if parent != 0 && find(parent).is_none() {
        adopt(parent, skip);
    }
    if find(parent).is_none() {
        return;
    }
    let Some(w) = window::add(h, parent) else { return };
    classify(w);
    let mut r = window_rect(h);
    map_rect(0, parent, &mut r);
    w.place.set(Place { x: r.left, y: r.top, w: r.width(), h: r.height() });
    update_border(w);
    subclass(w);
}

extern "system" fn adopt_child(h: Handle, skip: isize) -> i32 {
    adopt(h, skip);
    1
}

/// Takes over the frame and turns scaling on. `skip` is a child window that is being created just now.
fn init_frame(frame: Handle, skip: Handle) {
    if frame == 0 || FRAME.get() != 0 {
        return;
    }
    let Some(w) = window::add(frame, 0) else { return };
    FRAME.set(frame);
    w.virt.set(true);
    w.place.set(Place { x: 0, y: 0, w: VIEW_W, h: VIEW_H });
    subclass(w);
    ACTIVE.set(true);
    EnumChildWindows(frame, adopt_child, skip);
    sync_frame();
    SetTimer(frame, TIMER_ID, 30, 0);
    log::describe_displays();
    watch_for_hangs();
}

extern "system" fn init_if_frame(h: Handle, _: isize) -> i32 {
    if has_child_of_class(h, VIEW_CLASS) {
        init_frame(h, 0);
        return 0;
    }
    1
}

/// Looks once for a frame that was created before this DLL started watching.
pub fn ensure_frame() {
    static SEARCHED: Global<bool> = Global::new(false);
    if on_main() && FRAME.get() == 0 && !SEARCHED.get() {
        SEARCHED.set(true);
        EnumThreadWindows(MAIN_THREAD.get(), init_if_frame, 0);
    }
}

/// A window is being created: scale it if it belongs to the frame.
fn on_create(h: Handle, create: &mut CreateStruct) {
    if create.style & WS_CHILD == 0 || create.parent == 0 {
        return;
    }
    if FRAME.get() == 0 {
        if !has_class(h, VIEW_CLASS) {
            return;
        }
        init_frame(GetAncestor(create.parent, GA_ROOT), h);
    }
    if find(create.parent).is_none() || find(h).is_some() {
        return;
    }
    let Some(w) = window::add(h, create.parent) else { return };
    classify(w);
    let given = |v: i32| if v == CW_USEDEFAULT { 0 } else { v };
    w.place.set(Place { x: given(create.x), y: given(create.y), w: given(create.cx), h: given(create.cy) });
    let r = physical_rect(w);
    (create.x, create.y, create.cx, create.cy) = (r.left, r.top, r.width(), r.height());
    subclass(w);
}

extern "system" fn cbt_proc(code: i32, wparam: usize, lparam: isize) -> isize {
    if code == HCBT_CREATEWND && on_main() {
        // SAFETY: for this code, `lparam` points to a CBT_CREATEWND.
        on_create(wparam as Handle, unsafe { &mut *(*(lparam as *const CbtCreateWnd)).create });
    }
    // SAFETY: passes on what this hook received.
    unsafe { CallNextHookEx(HOOK.get(), code, wparam, lparam) }
}

/// Makes Windows report every window the game's thread creates. Returns whether it does.
pub fn watch_for_windows() -> bool {
    HOOK.set(SetWindowsHookExA(WH_CBT, cbt_proc, 0, MAIN_THREAD.get()));
    HOOK.get() != 0
}
