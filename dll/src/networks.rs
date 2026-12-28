//! Finds out which kind of network each network card is connected to: private, public or that of a company.
//!
//! Windows Firewall has rules for each kind, and uses those for the network of the card at which a message arrives.
//! Only Windows' list of networks tells the kind.

use alloc::vec::Vec;

use crate::firewall::{DOMAIN, Network, PRIVATE, PUBLIC};
use crate::map::read;
use crate::win32::*;

/// How long to wait for Windows' answer, in milliseconds. It takes about ten.
const PATIENCE: u32 = 1000;

/// Windows' list of networks, `{DCB00C01-570F-4A9B-8D69-199FDBA5723B}`, and its functions, `INetworkListManager`.
const NETWORK_LIST: Guid = [0xdcb0_0c01, 0x4a9b_570f, 0x9f19_698d, 0x3b72_a5db];
const NETWORK_LIST_FUNCTIONS: Guid = [0xdcb0_0000, 0x4a9b_570f, 0x9f19_698d, 0x3b72_a5db];

// The places of functions in the tables of Windows' objects, from `netlistmgr.h`.
const RELEASE: usize = 2;
/// `INetworkListManager::GetNetworkConnections`
const CONNECTIONS: usize = 9;
/// `IEnumNetworkConnections::Next`
const NEXT: usize = 8;
/// `INetworkConnection::GetNetwork` and `GetAdapterId`
const NETWORK: usize = 7;
const CARD: usize = 12;
/// `INetwork::GetCategory`
const CATEGORY: usize = 18;

/// The numbers of the network cards in Windows' list, and the kinds of their networks.
pub struct Kinds(Vec<(u32, &'static Network)>);

impl Kinds {
    /// The kind of a card's network. A network that Windows can't identify, such as the PC's own mobile hotspot, is not
    /// in the list and counts as public.
    pub fn of(&self, card: &Adapter) -> &'static Network {
        self.0.iter().find(|(number, _)| *number == card.index).map_or(&PUBLIC, |(_, kind)| kind)
    }
}

/// Asks Windows for the kinds of all networks. `None` if it doesn't know one of them, or doesn't answer.
pub fn kinds() -> Option<Kinds> {
    // In a thread of its own, this can't get in the way of what the game does with such objects.
    in_thread(ask, PATIENCE)?
}

fn ask() -> Option<Kinds> {
    if CoInitializeEx(0, COINIT_MULTITHREADED) < 0 {
        return None;
    }
    // SAFETY: Windows is ready for this now, and all objects are gone when it returns.
    let kinds = unsafe { connected_cards() };
    CoUninitialize();
    kinds.map(Kinds)
}

/// The cards in Windows' list of networks, see `Kinds`.
///
/// # Safety
/// Must be between `CoInitializeEx` and `CoUninitialize`.
unsafe fn connected_cards() -> Option<Vec<(u32, &'static Network)>> {
    let mut cards = Vec::new();
    let mut list = 0;
    // SAFETY: the functions at these places return things of these types.
    unsafe {
        CoCreateInstance(&NETWORK_LIST, 0, CLSCTX_INPROC_SERVER, &NETWORK_LIST_FUNCTIONS, &mut list);
        let connections = Object::new(list)?.object(CONNECTIONS)?;
        while let Some(connection) = connections.next() {
            let kind = match connection.object(NETWORK)?.get::<u32>(CATEGORY)? {
                0 => &PUBLIC,
                1 => &PRIVATE,
                2 => &DOMAIN,
                _ => return None,
            };
            cards.push((number_of(&connection.get(CARD)?)?, kind));
        }
    }
    Some(cards)
}

/// The number that `GetAdaptersInfo` has for a card.
fn number_of(card: &Guid) -> Option<u32> {
    let (mut luid, mut number) = (0, 0);
    let known = ConvertInterfaceGuidToLuid(card, &mut luid) == 0
        && ConvertInterfaceLuidToIndex(&luid, &mut number) == 0;
    known.then_some(number)
}

/// An object of Windows: its address. It starts with the address of the table of its functions.
struct Object(usize);

impl Object {
    fn new(address: usize) -> Option<Self> {
        // `then_some` would create an object without an address too, and release it.
        (address != 0).then(|| Self(address))
    }

    /// Calls a function that returns one thing.
    ///
    /// # Safety
    /// The object must have a function of this type at this place in its table.
    unsafe fn get<T: Default>(&self, place: usize) -> Option<T> {
        let mut result = T::default();
        // SAFETY: as the caller guarantees.
        let error = unsafe {
            let function: unsafe extern "system" fn(usize, &mut T) -> i32 =
                core::mem::transmute(self.function(place));
            function(self.0, &mut result)
        };
        (error == 0).then_some(result)
    }

    /// Calls a function that returns another object.
    ///
    /// # Safety
    /// As for `get`.
    unsafe fn object(&self, place: usize) -> Option<Self> {
        // SAFETY: as the caller guarantees.
        unsafe { self.get(place) }.and_then(Self::new)
    }

    /// The next connection.
    ///
    /// # Safety
    /// This must be the list of connections.
    unsafe fn next(&self) -> Option<Self> {
        let (mut object, mut count) = (0, 0);
        // SAFETY: the function has this type, and there is room for one connection.
        unsafe {
            let function: unsafe extern "system" fn(usize, u32, &mut usize, &mut u32) -> i32 =
                core::mem::transmute(self.function(NEXT));
            function(self.0, 1, &mut object, &mut count);
        }
        Self::new(object)
    }

    fn function(&self, place: usize) -> usize {
        // SAFETY: the object is valid until it is released, and the table is as long as its description says.
        unsafe { read(read(self.0) + place * size_of::<usize>()) }
    }
}

impl Drop for Object {
    fn drop(&mut self) {
        // SAFETY: every object has this function, and nothing uses this one afterwards.
        unsafe {
            let release: unsafe extern "system" fn(usize) -> u32 =
                core::mem::transmute(self.function(RELEASE));
            release(self.0);
        }
    }
}
