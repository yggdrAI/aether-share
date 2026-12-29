//! Which way the data takes, in words a person can check
use iroh::endpoint::Connection;
use iroh::{TransportAddr, endpoint::PathId};
use serde::Serialize;
use std::net::IpAddr;

#[derive(Clone, Debug, Default, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    #[default]
    Unknown,
    /// Inside the same network, or this computer
    Local,
    /// Straight to the other device over the internet
    Internet,
    /// Through a relay server, which sees only encrypted data
    Relay,
}

#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct Route {
    pub scope: Scope,
    /// "wifi", "wifi_direct", "ethernet", "usb", "bluetooth", "hotspot", "vpn", "loopback" or "network" if it cannot be told
    pub medium: String,
    pub address: String,
    pub rtt_ms: f64,
}

pub fn of(c: &Connection) -> Route {
    let paths = c.paths();
    let Some(p) = paths.iter().find(|p| p.is_selected()).or_else(|| paths.iter().next()) else { return Route::default() };
    let _: PathId = p.id();
    let rtt_ms = p.rtt().as_secs_f64() * 1000.0;
    match p.remote_addr() {
        TransportAddr::Ip(a) => {
            let ip = a.ip().to_canonical();
            let near = nearby(ip);
            Route { scope: if near.is_some() { Scope::Local } else { Scope::Internet }, medium: near.unwrap_or_else(|| "network".into()), address: a.to_string(), rtt_ms }
        }
        TransportAddr::Relay(u) => Route { scope: Scope::Relay, medium: "network".into(), address: u.to_string(), rtt_ms },
        _ => Route { rtt_ms, ..Default::default() },
    }
}

/// The kind of interface if the address is in one of our own networks. A home's IPv6 addresses are public ones,
/// so only the network decides, not the kind of address.
fn nearby(ip: IpAddr) -> Option<String> {
    let all = if_addrs::get_if_addrs().ok()?;
    let hit = all.iter().find(|i| match (&i.addr, ip) {
        (if_addrs::IfAddr::V4(a), IpAddr::V4(b)) => a.ip == b || (u32::from(a.ip) ^ u32::from(b)) & u32::from(a.netmask) == 0,
        (if_addrs::IfAddr::V6(a), IpAddr::V6(b)) => a.ip == b || (u128::from(a.ip) ^ u128::from(b)) & u128::from(a.netmask) == 0,
        _ => false,
    });
    match hit {
        Some(i) => Some(medium(&i.name, i.ip() == ip)), // one of our own addresses: the other one runs on this computer
        None => match ip {
            IpAddr::V4(a) if a.is_private() || a.is_link_local() => Some("network".into()),
            IpAddr::V6(a) if a.is_unique_local() || a.is_unicast_link_local() => Some("network".into()),
            _ => None,
        },
    }
}

fn medium(name: &str, loopback: bool) -> String {
    let n = name.to_lowercase();
    let is = |l: &[&str]| l.iter().any(|p| n.starts_with(p));
    if loopback || n == "lo" {
        "loopback"
    } else if is(&["ap", "swlan", "wlan1"]) && cfg!(target_os = "android") {
        "hotspot"
    } else if is(&["bnep", "bt-pan", "bt_pan", "bluetooth"]) {
        "bluetooth"
    } else if is(&["p2p"]) {
        "wifi_direct"
    } else if is(&["tun", "wg", "tailscale", "ppp", "zt"]) {
        "vpn"
    } else if is(&["usb", "rndis", "ncm", "enx"]) {
        "usb"
    } else if is(&["wl", "wi-fi", "wifi"]) || std::path::Path::new(&format!("/sys/class/net/{name}/wireless")).exists() {
        "wifi"
    } else if is(&["en", "eth"]) {
        "ethernet"
    } else {
        "network"
    }
    .into()
}
