# Multiplayer: how to connect

Tested on Windows 11 with Imp2Plus.

## Which address a guest enters

The host sees its addresses on the screen where the players choose their countries: hold the mouse over the oval portrait
above the map, and the bar at the top shows them.

| Where the guest is | Address |
| --- | --- |
| On the same network as the host, by cable or Wi-Fi | Usually the first one, for example `192.168.1.20` |
| Connected to the host's mobile hotspot | `192.168.137.1`, which Windows always uses for that |
| In the same VPN | The host's address in the VPN |
| Somewhere else on the internet | The host's external address |

The host clicks the horsemen in the main menu, then the map on the wall. A guest clicks the horsemen, then the horsemen
again, and enters the address. Up to six people can play.

## How the addresses are checked

When you host a game, Imp2Plus leaves out the addresses that surely don't work:

- **Local network, hotspot, VPN:** Windows Firewall must let guests in on that network, both to the game and to
  `dplaysvr.exe`, the part of Windows that listens for them. Imp2Plus reads this from the firewall's rules. It can't try
  the address from another PC, so another firewall program or the router can still be in the way.
- **Internet:** the public service ifconfig.co, or ipconfig.io if that one doesn't reply, must be able to connect to TCP
  port 47624 at your address. The question contains only this number, but as any website does, the service sees your
  address. The other ports are not checked.

**If a local address is missing, or the bar says "Windows Firewall keeps guests out",** open Windows Security >
Firewall & network protection > Allow an app through firewall > Change settings. Allow both "Imperialism II" and
"Microsoft DirectPlay Helper" for your kind of network; a mobile hotspot counts as public. If one of them is not in the
list, add `Imperialism II.exe` from the game folder or `C:\Windows\SysWOW64\dplaysvr.exe`. Then host the game again.

## What each PC needs

- **DirectPlay**, a part of Windows that is off by default. Windows offers to install it when the game needs it. It is
  also under "Turn Windows features on or off" > Legacy Components.
- **Permission in the firewall, for the right kind of network.** Windows has separate rules for private and public
  networks, and the question that Windows asks can lead to a rule for only one of them.
- **Imp2Plus on all PCs.** Without it, the game may find no games to join.

## Ports

| Port | Protocol | Who needs it |
| --- | --- | --- |
| 47624 | TCP and UDP | The host |
| 2300 | TCP | Every player |
| 2350 | UDP | Every player |

If a port is taken, for example by a second instance on the same PC, the next one is used.

## Over the internet

This has not been tried yet. There are two ways.

**A VPN that connects the players** is the simpler one. All players join the same private network, and the guests enter
the host's address there. It needs no changes to the routers, and it works for players without an internet address of
their own.

**Without a VPN:**

- The host's router must forward all the ports above to the host's PC. If it supports UPnP, only 47624 has to be set up by
  hand. The PC should always get the same local address from the router.
- The routers of the guests must let 2300 and 2350 in. This happens by itself if they support UPnP.
- Each of these routers must have its own address on the internet. Many providers share one address among several
  customers, and then no setting in the router helps. Some providers give out an address of one's own on request.
- The ports are then open to everyone, for software from 1999. Remove the forwarding after the game.

**To see whether an address is shared,** compare the address on the router's status page with the one that a site such as
[ifconfig.co](https://ifconfig.co/) shows. If they differ, there is another router in between, for example the
provider's.

**To see whether the port is open,** host a game and open `https://ifconfig.co/port/47624` on the same PC.

## Two players on one PC

Start the game twice and enter one of the host's addresses in the second instance. The firewall doesn't matter for this.
If it keeps the host from seeing an address, enter the PC's own, which the command `ipconfig` shows.
