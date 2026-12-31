//! OS boundary: Windows (x64 / ARM64) and Unix (macOS / Linux).
//! Never read credentials belonging to C# builds or the official client.
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::net::{Ipv4Addr, Ipv6Addr};

#[cfg(windows)]
#[path = "platform/windows.rs"]
mod imp;
#[cfg(unix)]
#[path = "platform/unix.rs"]
mod imp;

pub use imp::*;

#[cfg(any(unix, test))]
#[path = "platform/unix_vault.rs"]
mod unix_vault;
#[cfg(unix)]
pub use unix_vault::Vault;

pub(crate) fn short_hash(s: &str) -> String {
    Sha256::digest(s.as_bytes())[..6]
        .iter()
        .map(|v| format!("{v:02x}"))
        .collect()
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Adapter {
    #[serde(skip)]
    pub index: u32,
    pub id: String,
    pub name: String,
    pub ip: Option<Ipv4Addr>,
    pub ipv6: Option<Ipv6Addr>,
    pub up: bool,
    pub routed: bool,
    pub gateway: bool,
    pub dns: bool,
    pub speed: u64,
    #[serde(skip)]
    pub mac: [u8; 6],
    #[serde(skip)]
    pub rx: u64,
    #[serde(skip)]
    pub tx: u64,
}

impl Adapter {
    pub fn link_ready(&self) -> bool {
        self.up && self.ip.is_some() && self.mac != [0; 6]
    }
    pub fn ready(&self) -> bool {
        self.link_ready() && self.routed
    }
    pub fn sample() -> Self {
        Self {
            id: "example".into(),
            name: "演示以太网".into(),
            ip: Some(Ipv4Addr::new(192, 0, 2, 8)),
            ipv6: Some("2001:db8::8".parse().unwrap()),
            up: true,
            routed: true,
            speed: 1000,
            gateway: true,
            dns: true,
            mac: [2, 0, 0, 0, 0, 1],
            ..Default::default()
        }
    }
}

#[derive(Clone, Debug, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SystemProxy {
    pub enabled: bool,
    pub server: String,
    pub pac_url: String,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct WirelessScene {
    /// "none" | "jlu_wifi" | "hotspot" | "wifi_alongside_wired"
    pub kind: String,
    /// Only populated for recognized campus SSIDs (JLU.WIFI / JLU.PC / JLU-*).
    pub ssid: String,
}

impl WirelessScene {
    pub fn none() -> Self {
        Self {
            kind: "none".into(),
            ssid: String::new(),
        }
    }
    pub fn classify(ssid: &str, wired_up: bool) -> Self {
        let trimmed = ssid.trim();
        if trimmed.is_empty() {
            return Self::none();
        }
        let upper = trimmed.to_ascii_uppercase();
        let is_jlu = upper == "JLU.WIFI"
            || upper == "JLU.PC"
            || upper.starts_with("JLU.")
            || upper.starts_with("JLU-")
            || upper.starts_with("JLU_");
        if is_jlu {
            Self {
                kind: "jlu_wifi".into(),
                ssid: trimmed.to_string(),
            }
        } else if wired_up {
            Self {
                kind: "wifi_alongside_wired".into(),
                ssid: String::new(),
            }
        } else {
            Self {
                kind: "hotspot".into(),
                ssid: String::new(),
            }
        }
    }
}

pub(crate) fn physical(name: &str, description: &str) -> bool {
    let s = format!("{name} {description}").to_lowercase();
    ![
        "virtual",
        "hyper-v",
        "vethernet",
        "vmware",
        "vbox",
        "loopback",
        "wsl",
        "docker",
        "tap-",
        "tap windows",
        "wintun",
        "wireguard",
        "tailscale",
        "zerotier",
        "tunnel",
        "vpn",
        "radmin",
        "clash",
        "mihomo",
        "sing-box",
        "singbox",
        "npcap",
        "bluetooth",
        "hamachi",
        "sangfor",
        "openvpn",
        "softether",
        "utun",
        "awdl",
        "llw",
        "bridge",
        "veth",
        "br-",
        "virbr",
        "虚拟",
        "回环",
    ]
    .iter()
    .any(|key| s.contains(key))
}

pub fn select(list: &[Adapter], pinned: &str) -> Option<Adapter> {
    if !pinned.is_empty() {
        return list
            .iter()
            .find(|a| a.id.eq_ignore_ascii_case(pinned))
            .cloned();
    }
    if list.len() == 1 {
        return list.first().cloned();
    }
    let mut candidates = list.iter().filter(|a| a.ready());
    let first = candidates.next()?.clone();
    candidates.next().is_none().then_some(first)
}

pub(crate) fn route_category(name: &str) -> &'static str {
    let s = name.to_lowercase();
    if ["clash", "mihomo", "sing-box", "singbox"]
        .iter()
        .any(|k| s.contains(k))
    {
        "clash"
    } else if [
        "tun",
        "utun",
        "wireguard",
        "tap-",
        "vpn",
        "tailscale",
        "zerotier",
        "隧道",
    ]
    .iter()
    .any(|k| s.contains(k))
    {
        "tunnel"
    } else {
        "other"
    }
}

/// Parse local proxy host:port when SystemProxy points to localhost / 127.0.0.1.
pub fn parse_local_proxy_addr(server: &str) -> Option<std::net::SocketAddr> {
    let trimmed = server.trim();
    if trimmed.is_empty() {
        return None;
    }
    // Windows ProxyServer may be "127.0.0.1:7890" or "http=127.0.0.1:7890;https=127.0.0.1:7890"
    for part in trimmed.split(';') {
        let entry = part.split_once('=').map(|(_, v)| v).unwrap_or(part).trim();
        let entry = entry
            .strip_prefix("http://")
            .or_else(|| entry.strip_prefix("https://"))
            .or_else(|| entry.strip_prefix("socks5://"))
            .unwrap_or(entry);
        let (host, port_str) = entry.rsplit_once(':')?;
        let port: u16 = port_str.parse().ok()?;
        let host_clean = host.trim_matches(|c| c == '[' || c == ']');
        if host_clean == "127.0.0.1" || host_clean.eq_ignore_ascii_case("localhost") {
            return Some((Ipv4Addr::LOCALHOST, port).into());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn virtual_cards_and_missing_binding_are_not_selected() {
        assert!(!physical("Ethernet", "VMware Virtual Ethernet"));
        assert!(!physical("vEthernet (WSL)", "Microsoft"));
        assert!(!physical(
            "Radmin VPN",
            "Famatech Radmin VPN Ethernet Adapter"
        ));
        assert!(!physical("Clash Tunnel", "Meta Tunnel"));
        assert!(!physical(
            "Bluetooth Network Connection",
            "Bluetooth Device"
        ));
        assert!(physical("以太网", "Intel I225-V"));
        assert!(select(&[Adapter::sample()], "missing").is_none());
        assert!(select(&[Adapter::sample(), Adapter::sample()], "").is_none());
    }

    #[test]
    fn link_ready_distinguishes_route_state() {
        let mut a = Adapter::sample();
        a.routed = false;
        assert!(a.link_ready());
        assert!(!a.ready());
    }

    #[test]
    fn isolated_guard_blocks_duplicates() {
        let suffix = format!(".test.{}", std::process::id());
        let g = single_instance(&suffix).unwrap();
        assert!(single_instance(&suffix).is_err());
        drop(g);
        assert!(single_instance(&suffix).is_ok());
    }

    #[test]
    fn route_labels_distinguish_tunnels_from_other_adapters() {
        assert_eq!(route_category("Mihomo Meta"), "clash");
        assert_eq!(route_category("Wintun Userspace Tunnel"), "tunnel");
        assert_eq!(route_category("utun3"), "tunnel");
        assert_eq!(route_category("Wi-Fi"), "other");
    }

    #[test]
    fn wireless_scene_classifies_campus_and_redacts_personal_hotspot() {
        let jlu = WirelessScene::classify("JLU.WIFI", false);
        assert_eq!(jlu.kind, "jlu_wifi");
        assert_eq!(jlu.ssid, "JLU.WIFI");

        let jlu_pc = WirelessScene::classify("JLU.PC", true);
        assert_eq!(jlu_pc.kind, "jlu_wifi");
        assert_eq!(jlu_pc.ssid, "JLU.PC");

        let personal = WirelessScene::classify("MyPhone5G", false);
        assert_eq!(personal.kind, "hotspot");
        assert!(personal.ssid.is_empty());

        let alongside = WirelessScene::classify("HomeWiFi", true);
        assert_eq!(alongside.kind, "wifi_alongside_wired");
        assert!(alongside.ssid.is_empty());
    }

    #[test]
    fn local_proxy_parser_handles_windows_and_url_formats() {
        assert_eq!(
            parse_local_proxy_addr("127.0.0.1:7890"),
            Some(([127, 0, 0, 1], 7890).into())
        );
        assert_eq!(
            parse_local_proxy_addr("http=localhost:10809;https=localhost:10809"),
            Some(([127, 0, 0, 1], 10809).into())
        );
        assert_eq!(parse_local_proxy_addr("10.0.0.2:8080"), None);
    }
}
