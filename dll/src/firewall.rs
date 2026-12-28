//! Finds out whether Windows Firewall keeps guests away from a game that this PC hosts.
//!
//! A PC can't try this itself: Windows doesn't apply the firewall to connections from the PC to itself. Windows' own
//! function for the question, `INetFwMgr::IsPortAllowed`, says yes to everything. So this reads the rules where Windows
//! keeps them, in the registry. Each is a text, whose format is
//! [MS-GPFAS](https://learn.microsoft.com/en-us/openspecs/windows_protocols/ms-gpfas/2efe0b76-7b4a-41ff-9050-1023f8196d16).
//!
//! In doubt, guests can get in: an address that works must not be missing from the list for them.

use core::ffi::CStr;

use crate::log::log;
use crate::win32::{Adapter, exe_path, registry_has_keys, registry_number, registry_texts};

/// A kind of network. Windows Firewall has settings and rules for each.
pub struct Network {
    /// Its name in the rules.
    pub name: &'static str,
    settings: &'static CStr,
}

pub const DOMAIN: Network = Network {
    name: "Domain",
    settings: cr"SYSTEM\CurrentControlSet\Services\SharedAccess\Parameters\FirewallPolicy\DomainProfile",
};
pub const PRIVATE: Network = Network {
    name: "Private",
    settings: cr"SYSTEM\CurrentControlSet\Services\SharedAccess\Parameters\FirewallPolicy\StandardProfile",
};
pub const PUBLIC: Network = Network {
    name: "Public",
    settings: cr"SYSTEM\CurrentControlSet\Services\SharedAccess\Parameters\FirewallPolicy\PublicProfile",
};

const RULES: &CStr =
    cr"SYSTEM\CurrentControlSet\Services\SharedAccess\Parameters\FirewallPolicy\FirewallRules";
/// Who else can decide instead of these rules: an organization that the PC belongs to, and firewalls of other makers,
/// which replace that of Windows. They have their own keys in these.
const OTHERS: [&CStr; 2] =
    [cr"SOFTWARE\Policies\Microsoft\WindowsFirewall", cr"SOFTWARE\Microsoft\Security Center\Provider\Fw"];
/// The part of Windows that applies the rules, and what is in `Start` if it has been switched off.
const SERVICE: &CStr = cr"SYSTEM\CurrentControlSet\Services\mpssvc";
const DISABLED: u32 = 4;

/// The part of Windows that listens on port 47624, for guests who look for a game. It tells them where the game
/// listens: on TCP port 2300.
const HELPER: &str = "\\dplaysvr.exe";
const TCP: &str = "6";
const UDP: &str = "17";

/// Whether guests can get in through a network card on this kind of network, as far as Windows Firewall is concerned.
pub fn lets_guests_in(card: &Adapter, network: &Network) -> bool {
    let setting = |name| registry_number(network.settings, name);
    if setting(c"EnableFirewall") != Some(1)
        // The player can switch the firewall off for single cards, as guides for VPNs say. One value lists their ids.
        || registry_texts(network.settings).is_none_or(|texts| texts.iter().any(|text| text.contains(card.id())))
        || registry_number(SERVICE, c"Start") == Some(DISABLED)
        || OTHERS.into_iter().any(registry_has_keys)
    {
        log!("the rules of Windows Firewall don't decide who gets in");
        return true;
    }
    let (Some(rules), Some(game)) = (registry_texts(RULES), exe_path()) else { return true };
    let open = setting(c"DefaultInboundAction") == Some(0);
    let lets_in = |program: &str, protocol, port| {
        let answers = rules.iter().filter_map(|rule| allows(rule, program, protocol, port, network.name));
        // The minimum, because one rule that blocks is stronger than all that allow.
        answers.min().unwrap_or(open)
    };
    // A guest looks for the game in both ways, and one is enough.
    setting(c"DoNotAllowExceptions") != Some(1)
        && (lets_in(HELPER, TCP, 47624) || lets_in(HELPER, UDP, 47624))
        && lets_in(&game, TCP, 2300)
}

/// Whether a rule allows or blocks that others connect to a program, if it is about that. `program` is a path or its
/// end. A rule looks like this:
/// `v2.10|Action=Allow|Active=TRUE|Dir=In|Protocol=6|Profile=Public|App=C:\Game\Game.exe|Name=Game|`
fn allows(rule: &str, program: &str, protocol: &str, port: u16, network: &str) -> Option<bool> {
    let (mut active, mut inbound, mut blocks, mut limited) = (false, false, false, false);
    // Whether one of the networks or ports in the rule is the right one. Without any, it is for all.
    let (mut right_network, mut right_port) = (None, None);
    for (field, value) in rule.split('|').filter_map(|field| field.split_once('=')) {
        match field {
            "Active" => active = value == "TRUE",
            "Dir" => inbound = value == "In",
            "Action" => blocks = value == "Block",
            "Protocol" if value != protocol => return None,
            "App" if !is_program(value, program) => return None,
            // What the variable in the path stands for is not looked at.
            "App" => limited |= value.contains('%'),
            // The rule is only for a service of Windows or for an app from the Store.
            "Svc" | "AppPkgId" | "PFN" => return None,
            "Profile" => *right_network.get_or_insert(false) |= value == network,
            _ if field.starts_with("LPort") => *right_port.get_or_insert(false) |= includes(value, port),
            "Protocol" | "Name" | "Desc" | "EmbedCtxt" | "Edge" | "Defer" => {}
            // For example, the rule is only for some of the other PCs.
            _ => limited = true,
        }
    }
    let applies = active && inbound && right_network != Some(false) && right_port != Some(false);
    // A rule that blocks only some guests leaves a doubt, so it doesn't count.
    (applies && !(blocks && limited)).then_some(!blocks)
}

/// Whether a path in a rule is that of the program. It can start with a variable such as `%SystemRoot%`, and often has
/// only small letters.
fn is_program(path: &str, program: &str) -> bool {
    let path = path.rsplit('%').next().unwrap_or(path);
    path.chars().rev().zip(program.chars().rev()).all(|(a, b)| a.to_lowercase().eq(b.to_lowercase()))
}

/// Whether a port is the one in a rule, or in its range, such as `2300-2400`. Words such as `RPC` stand for ports that
/// only parts of Windows use.
fn includes(ports: &str, port: u16) -> bool {
    let (first, last) = ports.split_once('-').unwrap_or((ports, ports));
    first.parse().is_ok_and(|first| port >= first) && last.parse().is_ok_and(|last| port <= last)
}
