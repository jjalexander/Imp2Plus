//! The parts of the Windows API this DLL uses.
//!
//! `raw-dylib` lets the compiler create the imports itself, so building needs no Windows SDK.
//! Functions are declared `safe` when no argument can break memory safety: handles are plain
//! numbers that Windows checks, and references are always valid.

#![allow(non_snake_case)]

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;
use core::ffi::{CStr, c_char, c_void};
use core::ptr::null_mut;

/// Any Windows handle: window, device context, bitmap, font, module and so on.
pub type Handle = isize;
/// A window procedure as Windows stores it; it can be a special handle instead of an address.
pub type WndProc = i32;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub const fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self { left, top, right, bottom }
    }

    pub const fn width(&self) -> i32 {
        self.right - self.left
    }

    pub const fn height(&self) -> i32 {
        self.bottom - self.top
    }

    pub const fn is_empty(&self) -> bool {
        self.left >= self.right || self.top >= self.bottom
    }

    /// The smallest rectangle around two rectangles that are not empty.
    pub fn union(&self, other: &Self) -> Self {
        Self {
            left: self.left.min(other.left),
            top: self.top.min(other.top),
            right: self.right.max(other.right),
            bottom: self.bottom.max(other.bottom),
        }
    }

    /// The common part, or an all-zero rectangle when there is none.
    pub fn intersection(&self, other: &Self) -> Self {
        let r = Self {
            left: self.left.max(other.left),
            top: self.top.max(other.top),
            right: self.right.min(other.right),
            bottom: self.bottom.min(other.bottom),
        };
        if r.is_empty() { Self::default() } else { r }
    }
}

#[derive(Clone, Copy)]
#[repr(C)]
pub struct PaintStruct {
    pub hdc: Handle,
    pub erase: i32,
    pub paint: Rect,
    pub reserved: [u8; 40],
}

impl PaintStruct {
    pub const EMPTY: Self = Self { hdc: 0, erase: 0, paint: Rect::new(0, 0, 0, 0), reserved: [0; 40] };
}

#[repr(C)]
pub struct Msg {
    pub hwnd: Handle,
    pub message: u32,
    pub wparam: usize,
    pub lparam: isize,
    pub time: u32,
    pub pt: Point,
}

#[repr(C)]
pub struct WindowPos {
    pub hwnd: Handle,
    pub after: Handle,
    pub x: i32,
    pub y: i32,
    pub cx: i32,
    pub cy: i32,
    pub flags: u32,
}

#[repr(C)]
pub struct CreateStruct {
    pub params: *const c_void,
    pub instance: Handle,
    pub menu: Handle,
    pub parent: Handle,
    pub cy: i32,
    pub cx: i32,
    pub y: i32,
    pub x: i32,
    pub style: u32,
    pub name: *const c_char,
    pub class: *const c_char,
    pub ex_style: u32,
}

#[repr(C)]
pub struct CbtCreateWnd {
    pub create: *mut CreateStruct,
    pub after: Handle,
}

#[repr(C)]
pub struct MinMaxInfo {
    pub reserved: Point,
    pub max_size: Point,
    pub max_position: Point,
    pub min_track: Point,
    pub max_track: Point,
}

#[repr(C)]
pub struct MonitorInfo {
    pub size: u32,
    pub monitor: Rect,
    pub work: Rect,
    pub flags: u32,
}

#[repr(C)]
pub struct WindowPlacement {
    pub length: u32,
    pub flags: u32,
    pub show: i32,
    pub min_position: Point,
    pub max_position: Point,
    pub normal: Rect,
}

#[repr(C)]
pub struct BitmapInfo {
    pub size: u32,
    pub width: i32,
    pub height: i32,
    pub planes: u16,
    pub bit_count: u16,
    pub compression: u32,
    pub size_image: u32,
    pub x_per_metre: i32,
    pub y_per_metre: i32,
    pub colours_used: u32,
    pub colours_important: u32,
    pub colours: [u32; 1],
}

impl BitmapInfo {
    /// A 32-bit picture whose first row is the top one.
    pub const fn top_down_32bit(width: i32, height: i32) -> Self {
        Self {
            size: 40,
            width,
            height: -height,
            planes: 1,
            bit_count: 32,
            compression: 0,
            size_image: 0,
            x_per_metre: 0,
            y_per_metre: 0,
            colours_used: 0,
            colours_important: 0,
            colours: [0],
        }
    }
}

#[derive(Default)]
#[repr(C)]
pub struct LogFont {
    pub height: i32,
    pub width: i32,
    pub escapement: i32,
    pub orientation: i32,
    pub weight: i32,
    pub styles: [u8; 8],
    pub face: [u8; 32],
}

/// The first of a chain of network addresses, as text.
#[repr(C)]
pub struct Addresses {
    next: *const Self,
    text: [c_char; 16],
    mask: [c_char; 16],
    context: u32,
}

impl Addresses {
    /// The addresses in the chain. Windows writes 0.0.0.0 where there is none.
    pub fn texts(&self) -> impl Iterator<Item = &CStr> {
        // SAFETY: Windows ends the chain with a null pointer and each text with a nul.
        core::iter::successors(Some(self), |address| unsafe { address.next.as_ref() })
            .map(|address| unsafe { CStr::from_ptr(address.text.as_ptr()) })
            .filter(|text| !matches!(text.to_bytes(), b"" | b"0.0.0.0"))
    }
}

/// A network adapter, in a chain of all adapters. The fields after the gateways are left out.
#[repr(C)]
pub struct Adapter {
    next: *const Self,
    combo_index: u32,
    name: [u8; 260],
    pub description: [u8; 132],
    hardware_address_length: u32,
    hardware_address: [u8; 8],
    pub index: u32,
    kind: u32,
    dhcp: u32,
    current: *const Addresses,
    pub addresses: Addresses,
    pub gateways: Addresses,
}

impl Adapter {
    pub fn next(&self) -> Option<&Self> {
        // SAFETY: Windows ends the chain with a null pointer.
        unsafe { self.next.as_ref() }
    }

    /// The id that Windows gives to the card, such as `{01234567-89AB-CDEF-0123-456789ABCDEF}`.
    pub fn id(&self) -> &str {
        CStr::from_bytes_until_nul(&self.name).ok().and_then(|id| id.to_str().ok()).unwrap_or_default()
    }
}

/// What Windows knows about a server on the internet.
#[repr(C)]
struct Host {
    name: *const c_char,
    aliases: *const *const c_char,
    family: i16,
    length: i16,
    addresses: *const *const [u8; 4],
}

/// An address and a port, both with the highest byte first.
#[repr(C)]
struct SocketAddress {
    family: u16,
    port: [u8; 2],
    address: [u8; 4],
    zero: [u8; 8],
}

/// What Windows says about an exception.
#[repr(C)]
pub struct Exception {
    pub record: *const ExceptionRecord,
    pub registers: *const Registers,
}

#[repr(C)]
pub struct ExceptionRecord {
    pub code: u32,
    flags: u32,
    next: *const Self,
    pub address: usize,
    count: u32,
    pub details: [usize; 15],
}

/// A thread's registers, `CONTEXT`.
#[repr(C)]
pub struct Registers {
    pub flags: u32,
    debug: [u32; 6],
    float: [u32; 28],
    segments: [u32; 4],
    pub edi: u32,
    pub esi: u32,
    pub ebx: u32,
    pub edx: u32,
    pub ecx: u32,
    pub eax: u32,
    pub ebp: u32,
    pub eip: usize,
    cs: u32,
    eflags: u32,
    pub esp: usize,
    ss: u32,
    extended: [u32; 128],
}

/// A block of memory, `MEMORY_BASIC_INFORMATION`.
#[derive(Default)]
#[repr(C)]
pub struct MemoryInfo {
    pub base: usize,
    pub allocation: usize,
    allocation_protect: u32,
    pub size: usize,
    pub state: u32,
    pub protect: u32,
    pub kind: u32,
}

/// A monitor and the graphics card that it is connected to.
#[repr(C)]
pub struct DisplayDevice {
    pub size: u32,
    pub name: [c_char; 32],
    pub card: [u8; 128],
    pub flags: u32,
    id: [u8; 128],
    key: [u8; 128],
}

/// A display mode, `DEVMODEA`.
#[repr(C)]
pub struct DisplayMode {
    name: [u8; 36],
    pub size: u16,
    extra: u16,
    fields: u32,
    pub x: i32,
    pub y: i32,
    other: [u32; 13],
    pub bits_per_pixel: u32,
    pub width: u32,
    pub height: u32,
    flags: u32,
    pub frequency: u32,
    rest: [u32; 8],
}

/// The memory with Windows' list of network adapters.
pub struct Adapters(Vec<u32>);

impl Adapters {
    pub fn first(&self) -> Option<&Adapter> {
        // SAFETY: the memory is empty, or Windows has written at least one adapter to it.
        (!self.0.is_empty()).then(|| unsafe { &*self.0.as_ptr().cast() })
    }
}

const _: () = {
    assert!(size_of::<PaintStruct>() == 64);
    assert!(size_of::<Msg>() == 28);
    assert!(size_of::<WindowPos>() == 28);
    assert!(size_of::<CreateStruct>() == 48);
    assert!(size_of::<MinMaxInfo>() == 40);
    assert!(size_of::<MonitorInfo>() == 40);
    assert!(size_of::<WindowPlacement>() == 44);
    assert!(size_of::<BitmapInfo>() == 44);
    assert!(size_of::<LogFont>() == 60);
    assert!(core::mem::offset_of!(Adapter, description) == 268);
    assert!(core::mem::offset_of!(Adapter, gateways) == 468);
    assert!(core::mem::offset_of!(ExceptionRecord, details) == 0x14);
    assert!(core::mem::offset_of!(Registers, edi) == 0x9c);
    assert!(core::mem::offset_of!(Registers, esp) == 0xc4);
    assert!(size_of::<Registers>() == 716);
    assert!(size_of::<MemoryInfo>() == 28);
    assert!(size_of::<DisplayDevice>() == 424);
    assert!(core::mem::offset_of!(DisplayMode, x) == 44);
    assert!(core::mem::offset_of!(DisplayMode, bits_per_pixel) == 104);
    assert!(size_of::<DisplayMode>() == 156);
};

pub type WndProcFn = extern "system" fn(Handle, u32, usize, isize) -> isize;
pub type EnumProcFn = extern "system" fn(Handle, isize) -> i32;
pub type HookProcFn = extern "system" fn(i32, usize, isize) -> isize;
pub type ThreadFn = extern "system" fn(*mut c_void) -> u32;
pub type ExceptionFn = unsafe extern "system" fn(*const Exception) -> i32;

#[link(name = "ntdll", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "system" {
    pub safe fn RtlGetNtVersionNumbers(major: &mut u32, minor: &mut u32, build: &mut u32);
}

#[link(name = "kernel32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "system" {
    pub safe fn GetCurrentThreadId() -> u32;
    pub safe fn GetCurrentProcessId() -> u32;
    pub safe fn GetTickCount() -> u32;
    pub safe fn GetLocalTime(time: &mut [u16; 8]);
    pub safe fn Sleep(milliseconds: u32);
    pub safe fn GetLastError() -> u32;
    pub safe fn SetLastError(code: u32);
    pub safe fn DisableThreadLibraryCalls(module: Handle) -> i32;
    pub fn GetModuleHandleA(name: *const c_char) -> Handle;
    pub fn GetProcAddress(module: Handle, name: *const c_char) -> usize;
    pub fn LoadLibraryA(name: *const c_char) -> Handle;
    pub fn VirtualProtect(at: usize, size: usize, protect: u32, old: *mut u32) -> i32;
    pub safe fn GetCurrentProcess() -> Handle;
    safe fn FlushInstructionCache(process: Handle, at: usize, size: usize) -> i32;
    pub safe fn GetProcessHeap() -> Handle;
    pub safe fn HeapAlloc(heap: Handle, flags: u32, size: usize) -> *mut u8;
    pub fn HeapReAlloc(heap: Handle, flags: u32, block: *mut u8, size: usize) -> *mut u8;
    pub fn HeapFree(heap: Handle, flags: u32, block: *mut u8) -> i32;
    fn CreateThread(
        security: usize,
        stack: usize,
        function: ThreadFn,
        value: *mut c_void,
        flags: u32,
        id: *mut u32,
    ) -> Handle;
    pub safe fn WaitForSingleObject(object: Handle, patience: u32) -> u32;
    pub safe fn GetExitCodeThread(thread: Handle, code: &mut u32) -> i32;
    pub safe fn CloseHandle(object: Handle) -> i32;
    pub fn GetModuleFileNameW(module: Handle, path: *mut u16, size: u32) -> u32;
    fn QueryFullProcessImageNameW(process: Handle, flags: u32, path: *mut u16, length: &mut u32) -> i32;
    pub fn GetEnvironmentVariableA(name: *const c_char, value: *mut u8, size: u32) -> u32;
    pub fn GetEnvironmentVariableW(name: *const u16, value: *mut u16, size: u32) -> u32;
    pub fn CreateDirectoryW(path: *const u16, security: usize) -> i32;
    pub fn CreateFileW(
        path: *const u16,
        access: u32,
        share: u32,
        security: usize,
        how: u32,
        flags: u32,
        template: Handle,
    ) -> Handle;
    pub fn GetFinalPathNameByHandleW(file: Handle, path: *mut u16, size: u32, flags: u32) -> u32;
    pub fn SetFilePointer(file: Handle, distance: i32, high: *mut i32, from: u32) -> u32;
    pub safe fn SetEndOfFile(file: Handle) -> i32;
    pub fn ReadFile(file: Handle, data: *mut u8, size: u32, done: &mut u32, overlapped: usize) -> i32;
    pub fn WriteFile(file: Handle, data: *const u8, size: u32, done: &mut u32, overlapped: usize) -> i32;
    pub fn GetProcessDEPPolicy(process: Handle, flags: &mut u32, permanent: &mut i32) -> i32;
    pub safe fn GetExitCodeProcess(process: Handle, code: &mut u32) -> i32;
    pub safe fn AddVectoredExceptionHandler(first: u32, handler: ExceptionFn) -> usize;
    pub safe fn SetUnhandledExceptionFilter(handler: ExceptionFn) -> Option<ExceptionFn>;
    pub safe fn SetThreadStackGuarantee(size: &mut u32) -> i32;
    pub safe fn VirtualQuery(at: usize, info: &mut MemoryInfo, size: usize) -> usize;
    pub fn K32GetMappedFileNameW(process: Handle, at: usize, path: *mut u16, size: u32) -> u32;
    pub safe fn OpenThread(access: u32, inherit: i32, id: u32) -> Handle;
    pub safe fn SuspendThread(thread: Handle) -> u32;
    pub safe fn ResumeThread(thread: Handle) -> u32;
    pub safe fn GetThreadContext(thread: Handle, registers: &mut Registers) -> i32;
    safe fn GlobalMemoryStatus(status: &mut [u32; 8]);
}

#[link(name = "user32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "system" {
    pub safe fn GetWindowRect(window: Handle, rect: &mut Rect) -> i32;
    pub safe fn GetClientRect(window: Handle, rect: &mut Rect) -> i32;
    pub safe fn GetUpdateRect(window: Handle, rect: &mut Rect, erase: i32) -> i32;
    pub safe fn ClientToScreen(window: Handle, point: &mut Point) -> i32;
    fn MapWindowPoints(from: Handle, to: Handle, points: *mut Point, count: u32) -> i32;
    pub safe fn SetWindowPos(
        window: Handle,
        after: Handle,
        x: i32,
        y: i32,
        cx: i32,
        cy: i32,
        flags: u32,
    ) -> i32;
    pub safe fn IsWindowVisible(window: Handle) -> i32;
    pub safe fn IsIconic(window: Handle) -> i32;
    pub safe fn GetDC(window: Handle) -> Handle;
    pub safe fn ReleaseDC(window: Handle, dc: Handle) -> i32;
    pub fn CallWindowProcA(
        proc: WndProc,
        window: Handle,
        message: u32,
        wparam: usize,
        lparam: isize,
    ) -> isize;
    pub fn DefWindowProcA(window: Handle, message: u32, wparam: usize, lparam: isize) -> isize;
    pub safe fn GetWindowLongA(window: Handle, index: i32) -> i32;
    pub fn SetWindowLongA(window: Handle, index: i32, value: i32) -> i32;
    pub safe fn GetClassLongA(window: Handle, index: i32) -> u32;
    fn GetClassNameA(window: Handle, buffer: *mut u8, size: i32) -> i32;
    pub safe fn GetParent(window: Handle) -> Handle;
    pub safe fn GetAncestor(window: Handle, flags: u32) -> Handle;
    pub safe fn EnumChildWindows(parent: Handle, callback: EnumProcFn, param: isize) -> i32;
    pub safe fn EnumThreadWindows(thread: u32, callback: EnumProcFn, param: isize) -> i32;
    fn FindWindowExA(parent: Handle, after: Handle, class: *const c_char, title: *const c_char) -> Handle;
    pub safe fn SetTimer(window: Handle, id: usize, milliseconds: u32, callback: usize) -> usize;
    pub safe fn KillTimer(window: Handle, id: usize) -> i32;
    pub safe fn MonitorFromWindow(window: Handle, flags: u32) -> Handle;
    fn GetMonitorInfoA(monitor: Handle, info: *mut MonitorInfo) -> i32;
    pub fn EnumDisplayDevicesA(
        device: *const c_char,
        number: u32,
        display: &mut DisplayDevice,
        flags: u32,
    ) -> i32;
    pub fn EnumDisplaySettingsA(device: *const c_char, number: u32, mode: &mut DisplayMode) -> i32;
    safe fn GetGuiResources(process: Handle, kind: u32) -> u32;
    pub safe fn RedrawWindow(window: Handle, rect: Option<&Rect>, region: Handle, flags: u32) -> i32;
    pub safe fn FillRect(dc: Handle, rect: &Rect, brush: Handle) -> i32;
    pub fn ScrollDC(
        dc: Handle,
        dx: i32,
        dy: i32,
        scroll: *const Rect,
        clip: *const Rect,
        update_region: Handle,
        update: *mut Rect,
    ) -> i32;
    pub safe fn GetSystemMetrics(index: i32) -> i32;
    safe fn SetProcessDPIAware() -> i32;
    pub safe fn SetWindowsHookExA(kind: i32, callback: HookProcFn, module: Handle, thread: u32) -> Handle;
    pub fn CallNextHookEx(hook: Handle, code: i32, wparam: usize, lparam: isize) -> isize;
    fn MsgWaitForMultipleObjectsEx(
        count: u32,
        objects: *const Handle,
        patience: u32,
        wake_for: u32,
        flags: u32,
    ) -> u32;
}

#[link(name = "gdi32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "system" {
    pub safe fn SelectObject(dc: Handle, object: Handle) -> Handle;
    pub safe fn DeleteObject(object: Handle) -> i32;
    pub safe fn CreateCompatibleDC(dc: Handle) -> Handle;
    pub safe fn DeleteDC(dc: Handle) -> i32;
    pub safe fn SaveDC(dc: Handle) -> i32;
    pub safe fn RestoreDC(dc: Handle, state: i32) -> i32;
    pub safe fn CreateDIBSection(
        dc: Handle,
        info: &BitmapInfo,
        usage: u32,
        bits: &mut *mut u32,
        section: Handle,
        offset: u32,
    ) -> Handle;
    pub fn SetDIBitsToDevice(
        dc: Handle,
        x: i32,
        y: i32,
        width: u32,
        height: u32,
        source_x: i32,
        source_y: i32,
        first_line: u32,
        lines: u32,
        bits: *const u32,
        info: *const BitmapInfo,
        usage: u32,
    ) -> i32;
    pub safe fn SetBoundsRect(dc: Handle, rect: Option<&Rect>, flags: u32) -> u32;
    pub safe fn GetBoundsRect(dc: Handle, rect: &mut Rect, flags: u32) -> u32;
    fn LPtoDP(dc: Handle, points: *mut Point, count: i32) -> i32;
    pub safe fn GdiFlush() -> i32;
    fn GetObjectA(object: Handle, size: i32, buffer: *mut c_void) -> i32;
    pub safe fn CreateFontIndirectA(font: &LogFont) -> Handle;
    pub safe fn GetStockObject(index: i32) -> Handle;
    pub safe fn GetClipBox(dc: Handle, rect: &mut Rect) -> i32;
    pub safe fn IntersectClipRect(dc: Handle, left: i32, top: i32, right: i32, bottom: i32) -> i32;
    pub safe fn CreateRectRgn(left: i32, top: i32, right: i32, bottom: i32) -> Handle;
    pub safe fn CombineRgn(to: Handle, a: Handle, b: Handle, mode: i32) -> i32;
    pub safe fn GetRgnBox(region: Handle, rect: &mut Rect) -> i32;
}

#[link(name = "iphlpapi", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "system" {
    fn GetAdaptersInfo(list: *mut Adapter, size: &mut u32) -> u32;
    pub safe fn ConvertInterfaceGuidToLuid(card: &Guid, luid: &mut u64) -> u32;
    pub safe fn ConvertInterfaceLuidToIndex(luid: &u64, index: &mut u32) -> u32;
}

/// A number that Windows gives to a class, to a set of functions or to a network card.
pub type Guid = [u32; 4];

#[link(name = "ole32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "system" {
    pub safe fn CoInitializeEx(reserved: usize, model: u32) -> i32;
    pub safe fn CoUninitialize();
    pub fn CoCreateInstance(
        class: &Guid,
        outer: usize,
        context: u32,
        functions: &Guid,
        object: &mut usize,
    ) -> i32;
}

#[link(name = "advapi32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "system" {
    fn RegOpenKeyExA(from: Handle, name: *const c_char, options: u32, access: u32, key: &mut Handle) -> i32;
    fn RegEnumKeyA(key: Handle, number: u32, name: *mut u8, size: u32) -> i32;
    fn RegEnumValueW(
        key: Handle,
        number: u32,
        name: *mut u16,
        name_length: &mut u32,
        reserved: usize,
        kind: *mut u32,
        value: *mut u16,
        size: &mut u32,
    ) -> i32;
    fn RegGetValueA(
        from: Handle,
        key: *const c_char,
        name: *const c_char,
        kinds: u32,
        kind: *mut u32,
        value: *mut u32,
        size: &mut u32,
    ) -> i32;
    safe fn RegCloseKey(key: Handle) -> i32;
}

#[link(name = "ws2_32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "system" {
    fn WSAStartup(version: u16, data: *mut [u32; 128]) -> i32;
    safe fn WSACleanup() -> i32;
    fn gethostbyname(name: *const c_char) -> *const Host;
    safe fn socket(family: i32, kind: i32, protocol: i32) -> usize;
    fn setsockopt(socket: usize, level: i32, option: i32, value: *const u32, length: i32) -> i32;
    safe fn connect(socket: usize, to: &SocketAddress, length: i32) -> i32;
    fn send(socket: usize, data: *const u8, length: i32, flags: i32) -> i32;
    fn recv(socket: usize, data: *mut u8, length: i32, flags: i32) -> i32;
    safe fn closesocket(socket: usize) -> i32;
}

/// Connects to a server on the internet (TCP), sends it a question and collects its reply, until the server ends the
/// connection or `reply` is full. Returns the length of the reply. `patience` is for each part of it.
pub fn ask_server(name: &CStr, port: u16, question: &[u8], reply: &mut [u8], patience: u32) -> Option<usize> {
    // SAFETY: the memory is larger than what Windows writes there, 400 bytes.
    if unsafe { WSAStartup(0x0202, &mut [0; 128]) } != 0 {
        return None;
    }
    let length = exchange(name, port, question, reply, patience);
    WSACleanup();
    length
}

/// The part of `ask_server` that needs Windows' network functions to be ready.
fn exchange(name: &CStr, port: u16, question: &[u8], reply: &mut [u8], patience: u32) -> Option<usize> {
    // SAFETY: Windows returns null or a valid description, whose list of addresses ends with a null pointer.
    let address = unsafe { *gethostbyname(name.as_ptr()).as_ref()?.addresses.read().as_ref()? };
    let to = SocketAddress { family: AF_INET as u16, port: port.to_be_bytes(), address, zero: [0; 8] };
    let socket = socket(AF_INET, SOCK_STREAM, IPPROTO_TCP);
    if socket == INVALID_SOCKET {
        return None;
    }
    let mut length = 0;
    // SAFETY: the pointers and lengths belong together.
    unsafe {
        setsockopt(socket, SOL_SOCKET, SO_RCVTIMEO, &raw const patience, 4);
        if connect(socket, &to, size_of::<SocketAddress>() as i32) == 0 {
            send(socket, question.as_ptr(), question.len() as i32, 0);
            // The result is 0 at the end of the reply or if there is no room left, and negative for an error.
            while let rest = &mut reply[length..]
                && let Ok(more @ 1..) = usize::try_from(recv(socket, rest.as_mut_ptr(), rest.len() as i32, 0))
            {
                length += more;
            }
        }
    }
    closesocket(socket);
    Some(length)
}

/// Starts a function in a thread of its own. The caller closes the handle, which is 0 if there is no thread.
pub fn start_thread(function: ThreadFn) -> Handle {
    // SAFETY: the function gets a null pointer and doesn't use it.
    unsafe { CreateThread(0, 0, function, null_mut(), 0, null_mut()) }
}

/// Runs a function in a thread of its own and returns its result, or nothing if it takes longer than `patience`
/// milliseconds.
pub fn in_thread<T: Send>(function: fn() -> T, patience: u32) -> Option<T> {
    extern "system" fn run<T>(work: *mut c_void) -> u32 {
        let work: *mut (fn() -> T, Option<T>) = work.cast();
        // SAFETY: nothing else uses this memory until the thread has ended.
        unsafe { (*work).1 = Some(((*work).0)()) };
        0
    }

    let work = Box::into_raw(Box::new((function, None)));
    // SAFETY: the thread gets what it expects. If it hasn't ended in time, the memory stays, because it still uses it.
    unsafe {
        let thread = CreateThread(0, 0, run::<T>, work.cast(), 0, null_mut());
        let ended = thread != 0 && WaitForSingleObject(thread, patience) == 0;
        CloseHandle(thread);
        if ended { Box::from_raw(work).1 } else { None }
    }
}

/// Opens a key of the PC's registry for a function that reads from it. Nothing if there is no such key.
fn read_key<T>(name: &CStr, read: impl FnOnce(Handle) -> T) -> Option<T> {
    let mut key = 0;
    // SAFETY: the name is a C string.
    if unsafe { RegOpenKeyExA(LOCAL_MACHINE, name.as_ptr(), 0, READ_REAL_KEY, &mut key) } != 0 {
        return None;
    }
    let result = read(key);
    RegCloseKey(key);
    Some(result)
}

/// Whether a key of the registry has other keys in it.
pub fn registry_has_keys(name: &CStr) -> bool {
    // SAFETY: the memory has the size that is passed, and names of keys are shorter.
    read_key(name, |key| unsafe { RegEnumKeyA(key, 0, [0; 260].as_mut_ptr(), 260) } == 0) == Some(true)
}

/// All values in a key of the registry as texts, which makes sense only for texts, not for numbers. Nothing if one of
/// them can't be read.
pub fn registry_texts(name: &CStr) -> Option<Vec<String>> {
    read_key(name, |key| {
        let mut texts = Vec::new();
        let (mut name, mut text) = ([0; 1024], alloc::vec![0; 0x8000]);
        loop {
            let (mut name_length, mut size) = (name.len() as u32, text.len() as u32 * 2);
            let (number, name, value) = (texts.len() as u32, name.as_mut_ptr(), text.as_mut_ptr());
            // SAFETY: the memory has the sizes that are passed.
            match unsafe {
                RegEnumValueW(key, number, name, &mut name_length, 0, null_mut(), value, &mut size)
            } {
                0 => texts.push(String::from_utf16_lossy(&text[..size as usize / 2])),
                NO_MORE_ITEMS => return Some(texts),
                _ => return None,
            }
        }
    })?
}

/// A number in the registry.
pub fn registry_number(key: &CStr, name: &CStr) -> Option<u32> {
    let mut number = 0;
    // SAFETY: the names are C strings, and the number has the size that is passed.
    let error = unsafe {
        let (key, name) = (key.as_ptr(), name.as_ptr());
        RegGetValueA(LOCAL_MACHINE, key, name, RRF_RT_REG_DWORD, null_mut(), &mut number, &mut 4)
    };
    (error == 0).then_some(number)
}

/// The path of the game's exe, as Windows Firewall knows it: without links to other folders.
pub fn exe_path() -> Option<String> {
    let mut path = alloc::vec![0; 1024];
    let mut length = path.len() as u32;
    // SAFETY: the memory has the length that is passed.
    let done = unsafe { QueryFullProcessImageNameW(GetCurrentProcess(), 0, path.as_mut_ptr(), &mut length) };
    (done != 0).then(|| String::from_utf16_lossy(&path[..length as usize]))
}

/// Waits until there is a message for a window of this thread, such as input, but not longer than `patience`
/// milliseconds.
pub fn wait_for_input(patience: u32) {
    // SAFETY: without objects to wait for, there is no list of them.
    unsafe { MsgWaitForMultipleObjectsEx(0, core::ptr::null(), patience, QS_ALLINPUT, MWMO_INPUTAVAILABLE) };
}

/// Windows' list of the PC's network adapters.
pub fn network_adapters() -> Adapters {
    let mut size = 0;
    // SAFETY: without memory for the list, this only returns its size.
    unsafe { GetAdaptersInfo(core::ptr::null_mut(), &mut size) };
    let mut memory = alloc::vec![0; size.div_ceil(4) as usize];
    // SAFETY: the memory has at least the size that is passed.
    let error = unsafe { GetAdaptersInfo(memory.as_mut_ptr().cast(), &mut size) };
    if error != 0 {
        memory.clear();
    }
    Adapters(memory)
}

/// Converts a rectangle's corners from one window's client coordinates to another's.
pub fn map_rect(from: Handle, to: Handle, rect: &mut Rect) {
    // SAFETY: a RECT is two POINTs in a row.
    unsafe { MapWindowPoints(from, to, (&raw mut *rect).cast(), 2) };
}

/// Converts a rectangle's corners from logical to device coordinates.
pub fn logical_to_device(dc: Handle, rect: &mut Rect) {
    // SAFETY: a RECT is two POINTs in a row.
    unsafe { LPtoDP(dc, (&raw mut *rect).cast(), 2) };
}

pub fn window_rect(window: Handle) -> Rect {
    let mut rect = Rect::default();
    GetWindowRect(window, &mut rect);
    rect
}

pub fn client_rect(window: Handle) -> Rect {
    let mut rect = Rect::default();
    GetClientRect(window, &mut rect);
    rect
}

/// Screen position of a window's client area.
pub fn client_origin(window: Handle) -> Point {
    let mut origin = Point::default();
    ClientToScreen(window, &mut origin);
    origin
}

/// Makes Windows give the game the monitor's real resolution. With display scaling above 100%, Windows would
/// tell a program as old as the game that the monitor has a lower one, and enlarge what it draws.
pub fn use_real_resolution() {
    const PER_MONITOR_AWARE: isize = -3;
    // SAFETY: the names are C strings, and the function has this type.
    unsafe {
        let user32 = GetModuleHandleA(c"user32.dll".as_ptr());
        // Windows 10 has this since version 1703.
        let set = GetProcAddress(user32, c"SetProcessDpiAwarenessContext".as_ptr());
        if set == 0 {
            SetProcessDPIAware();
        } else {
            let set: extern "system" fn(isize) -> i32 = core::mem::transmute(set);
            set(PER_MONITOR_AWARE);
        }
    }
}

pub fn monitor_info(monitor: Handle) -> MonitorInfo {
    let empty = Rect::default();
    let mut info =
        MonitorInfo { size: size_of::<MonitorInfo>() as u32, monitor: empty, work: empty, flags: 0 };
    // SAFETY: `info` is valid and carries its size.
    unsafe { GetMonitorInfoA(monitor, &raw mut info) };
    info
}

pub fn font_description(font: Handle) -> Option<LogFont> {
    let mut description = LogFont::default();
    // SAFETY: the buffer has the size that is passed.
    let size = unsafe { GetObjectA(font, size_of::<LogFont>() as i32, (&raw mut description).cast()) };
    (size != 0).then_some(description)
}

pub fn has_class(window: Handle, class: &CStr) -> bool {
    let mut buffer = [0u8; 64];
    // SAFETY: the buffer has the size that is passed.
    let length = unsafe { GetClassNameA(window, buffer.as_mut_ptr(), buffer.len() as i32) };
    length > 0 && buffer[..length as usize] == *class.to_bytes()
}

pub fn has_child_of_class(window: Handle, class: &CStr) -> bool {
    // SAFETY: the class name is a C string, and a null title matches any title.
    unsafe { FindWindowExA(window, 0, class.as_ptr(), core::ptr::null()) != 0 }
}

/// How many bytes of the memory that a 32-bit program can use are still free.
pub fn free_memory() -> u32 {
    let mut status = [0; 8];
    GlobalMemoryStatus(&mut status);
    status[7]
}

/// How many objects for drawing the game has. Windows allows 10,000.
pub fn gdi_objects() -> u32 {
    GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS)
}

/// Overwrites memory that may be write-protected, such as code. Returns whether it could.
///
/// # Safety
/// `at` must be mapped, and changing it must be fine for any code that uses it.
pub unsafe fn overwrite(at: usize, bytes: &[u8]) -> bool {
    let mut old = 0;
    // SAFETY: as the caller guarantees.
    unsafe {
        if VirtualProtect(at, bytes.len(), PAGE_EXECUTE_READWRITE, &raw mut old) == 0 {
            return false;
        }
        core::ptr::copy_nonoverlapping(bytes.as_ptr(), at as *mut u8, bytes.len());
        VirtualProtect(at, bytes.len(), old, &raw mut old);
    }
    FlushInstructionCache(GetCurrentProcess(), at, bytes.len());
    true
}

/// Lets the processor run the code in memory that can already be read and written.
///
/// # Safety
/// The memory must belong to the caller, and must hold code that is fine to run.
pub unsafe fn make_executable(at: usize, size: usize) {
    let mut old = 0;
    // SAFETY: the memory is mapped, and stays readable and writable.
    unsafe { VirtualProtect(at, size, PAGE_EXECUTE_READWRITE, &raw mut old) };
    FlushInstructionCache(GetCurrentProcess(), at, size);
}

pub const PAGE_NOACCESS: u32 = 0x01;
pub const PAGE_READWRITE: u32 = 0x04;
const PAGE_EXECUTE_READWRITE: u32 = 0x40;
/// All four kinds of protection that let the processor run what is in the memory.
pub const ANY_EXECUTE: u32 = 0xF0;
pub const PAGE_GUARD: u32 = 0x100;
pub const MEM_COMMIT: u32 = 0x1000;
pub const MEM_IMAGE: u32 = 0x0100_0000;

pub const STILL_ACTIVE: u32 = 259;
pub const THREAD_SUSPEND_RESUME: u32 = 0x02;
pub const THREAD_GET_CONTEXT: u32 = 0x08;
pub const CONTEXT_CONTROL: u32 = 0x1_0001;
pub const CONTEXT_INTEGER: u32 = 0x1_0002;

pub const GENERIC_READ_WRITE: u32 = 0xC000_0000;
pub const FILE_APPEND_DATA: u32 = 0x04;
pub const FILE_SHARE_READ: u32 = 1;
pub const FILE_SHARE_ALL: u32 = 7;
pub const OPEN_EXISTING: u32 = 3;
pub const OPEN_ALWAYS: u32 = 4;
pub const FILE_BEGIN: u32 = 0;
pub const FILE_END: u32 = 2;

pub const DISPLAY_DEVICE_ACTIVE: u32 = 1;
pub const ENUM_CURRENT_SETTINGS: u32 = u32::MAX;
const GR_GDIOBJECTS: u32 = 0;

pub const MCI_PLAY: u32 = 0x0806;
pub const MCI_STATUS: u32 = 0x0814;
pub const MCI_FROM: u32 = 0x04;
pub const MCI_STATUS_ITEM: u32 = 0x0100;
pub const MCI_STATUS_NUMBER_OF_TRACKS: u32 = 3;

pub const WM_CREATE: u32 = 0x0001;
pub const WM_DESTROY: u32 = 0x0002;
pub const WM_MOVE: u32 = 0x0003;
pub const WM_SIZE: u32 = 0x0005;
pub const WM_PAINT: u32 = 0x000F;
pub const WM_ERASEBKGND: u32 = 0x0014;
pub const WM_ACTIVATEAPP: u32 = 0x001C;
pub const WM_GETMINMAXINFO: u32 = 0x0024;
pub const WM_SETFONT: u32 = 0x0030;
pub const WM_GETFONT: u32 = 0x0031;
pub const WM_WINDOWPOSCHANGING: u32 = 0x0046;
pub const WM_WINDOWPOSCHANGED: u32 = 0x0047;
pub const WM_STYLECHANGED: u32 = 0x007D;
pub const WM_DISPLAYCHANGE: u32 = 0x007E;
pub const WM_NCCREATE: u32 = 0x0081;
pub const WM_NCDESTROY: u32 = 0x0082;
pub const WM_TIMER: u32 = 0x0113;
pub const WM_MOUSEMOVE: u32 = 0x0200;
pub const WM_MBUTTONDBLCLK: u32 = 0x0209;
pub const WM_MOUSEWHEEL: u32 = 0x020A;
pub const WM_XBUTTONDOWN: u32 = 0x020B;
pub const WM_XBUTTONDBLCLK: u32 = 0x020D;
pub const WM_MOUSEHWHEEL: u32 = 0x020E;
pub const WM_ENTERSIZEMOVE: u32 = 0x0231;
pub const WM_EXITSIZEMOVE: u32 = 0x0232;
pub const WM_MOUSEHOVER: u32 = 0x02A1;

pub const SIZE_MINIMIZED: usize = 1;

pub const GWL_WNDPROC: i32 = -4;
pub const GWL_STYLE: i32 = -16;
pub const GWL_EXSTYLE: i32 = -20;
pub const GCL_HMODULE: i32 = -16;
pub const GA_ROOT: u32 = 2;
pub const CW_USEDEFAULT: i32 = i32::MIN;

pub const WS_POPUP: u32 = 0x8000_0000;
pub const WS_CHILD: u32 = 0x4000_0000;
pub const WS_MAXIMIZE: u32 = 0x0100_0000;
pub const WS_CAPTION: u32 = 0x00C0_0000;
pub const WS_SYSMENU: u32 = 0x0008_0000;
pub const WS_THICKFRAME: u32 = 0x0004_0000;
pub const WS_MINIMIZEBOX: u32 = 0x0002_0000;
pub const WS_MAXIMIZEBOX: u32 = 0x0001_0000;
pub const WS_EX_DLGMODALFRAME: u32 = 0x0001;
pub const WS_EX_WINDOWEDGE: u32 = 0x0100;
pub const WS_EX_CLIENTEDGE: u32 = 0x0200;
pub const WS_EX_STATICEDGE: u32 = 0x0002_0000;

pub const SWP_NOSIZE: u32 = 0x0001;
pub const SWP_NOMOVE: u32 = 0x0002;
pub const SWP_NOZORDER: u32 = 0x0004;
pub const SWP_NOACTIVATE: u32 = 0x0010;
pub const SWP_FRAMECHANGED: u32 = 0x0020;

pub const SW_SHOWNORMAL: i32 = 1;
pub const SW_SHOWMAXIMIZED: i32 = 3;
pub const SW_SCROLLCHILDREN: u32 = 1;
pub const SW_INVALIDATE: u32 = 2;
pub const SW_ERASE: u32 = 4;

pub const RDW_INVALIDATE: u32 = 0x0001;
pub const RDW_ERASE: u32 = 0x0004;
pub const RDW_ALLCHILDREN: u32 = 0x0080;

pub const MONITOR_DEFAULTTONEAREST: u32 = 2;
pub const SM_CXMAXTRACK: i32 = 59;
pub const SM_CYMAXTRACK: i32 = 60;

const QS_ALLINPUT: u32 = 0x04FF;
const MWMO_INPUTAVAILABLE: u32 = 0x0004;

pub const WH_CBT: i32 = 5;
pub const HCBT_CREATEWND: i32 = 3;

pub const DCB_RESET: u32 = 1;
pub const DCB_SET: u32 = 3;
pub const DCB_ENABLE: u32 = 4;
pub const REGION_ERROR: i32 = 0;
pub const NULLREGION: i32 = 1;
pub const RGN_COPY: i32 = 5;
pub const BLACK_BRUSH: i32 = 4;
pub const OBJ_DC: u32 = 3;

const AF_INET: i32 = 2;
const SOCK_STREAM: i32 = 1;
const IPPROTO_TCP: i32 = 6;
const SOL_SOCKET: i32 = 0xffff;
const SO_RCVTIMEO: i32 = 0x1006;
const INVALID_SOCKET: usize = usize::MAX;

/// `HKEY_LOCAL_MACHINE`
const LOCAL_MACHINE: Handle = 0x8000_0002_u32 as Handle;
/// Reading, and not from the part of the registry that Windows has for 32-bit programs.
const READ_REAL_KEY: u32 = 0x2_0119;
const RRF_RT_REG_DWORD: u32 = 0x10;
const NO_MORE_ITEMS: i32 = 259;

pub const COINIT_MULTITHREADED: u32 = 0;
pub const CLSCTX_INPROC_SERVER: u32 = 1;
