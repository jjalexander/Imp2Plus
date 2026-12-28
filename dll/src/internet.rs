//! Finds the address at which players on the internet can reach this PC, if there is one.
//!
//! The PC itself knows neither its address on the internet nor whether the routers on the way let anyone in. So this
//! asks a public server, which replies with the address that the question came from, and with whether it could
//! connect to a port there. The question contains nothing about the game or the player except the number of the port.

use core::ffi::{CStr, c_void};
use core::net::Ipv4Addr;

use crate::log::log;
use crate::state::Global;
use crate::win32::{CloseHandle, GetExitCodeThread, Handle, WaitForSingleObject, ask_server, start_thread};

/// The servers, and the question for each: a web page about port 47624, on which DirectPlay listens for guests who
/// look for a game. The second one is for when the first one doesn't reply.
const SERVERS: [(&CStr, &[u8]); 2] = [
    (c"ifconfig.co", b"GET /port/47624 HTTP/1.0\r\nHost: ifconfig.co\r\n\r\n"),
    (c"ipconfig.io", b"GET /port/47624 HTTP/1.0\r\nHost: ipconfig.io\r\n\r\n"),
];
const WEB_PORT: u16 = 80;
/// How long to wait for one server, and for everything, in milliseconds. A server needs two seconds to find out that
/// a port is closed.
const SERVER_PATIENCE: u32 = 4000;
const PATIENCE: u32 = 6000;

/// The thread that asks, or 0 if nobody has asked yet.
static THREAD: Global<Handle> = Global::new(0);

/// Forgets the last answer.
pub fn forget() {
    CloseHandle(THREAD.get());
    THREAD.set(0);
}

/// Asks, without waiting for the answer. The game must be waiting for guests already.
pub fn ask() {
    THREAD.set(start_thread(ask_servers));
}

/// The PC's address on the internet, if a server there can connect to it. Asks if nobody has yet. Waits for `PATIENCE`
/// at most, also if looking up a server takes longer.
pub fn address() -> Option<Ipv4Addr> {
    if THREAD.get() == 0 {
        ask();
    }
    let mut found = 0;
    if WaitForSingleObject(THREAD.get(), PATIENCE) == 0 {
        GetExitCodeThread(THREAD.get(), &mut found);
    }
    (found != 0).then(|| Ipv4Addr::from_bits(found))
}

/// Returns the address that a server could connect to, or 0.
extern "system" fn ask_servers(_: *mut c_void) -> u32 {
    let result = SERVERS.iter().find_map(|&(server, question)| {
        let mut reply = alloc::vec![0; 4096];
        let length = ask_server(server, WEB_PORT, question, &mut reply, SERVER_PATIENCE)?;
        result_in(core::str::from_utf8(reply.get(..length)?).ok()?)
    });
    log!(
        "port 47624 from the internet: {}",
        match result {
            Some((_, true)) => "open",
            Some((_, false)) => "closed",
            None => "no server replied",
        }
    );
    if let Some((address, true)) = result { address.to_bits() } else { 0 }
}

/// The PC's address and whether the server could connect to it.
fn result_in(reply: &str) -> Option<(Ipv4Addr, bool)> {
    let (_, result) = reply.split_once("\r\n\r\n")?;
    Some((field(result, "ip")?.parse().ok()?, field(result, "reachable")? == "true"))
}

/// The value of one field in a result such as `{"ip": "203.0.113.7", "port": 47624, "reachable": true}`.
fn field<'a>(result: &'a str, name: &str) -> Option<&'a str> {
    let trim = |text: &'a str| text.trim_matches(|c: char| c.is_ascii_whitespace() || c == '"');
    result
        .split(['{', ',', '}'])
        .filter_map(|part| part.split_once(':'))
        .find_map(|(key, value)| (trim(key) == name).then(|| trim(value)))
}
