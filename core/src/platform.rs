//! Windows boundary. Never read credentials belonging to C# builds or the official client.
use crate::auth::{Failure, Login, CAMPUS, PORT};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    ffi::CStr,
    mem::size_of,
    net::{Ipv4Addr, Ipv6Addr},
    path::{Path, PathBuf},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::*,
    NetworkManagement::IpHelper::*,
    Networking::WinSock::*,
    Security::{Authorization::ConvertSidToStringSidW, Credentials::*, *},
    System::{Registry::*, Threading::*},
};
use zeroize::{Zeroize, Zeroizing};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
unsafe fn text(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut len = 0;
    while *p.add(len) != 0 {
        len += 1
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(p, len))
}
struct Owned(usize);
impl Drop for Owned {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0 as HANDLE);
        }
    }
}
pub struct Guard {
    _handle: Owned,
}

fn short_hash(s: &str) -> String {
    Sha256::digest(s.as_bytes())[..6]
        .iter()
        .map(|v| format!("{v:02x}"))
        .collect()
}
fn sid(process: HANDLE) -> Option<String> {
    unsafe {
        let mut token = null_mut();
        if OpenProcessToken(process, TOKEN_QUERY, &mut token) == 0 {
            return None;
        }
        let _token = Owned(token as usize);
        let mut needed = 0;
        GetTokenInformation(token, TokenUser, null_mut(), 0, &mut needed);
        if needed == 0 {
            return None;
        }
        let mut buffer = vec![0usize; (needed as usize).div_ceil(size_of::<usize>())];
        if GetTokenInformation(
            token,
            TokenUser,
            buffer.as_mut_ptr().cast(),
            needed,
            &mut needed,
        ) == 0
        {
            return None;
        }
        let u = &*buffer.as_ptr().cast::<TOKEN_USER>();
        let mut encoded = null_mut();
        if ConvertSidToStringSidW(u.User.Sid, &mut encoded) == 0 {
            return None;
        }
        let id = text(encoded);
        LocalFree(encoded.cast());
        Some(id)
    }
}
fn who() -> Result<String, Failure> {
    sid(unsafe { GetCurrentProcess() })
        .map(|id| short_hash(&id))
        .ok_or(Failure::CredentialStore)
}
fn name(suffix: &str) -> Result<Vec<u16>, Failure> {
    Ok(wide(&format!(
        r"Local\JLUConnect.SingleInstance.{}{}",
        who()?,
        suffix
    )))
}
pub fn single_instance(suffix: &str) -> Result<Guard, Failure> {
    let name = name(suffix)?;
    unsafe {
        SetLastError(0);
        let h = CreateMutexW(null(), 0, name.as_ptr());
        if h.is_null() {
            return Err(Failure::OtherClient);
        }
        let already = GetLastError() == ERROR_ALREADY_EXISTS;
        let g = Guard {
            _handle: Owned(h as usize),
        };
        if already {
            Err(Failure::OtherClient)
        } else {
            Ok(g)
        }
    }
}
pub fn legacy_busy() -> bool {
    let Ok(name) = name("") else { return true };
    unsafe {
        let h = OpenMutexW(0x00100000, 0, name.as_ptr());
        if h.is_null() {
            return GetLastError() != ERROR_FILE_NOT_FOUND;
        }
        CloseHandle(h);
        true
    }
}
pub fn pipe_name(demo: bool) -> Result<String, Failure> {
    let flag = if demo { ".demo" } else { "" };
    Ok(format!(r"\\.\pipe\JLUConnect.Rust.{}{flag}", who()?))
}
pub fn process_path(pid: u32, check_sid: bool) -> Option<PathBuf> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let _process = Owned(h as usize);
        if check_sid && sid(h)? != sid(GetCurrentProcess())? {
            return None;
        }
        let mut data = vec![0u16; 32768];
        let mut len = data.len() as u32;
        if QueryFullProcessImageNameW(h, 0, data.as_mut_ptr(), &mut len) == 0 {
            return None;
        }
        Some(PathBuf::from(String::from_utf16_lossy(
            &data[..len as usize],
        )))
    }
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
fn physical(name: &str, description: &str) -> bool {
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
        "虚拟",
        "回环",
    ]
    .iter()
    .any(|key| s.contains(key))
}
pub fn adapters() -> Vec<Adapter> {
    adapters_for(CAMPUS)
}
pub fn adapters_for(target: Ipv4Addr) -> Vec<Adapter> {
    let mut result = Vec::new();
    unsafe {
        let mut size = 16384u32;
        let mut bytes = Vec::<u64>::new();
        loop {
            if size == 0 || size > 8 * 1024 * 1024 {
                return result;
            }
            bytes.resize((size as usize).div_ceil(8), 0);
            let code = GetAdaptersAddresses(
                AF_UNSPEC as u32,
                GAA_FLAG_INCLUDE_GATEWAYS,
                null(),
                bytes.as_mut_ptr().cast(),
                &mut size,
            );
            if code == ERROR_BUFFER_OVERFLOW {
                continue;
            }
            if code != 0 {
                return result;
            }
            break;
        }
        let mut selected = 0;
        let route = GetBestInterface(u32::from_ne_bytes(target.octets()), &mut selected) == 0;
        let mut p = bytes.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
        while !p.is_null() {
            let a = &*p;
            p = a.Next;
            if a.IfType != 6 || a.AdapterName.is_null() || a.PhysicalAddressLength != 6 {
                continue;
            }
            let name = text(a.FriendlyName);
            if !physical(&name, &text(a.Description)) {
                continue;
            }
            let index = a.Anonymous1.Anonymous.IfIndex;
            let mut row = MIB_IF_ROW2 {
                InterfaceIndex: index,
                ..Default::default()
            };
            if GetIfEntry2(&mut row) != 0 || row.InterfaceAndOperStatusFlags._bitfield & 1 == 0 {
                continue;
            }
            let mut unicast = a.FirstUnicastAddress;
            let mut ip = None;
            let mut ipv6 = None;
            while !unicast.is_null() {
                let u = &*unicast;
                unicast = u.Next;
                if u.Address.lpSockaddr.is_null()
                    || u.Address.iSockaddrLength < size_of::<SOCKADDR_IN>() as i32
                {
                    continue;
                }
                let family = (*u.Address.lpSockaddr).sa_family;
                if family == AF_INET && ip.is_none() {
                    let address =
                        std::ptr::read_unaligned(u.Address.lpSockaddr.cast::<SOCKADDR_IN>());
                    let candidate = Ipv4Addr::from(address.sin_addr.S_un.S_addr.to_ne_bytes());
                    if !candidate.is_link_local()
                        && !candidate.is_loopback()
                        && !candidate.is_unspecified()
                    {
                        ip = Some(candidate);
                    }
                } else if family == AF_INET6
                    && u.Address.iSockaddrLength >= size_of::<SOCKADDR_IN6>() as i32
                    && ipv6.is_none()
                {
                    let addr6 =
                        std::ptr::read_unaligned(u.Address.lpSockaddr.cast::<SOCKADDR_IN6>());
                    let candidate = Ipv6Addr::from(addr6.sin6_addr.u.Byte);
                    let seg0 = candidate.segments()[0];
                    if !candidate.is_loopback()
                        && !candidate.is_unspecified()
                        && !candidate.is_multicast()
                        && (seg0 & 0xffc0) != 0xfe80
                        && (seg0 & 0xfe00) != 0xfc00
                    {
                        ipv6 = Some(candidate);
                    }
                }
            }
            let mut mac = [0; 6];
            mac.copy_from_slice(&a.PhysicalAddress[..6]);
            let rate = if row.ReceiveLinkSpeed == u64::MAX {
                0
            } else {
                row.ReceiveLinkSpeed / 1_000_000
            };
            result.push(Adapter {
                index,
                id: CStr::from_ptr(a.AdapterName.cast())
                    .to_string_lossy()
                    .into_owned(),
                name,
                ip,
                ipv6,
                up: a.OperStatus == 1,
                routed: route && selected == index,
                gateway: !a.FirstGatewayAddress.is_null(),
                dns: !a.FirstDnsServerAddress.is_null(),
                speed: rate,
                mac,
                rx: row.InOctets,
                tx: row.OutOctets,
            });
        }
    }
    result.sort_by_key(|a| (!a.ready(), !a.up, a.id.clone()));
    result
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

pub fn port_owner(ip: Option<Ipv4Addr>) -> Result<Option<String>, Failure> {
    port_owner_on(ip, PORT)
}
pub fn port_owner_on(ip: Option<Ipv4Addr>, port: u16) -> Result<Option<String>, Failure> {
    unsafe {
        let mut size = 0u32;
        GetExtendedUdpTable(
            null_mut(),
            &mut size,
            0,
            AF_INET as u32,
            UDP_TABLE_OWNER_PID,
            0,
        );
        for _ in 0..3 {
            if !(4..=16_777_216).contains(&size) {
                break;
            }
            let mut buf = vec![0u32; (size as usize).div_ceil(4)];
            let rc = GetExtendedUdpTable(
                buf.as_mut_ptr().cast(),
                &mut size,
                0,
                AF_INET as u32,
                UDP_TABLE_OWNER_PID,
                0,
            );
            if rc == ERROR_INSUFFICIENT_BUFFER {
                continue;
            }
            if rc != 0 {
                break;
            }
            let n = buf[0] as usize;
            if n > (buf.len() - 1) / 3 {
                break;
            }
            for row in buf[1..].chunks_exact(3).take(n) {
                let pid = row[2];
                if u16::from_be(row[1] as u16) != port || pid == std::process::id() {
                    continue;
                }
                if row[0] != 0 && ip.is_some_and(|addr| addr.octets() != row[0].to_ne_bytes()) {
                    continue;
                }
                let name = process_path(pid, false)
                    .and_then(|p| p.file_name().map(|s| s.to_string_lossy().into_owned()))
                    .unwrap_or_else(|| "系统进程".into());
                return Ok(Some(format!("{name} · PID {pid}")));
            }
            return Ok(None);
        }
    }
    Err(Failure::NetworkUnavailable)
}

pub struct Vault(Vec<u16>);
impl Vault {
    pub fn new(dir: &Path) -> Self {
        Self(wide(&format!(
            "JLUConnect.Rust/{}",
            short_hash(&dir.to_string_lossy().to_lowercase())
        )))
    }
    pub fn for_account(dir: &Path, account_id: &str) -> Self {
        Self(wide(&format!(
            "JLUConnect.Rust/{}/{}",
            short_hash(&dir.to_string_lossy().to_lowercase()),
            account_id
        )))
    }
    pub fn save(&self, login: &Login) -> Result<(), Failure> {
        let mut name = wide(&login.user);
        let mut pass = Zeroizing::new(login.password.as_bytes().to_vec());
        let cred = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: self.0.as_ptr().cast_mut(),
            UserName: name.as_mut_ptr(),
            CredentialBlobSize: pass.len() as u32,
            CredentialBlob: pass.as_mut_ptr(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            ..Default::default()
        };
        if unsafe { CredWriteW(&cred, 0) } == 0 {
            Err(Failure::CredentialStore)
        } else {
            Ok(())
        }
    }
    pub fn read(&self) -> Result<Login, Failure> {
        unsafe {
            let mut ptr = null_mut();
            if CredReadW(self.0.as_ptr(), CRED_TYPE_GENERIC, 0, &mut ptr) == 0 || ptr.is_null() {
                return Err(if GetLastError() == ERROR_NOT_FOUND {
                    Failure::MissingCredential
                } else {
                    Failure::CredentialStore
                });
            }
            let cred = &*ptr;
            let res = if cred.CredentialBlob.is_null() || cred.CredentialBlobSize == 0 {
                Err(Failure::MissingCredential)
            } else {
                let buf = std::slice::from_raw_parts_mut(
                    cred.CredentialBlob,
                    cred.CredentialBlobSize as usize,
                );
                let value = String::from_utf8(buf.to_vec()).map_err(|_| Failure::CredentialStore);
                buf.zeroize();
                value.and_then(|password| Login::new(text(cred.UserName), password))
            };
            CredFree(ptr.cast());
            res
        }
    }
    pub fn forget(&self) -> Result<(), Failure> {
        unsafe {
            if CredDeleteW(self.0.as_ptr(), CRED_TYPE_GENERIC, 0) == 0
                && GetLastError() != ERROR_NOT_FOUND
            {
                Err(Failure::CredentialStore)
            } else {
                Ok(())
            }
        }
    }
}
fn reg_read_string(subkey: &[u16], value: &[u16]) -> Option<String> {
    unsafe {
        let mut size = 0u32;
        if RegGetValueW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            null_mut(),
            &mut size,
        ) != 0
            || size == 0
            || size > 32768
        {
            return None;
        }
        let mut buf = vec![0u16; (size as usize).div_ceil(2)];
        if RegGetValueW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            buf.as_mut_ptr().cast(),
            &mut size,
        ) != 0
        {
            return None;
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..len]))
    }
}

#[derive(Clone, Debug, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SystemProxy {
    pub enabled: bool,
    pub server: String,
    pub pac_url: String,
}

pub fn copy_text(text: &str) -> bool {
    use std::{
        io::Write,
        os::windows::process::CommandExt,
        process::{Command, Stdio},
    };
    let Ok(mut child) = Command::new("clip.exe")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(0x08000000)
        .spawn()
    else {
        return false;
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(text.as_bytes());
    }
    child.wait().is_ok_and(|s| s.success())
}

pub fn system_proxy() -> SystemProxy {
    let key = wide(r"Software\Microsoft\Windows\CurrentVersion\Internet Settings");
    let enable_name = wide("ProxyEnable");
    let mut enabled_val = 0u32;
    let mut size = size_of::<u32>() as u32;
    let enabled = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            enable_name.as_ptr(),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&mut enabled_val as *mut u32).cast(),
            &mut size,
        ) == 0
            && enabled_val != 0
    };
    let server = reg_read_string(&key, &wide("ProxyServer")).unwrap_or_default();
    let pac_url = reg_read_string(&key, &wide("AutoConfigURL")).unwrap_or_default();
    SystemProxy {
        enabled,
        server,
        pac_url,
    }
}

fn is_previous_startup(exe: &Path, existing: &str) -> bool {
    let Some(folder) = exe.parent() else {
        return false;
    };
    let Some(project) = folder.parent() else {
        return false;
    };
    if folder
        .file_name()
        .is_none_or(|name| !name.eq_ignore_ascii_case("out"))
    {
        return false;
    }
    let previous = project.join("rust").join("out").join("jlu-connect.exe");
    existing
        .trim()
        .eq_ignore_ascii_case(&format!("\"{}\" --tray", previous.display()))
}

/// Only move this project's existing opt-in. Do not enable startup for a fresh install.
pub fn migrate_startup_path() -> Result<(), String> {
    let path = std::env::current_exe().map_err(|_| "获取启动路径失败")?;
    if path
        .parent()
        .is_some_and(|p| p.join("portable.flag").is_file())
    {
        return Ok(());
    }
    let key = wide(r"Software\Microsoft\Windows\CurrentVersion\Run");
    let name = wide("JLUConnect.Rust");
    if reg_read_string(&key, &name).is_some_and(|cmd| is_previous_startup(&path, &cmd)) {
        startup(true)?;
    }
    Ok(())
}

pub fn startup(enable: bool) -> Result<(), String> {
    let path = std::env::current_exe().map_err(|_| "获取启动路径失败")?;
    let exe_str = path.to_string_lossy().to_string();
    let portable = path
        .parent()
        .is_some_and(|p| p.join("portable.flag").is_file());
    let value_name = if portable {
        format!("JLUConnect.Rust.{}", short_hash(&exe_str.to_lowercase()))
    } else {
        "JLUConnect.Rust".to_string()
    };
    let cmd = wide(&format!("\"{}\" --tray", path.display()));
    let key = wide(r"Software\Microsoft\Windows\CurrentVersion\Run");
    let name = wide(&value_name);
    if !enable {
        if let Some(existing) = reg_read_string(&key, &name) {
            if !existing.to_lowercase().contains(&exe_str.to_lowercase()) {
                return Ok(());
            }
        }
    }
    let code = unsafe {
        if enable {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                name.as_ptr(),
                REG_SZ,
                cmd.as_ptr().cast(),
                (cmd.len() * 2) as u32,
            )
        } else {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr())
        }
    };
    if code == 0 || !enable && code == ERROR_FILE_NOT_FOUND {
        Ok(())
    } else {
        Err("无法更改当前用户的开机启动设置".into())
    }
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
    fn startup_relocation_only_matches_the_previous_project_output() {
        let exe = Path::new(r"D:\test\out\jlu-connect.exe");
        assert!(is_previous_startup(
            exe,
            r#""D:\test\rust\out\jlu-connect.exe" --tray"#
        ));
        assert!(!is_previous_startup(
            exe,
            r#""D:\elsewhere\rust\out\jlu-connect.exe" --tray"#
        ));
        assert!(!is_previous_startup(
            exe,
            r#""D:\test\rust\out\jlu-connect.exe" --demo"#
        ));
        assert!(!is_previous_startup(exe, ""));
    }
    #[test]
    fn isolated_guard_blocks_duplicates() {
        let suffix = format!(".test.{}", std::process::id());
        let g = single_instance(&suffix).unwrap();
        assert!(single_instance(&suffix).is_err());
        drop(g);
        assert!(single_instance(&suffix).is_ok());
    }
}

/// Only expose the route category. Interface labels can contain personal data.
pub fn route_to(target: Ipv4Addr, selected_index: u32) -> &'static str {
    unsafe {
        let mut index = 0;
        if GetBestInterface(u32::from_ne_bytes(target.octets()), &mut index) != 0 {
            return "unknown";
        }
        if index == selected_index {
            return "wired";
        }
        let mut row = MIB_IF_ROW2 {
            InterfaceIndex: index,
            ..Default::default()
        };
        if GetIfEntry2(&mut row) != 0 {
            return "other";
        }
        let name = format!(
            "{} {}",
            String::from_utf16_lossy(&row.Alias),
            String::from_utf16_lossy(&row.Description)
        );
        route_category(&name)
    }
}
fn route_category(name: &str) -> &'static str {
    let s = name.to_lowercase();
    if ["clash", "mihomo", "sing-box", "singbox"]
        .iter()
        .any(|k| s.contains(k))
    {
        "clash"
    } else if [
        "tun",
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

/// One bounded synchronous echo. The speed test calls this on a blocking worker.
pub(crate) fn echo_from(source: Ipv4Addr, target: Ipv4Addr) -> Option<u32> {
    unsafe {
        let h = IcmpCreateFile();
        if h.is_null() || h == INVALID_HANDLE_VALUE {
            return None;
        }
        let payload = [0x4au8; 32];
        // Aligned reply structure plus returned data and error details, alive until the synchronous call returns.
        let mut reply = [0u64; 64];
        let n = IcmpSendEcho2Ex(
            h,
            null_mut(),
            None,
            null(),
            u32::from_ne_bytes(source.octets()),
            u32::from_ne_bytes(target.octets()),
            payload.as_ptr().cast(),
            payload.len() as u16,
            null(),
            reply.as_mut_ptr().cast(),
            std::mem::size_of_val(&reply) as u32,
            750,
        );
        IcmpCloseHandle(h);
        if n == 0 {
            return None;
        }
        let first = &*reply.as_ptr().cast::<ICMP_ECHO_REPLY>();
        (first.Status == 0 && first.Address == u32::from_ne_bytes(target.octets()))
            .then_some(first.RoundTripTime)
    }
}

#[test]
fn route_labels_distinguish_tunnels_from_other_adapters() {
    assert_eq!(route_category("Mihomo Meta"), "clash");
    assert_eq!(route_category("Wintun Userspace Tunnel"), "tunnel");
    assert_eq!(route_category("Wi-Fi"), "other");
}
