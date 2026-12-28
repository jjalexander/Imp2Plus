//! Lets the players of a multiplayer game reach each other if their router is wrong about its address.
//!
//! With each message, a player's PC says where it wants the replies: at an address, or at the one that the message
//! came from. DirectPlay asks the router to let the other players in, and then names the address that the router
//! reports as its own. If the router is behind another one, nobody can reach that address, not even a player in
//! the same house: the game finds no games to join, or waits forever.
//!
//! So this keeps that address out of the messages, and the replies go to where the messages came from. For players
//! on the internet, the router then has to use the same port numbers as the PC, so this asks it to.

use core::ffi::{CStr, c_char, c_void};
use core::net::Ipv4Addr;
use core::sync::atomic::{AtomicUsize, Ordering};

use crate::address::range;
use crate::imports::replace_in;
use crate::log::{self, log};
use crate::map::call_to;
use crate::win32::{Handle, LoadLibraryA, overwrite};

/// Where the game sets up a connection, as the host and as a guest, and the instruction there: a call through
/// the table of DirectPlay's functions.
const SET_UP_CALLS: [usize; 2] = [0x0049_009e, 0x0049_03b3];
const SET_UP_CALL: [u8; 6] = [0xff, 0x91, 0x98, 0, 0, 0];
const SET_UP: usize = 0x98 / size_of::<usize>();

/// The part of DirectPlay that uses the network, and the function that it looks up to talk to the router.
const NETWORK_PART: &CStr = c"dpwsockx.dll";
const CREATE_HELPER: &CStr = c"DirectPlayNATHelpCreate";
/// The places of two functions in the helper's table, which follow each other.
const REGISTER_PORTS: usize = 6;
const REGISTERED_ADDRESS: usize = 7;
/// Asks for the same port numbers on the router as on the PC.
const FIXED_PORTS: u32 = 2;
/// What the helper returns if the router already uses the port. DirectPlay then tries the next one.
const PORT_TAKEN: i32 = 0x8015_f090_u32 as i32;
const FAILED: i32 = 0x8000_4005_u32 as i32;

/// An object of DirectPlay. It starts with the address of the table of its functions.
type Object = *const *const usize;
type SetUp = unsafe extern "system" fn(Object, *const c_void, u32) -> i32;
type GetProcAddress = unsafe extern "system" fn(Handle, *const c_char) -> usize;
type CreateHelper = unsafe extern "system" fn(*const c_void, *mut Object) -> i32;
type RegisterPorts = unsafe extern "system" fn(Object, usize, u32, u32, u32, usize, u32) -> i32;
type RegisteredAddress = unsafe extern "system" fn(Object, usize, usize, usize, usize, usize, u32) -> i32;

// The functions that the ones below stand in for.
static GET_PROC_ADDRESS: AtomicUsize = AtomicUsize::new(0);
static CREATE: AtomicUsize = AtomicUsize::new(0);
static REGISTER: AtomicUsize = AtomicUsize::new(0);
static ADDRESS: AtomicUsize = AtomicUsize::new(0);

/// Makes the game call `set_up`.
pub fn install() -> bool {
    let new: SetUp = set_up;
    let done = SET_UP_CALLS.map(|call| {
        let [a, b, c, d, e] = call_to(call, new as usize);
        // SAFETY: the exe has been checked, so this is in its code, and the new function has the type of the old
        // one.
        unsafe { *(call as *const [u8; 6]) == SET_UP_CALL && overwrite(call, &[a, b, c, d, e, 0x90]) }
    });
    done == [true; 2]
}

/// Changes what DirectPlay's network part imports, before the game has DirectPlay set up a connection.
unsafe extern "system" fn set_up(play: Object, connection: *const c_void, flags: u32) -> i32 {
    if GET_PROC_ADDRESS.load(Ordering::Relaxed) == 0 {
        let new: GetProcAddress = get_proc_address;
        // SAFETY: the name is a C string. The part stays loaded, because nothing here releases it.
        unsafe {
            let part = LoadLibraryA(NETWORK_PART.as_ptr());
            let found = part != 0
                && replace_in(
                    part as usize,
                    c"kernel32.dll",
                    c"GetProcAddress",
                    new as usize,
                    &GET_PROC_ADDRESS,
                );
            if !found {
                log!("router: DirectPlay's network part is missing or a different one");
            }
        }
    }
    // SAFETY: the game calls this as it would DirectPlay's own function.
    unsafe {
        let original: SetUp = core::mem::transmute(*(*play).add(SET_UP));
        let result = original(play, connection, flags);
        log!("DirectPlay set up: {result:08X}");
        result
    }
}

unsafe extern "system" fn get_proc_address(module: Handle, name: *const c_char) -> usize {
    // SAFETY: DirectPlay calls this as it would Windows' own function. A small number instead of a name asks for a
    // function by its number.
    unsafe {
        let original: GetProcAddress = core::mem::transmute(GET_PROC_ADDRESS.load(Ordering::Relaxed));
        let found = original(module, name);
        if found == 0 || name as usize <= 0xffff || CStr::from_ptr(name) != CREATE_HELPER {
            return found;
        }
        CREATE.store(found, Ordering::Relaxed);
        let new: CreateHelper = create_helper;
        new as usize
    }
}

/// Creates the helper and changes two functions in its table.
unsafe extern "system" fn create_helper(kind: *const c_void, helper: *mut Object) -> i32 {
    let register: RegisterPorts = register_ports;
    let address: RegisteredAddress = registered_address;
    // SAFETY: DirectPlay calls this as it would the original, which fills in `helper` if it returns 0.
    unsafe {
        let original: CreateHelper = core::mem::transmute(CREATE.load(Ordering::Relaxed));
        let result = original(kind, helper);
        log!("router: helper created: {result:08X}");
        if result == 0 {
            let table = **helper;
            // All helpers share one table, so it can have been changed already.
            if *table.add(REGISTER_PORTS) != register as usize {
                REGISTER.store(*table.add(REGISTER_PORTS), Ordering::Relaxed);
                ADDRESS.store(*table.add(REGISTERED_ADDRESS), Ordering::Relaxed);
                let [a, b, c, d] = (register as usize).to_ne_bytes();
                let [e, f, g, h] = (address as usize).to_ne_bytes();
                overwrite(table.add(REGISTER_PORTS) as usize, &[a, b, c, d, e, f, g, h]);
            }
        }
        result
    }
}

/// Has the router let other players in, on the same port as the PC's.
unsafe extern "system" fn register_ports(
    helper: Object,
    addresses: usize,
    size: u32,
    count: u32,
    duration: u32,
    ports: usize,
    flags: u32,
) -> i32 {
    // SAFETY: DirectPlay calls this as it would the original.
    unsafe {
        let original: RegisterPorts = core::mem::transmute(REGISTER.load(Ordering::Relaxed));
        let result = original(helper, addresses, size, count, duration, ports, flags | FIXED_PORTS);
        log!("router: asked for a port: {result:08X}");
        result
    }
}

/// Says that the router's address is not known. DirectPlay then uses none, and leaves the router's port open.
unsafe extern "system" fn registered_address(
    helper: Object,
    ports: usize,
    address: usize,
    size: usize,
    kind: usize,
    remaining: usize,
    flags: u32,
) -> i32 {
    // SAFETY: DirectPlay calls this as it would the original.
    let result = unsafe {
        let original: RegisteredAddress = core::mem::transmute(ADDRESS.load(Ordering::Relaxed));
        original(helper, ports, address, size, kind, remaining, flags)
    };
    // DirectPlay asks again and again.
    if log::count(result as usize).is_some() {
        let range = if result == 0 && address != 0 {
            // SAFETY: the original has written a `SOCKADDR_IN` there, which has the address after 4 bytes.
            range(Ipv4Addr::from(unsafe { *((address + 4) as *const [u8; 4]) }))
        } else {
            "none"
        };
        log!("router: its own address: {result:08X}, {range}");
    }
    if result == PORT_TAKEN { PORT_TAKEN } else { FAILED }
}
