//! Shows the host of a multiplayer game all addresses that a guest can use to connect to it.
//!
//! The game asks DirectPlay for the PC's addresses and shows only the first one. That can be one that no guest
//! can use, such as the one that the router reports as its own. So this makes its own list: the address of each
//! network card that is connected, which includes a mobile hotspot and a VPN, and the PC's address on the
//! internet. Which one a guest needs depends on where the guest is.
//!
//! An address is left out if guests surely can't get in there: if Windows Firewall blocks the network of the card (see
//! `firewall.rs`), or if a server on the internet can't connect to it (see `internet.rs`). Nothing has to check that
//! DirectPlay listens. It does so at all addresses at once, and if it can't, the game doesn't get as far as this.

use alloc::vec::Vec;
use core::ffi::{CStr, c_char};
use core::fmt::{self, Display, Formatter, Write};
use core::iter::successors;
use core::net::Ipv4Addr;

use crate::log::log;
use crate::map::{call_to, read};
use crate::win32::{Adapter, Adapters, network_adapters, overwrite};
use crate::{firewall, internet, networks};

/// The call that adds the address to "IP Address is ", and the function that it calls.
const ADD_ADDRESS_CALL: usize = 0x0059_5242;
const ADD_TEXT: usize = 0x006a_7965;
/// Gives one of the game's texts a new content.
const SET_TEXT: usize = 0x006a_76d3;
/// In the game's data: a pointer to an object that has a 1 at this offset if the player is the host.
const GAME: usize = 0x0075_a5b8;
const IS_HOST: usize = 0x58;

/// The start of the descriptions of network cards that only connect the PC to its own virtual machines.
const INTERNAL: [&[u8]; 3] =
    [b"Hyper-V Virtual Ethernet", b"VMware Virtual Ethernet", b"VirtualBox Host-Only Ethernet"];

/// What the host sees instead of the addresses if Windows Firewall blocks all of them. There is room for two lines of
/// about 50 letters.
const BLOCKED: &CStr =
    c"Windows Firewall keeps guests out. Allow the game and DirectPlay there, then host again.";

/// A text of the game, an MFC `CString`: the address of its characters.
type Text = *const c_char;
type SetText = unsafe extern "thiscall" fn(*mut Text, *const c_char) -> *mut Text;
type AddText = unsafe extern "thiscall" fn(*mut Text, *mut Text) -> *mut Text;

/// Makes the game call `add_address`.
pub fn install() -> bool {
    let new: AddText = add_address;
    // SAFETY: the exe has been checked, so this is in its code, and the new function has the type of the old
    // one.
    unsafe {
        *(ADD_ADDRESS_CALL as *const [u8; 5]) == call_to(ADD_ADDRESS_CALL, ADD_TEXT)
            && overwrite(ADD_ADDRESS_CALL, &call_to(ADD_ADDRESS_CALL, new as usize))
    }
}

/// Adds the address to the line that the game shows. If there are several, they become the whole line.
unsafe extern "thiscall" fn add_address(line: *mut Text, address: *mut Text) -> *mut Text {
    // SAFETY: the game calls this as it would its own function, with two of its texts. It doesn't use the
    // second one again.
    unsafe {
        let add_text: AddText = core::mem::transmute(ADD_TEXT);
        let set_text: SetText = core::mem::transmute(SET_TEXT);
        // Without an address, the text is empty or says so in words.
        if CStr::from_ptr(*address).to_bytes().first().is_some_and(u8::is_ascii_digit) {
            let Some(addresses) = usable_addresses(read(read(GAME) + IS_HOST) == 1) else {
                log!("addresses for guests: none");
                return set_text(line, BLOCKED.as_ptr());
            };
            log!("addresses for guests:{}", Ranges(&addresses));
            let list = Line::new(&addresses);
            if list.addresses > 1 {
                return set_text(line, list.bytes.as_ptr().cast());
            }
            if list.addresses == 1 {
                set_text(address, list.bytes.as_ptr().cast());
            }
        }
        add_text(line, address)
    }
}

/// The game has begun to wait for guests. Its lobby comes a few clicks later. The answer from the internet can take
/// seconds, so this asks for it now, but not if Windows Firewall is in the way: then Windows is probably asking the
/// player at this moment whether to allow the game.
pub fn hosting() {
    internet::forget();
    let adapters = network_adapters();
    let mut cards = cards(&adapters);
    leave_out_blocked(&mut cards);
    if cards.into_iter().any(has_router) {
        internet::ask();
    }
}

/// The addresses for guests, first those of network cards that are connected to a router. `None` if Windows Firewall
/// blocks all of them. Nobody connects to a player who isn't the host, so that player gets only the first one, and it
/// isn't checked.
fn usable_addresses(host: bool) -> Option<Vec<Ipv4Addr>> {
    let adapters = network_adapters();
    let mut cards = cards(&adapters);
    if !host {
        return Some(cards.into_iter().flat_map(addresses).take(1).collect());
    }
    let any = !cards.is_empty();
    leave_out_blocked(&mut cards);
    if any && cards.is_empty() {
        return None;
    }
    let (online, others) = cards.split_at(cards.partition_point(|card| has_router(card)));
    // Guests on the internet get in through a card with a router.
    let internet = if online.is_empty() { None } else { internet::address() };
    let online = online.iter().flat_map(|card| addresses(card));
    let others = others.iter().flat_map(|card| addresses(card));
    let mut found = Vec::new();
    for address in online.chain(internet).chain(others) {
        if !found.contains(&address) {
            found.push(address);
        }
    }
    Some(found)
}

/// The network cards that other PCs could use, first those that are connected to a router.
fn cards(adapters: &Adapters) -> Vec<&Adapter> {
    let (mut cards, others): (Vec<_>, Vec<_>) = successors(adapters.first(), |card| card.next())
        .filter(|card| addresses(card).next().is_some() && (has_router(card) || !is_internal(card)))
        .partition(|card| has_router(card));
    cards.extend(others);
    cards
}

/// Leaves out the network cards at which Windows Firewall surely keeps guests out.
fn leave_out_blocked(cards: &mut Vec<&Adapter>) {
    let kinds = networks::kinds();
    cards.retain(|card| {
        let network = kinds.as_ref().map(|kinds| kinds.of(card));
        let open = network.is_none_or(|network| firewall::lets_guests_in(card, network));
        let ranges: Vec<_> = addresses(card).collect();
        log!(
            "network{}, {}: {}",
            Ranges(&ranges),
            network.map_or("kind not known", |network| network.name),
            if open { "no block found" } else { "blocked by the firewall" }
        );
        open
    });
}

/// The addresses of a network card that another PC could use.
fn addresses(card: &Adapter) -> impl Iterator<Item = Ipv4Addr> {
    let addresses = card.addresses.texts().filter_map(|text| text.to_str().ok()?.parse::<Ipv4Addr>().ok());
    addresses.filter(|address| !address.is_link_local() && !address.is_loopback())
}

fn has_router(card: &Adapter) -> bool {
    card.gateways.texts().next().is_some()
}

fn is_internal(card: &Adapter) -> bool {
    INTERNAL.iter().any(|&start| card.description.starts_with(start))
}

/// The kind of network that an address belongs to. The log has this instead of the address.
pub fn range(address: Ipv4Addr) -> &'static str {
    match address.octets() {
        [10, ..] => "10.x.x.x",
        [172, 16..=31, ..] => "172.16.x.x",
        [192, 168, ..] => "192.168.x.x",
        [169, 254, ..] => "169.254.x.x",
        [100, 64..=127, ..] => "100.64.x.x",
        [127, ..] => "127.x.x.x",
        [0, 0, 0, 0] => "0.0.0.0",
        _ => "public",
    }
}

struct Ranges<'a>(&'a [Ipv4Addr]);

impl Display for Ranges<'_> {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        self.0.iter().try_for_each(|&address| write!(f, " {}", range(address)))
    }
}

/// The addresses as text, as many as there is room for. A nul follows.
struct Line {
    bytes: [u8; 112],
    length: usize,
    addresses: usize,
}

impl Line {
    fn new(addresses: &[Ipv4Addr]) -> Self {
        let mut line = Self { bytes: [0; 112], length: 0, addresses: 0 };
        for address in addresses {
            let end = line.length;
            let separator = if end == 0 { "" } else { ", " };
            if write!(line, "{separator}{address}").is_err() {
                line.bytes[end..].fill(0);
                break;
            }
            line.addresses += 1;
        }
        line
    }
}

impl Write for Line {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        let last = self.bytes.len() - 1;
        let room = self.bytes[..last].get_mut(self.length..self.length + text.len()).ok_or(fmt::Error)?;
        room.copy_from_slice(text.as_bytes());
        self.length += text.len();
        Ok(())
    }
}
