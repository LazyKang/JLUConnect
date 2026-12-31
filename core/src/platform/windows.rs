//! Windows x64 / ARM64 platform implementation.
use super::{physical, route_category, short_hash, Adapter, SystemProxy, WirelessScene};
use crate::auth::{Failure, Login, CAMPUS, PORT};
use std::{
    ffi::CStr,
    mem::size_of,
    net::{Ipv4Addr, Ipv6Addr},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::*,
    NetworkManagement::IpHelper::*,
    Networking::WinSock::*,
    Security::{Authorization::ConvertSidToStringSidW, Credentials::*, *},
    System::{Registry::*, Threading::*},
    UI::WindowsAndMessaging::{
        SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_SETTINGCHANGE,
    },
};
use zeroize::{Zeroize, Zeroizing};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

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

fn has_connected_wifi() -> bool {
    unsafe {
        let mut size = 16384u32;
        let mut bytes = Vec::<u64>::new();
        loop {
            if size == 0 || size > 8 * 1024 * 1024 {
                return false;
            }
            bytes.resize((size as usize).div_ceil(8), 0);
            let code = GetAdaptersAddresses(
                AF_INET as u32,
                0,
                null(),
                bytes.as_mut_ptr().cast(),
                &mut size,
            );
            if code == ERROR_BUFFER_OVERFLOW {
                continue;
            }
            if code != 0 {
                return false;
            }
            break;
        }
        let mut p = bytes.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
        while !p.is_null() {
            let a = &*p;
            p = a.Next;
            if a.IfType == 71 && a.OperStatus == 1 {
                return true;
            }
        }
        false
    }
}

pub fn detect_wireless_scene(wired_up: bool) -> WirelessScene {
    if !has_connected_wifi() {
        return WirelessScene::none();
    }
    let output = Command::new("netsh")
        .args(["wlan", "show", "interfaces"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    let Ok(out) = output else {
        return if wired_up {
            WirelessScene {
                kind: "wifi_alongside_wired".into(),
                ssid: String::new(),
            }
        } else {
            WirelessScene {
                kind: "hotspot".into(),
                ssid: String::new(),
            }
        };
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let mut ssid = String::new();
    for line in text.lines() {
        let trimmed = line.trim();
        let lower = trimmed.to_ascii_lowercase();
        if lower.starts_with("ssid") && !lower.starts_with("bssid") {
            if let Some((_, val)) = trimmed.split_once(':') {
                let candidate = val.trim();
                if !candidate.is_empty() {
                    ssid = candidate.to_string();
                    break;
                }
            }
        }
    }
    if ssid.is_empty() {
        WirelessScene::classify("Wi-Fi", wired_up)
    } else {
        WirelessScene::classify(&ssid, wired_up)
    }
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

pub fn copy_text(text: &str) -> bool {
    use std::io::Write;
    let Ok(mut child) = Command::new("clip.exe")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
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

pub fn repair(action: &str, adapter_name: Option<&str>) -> Result<String, String> {
    match action {
        "flush_dns" => {
            let status = Command::new("ipconfig")
                .arg("/flushdns")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .creation_flags(CREATE_NO_WINDOW)
                .status()
                .map_err(|_| "无法执行 ipconfig /flushdns")?;
            if status.success() {
                Ok("已刷新系统 DNS 缓存".into())
            } else {
                Err("刷新 DNS 缓存失败".into())
            }
        }
        "renew_dhcp" => {
            let mut cmd = Command::new("ipconfig");
            cmd.arg("/renew");
            if let Some(name) = adapter_name.filter(|s| !s.trim().is_empty()) {
                cmd.arg(name.trim());
            }
            let status = cmd
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .creation_flags(CREATE_NO_WINDOW)
                .status()
                .map_err(|_| "无法执行 DHCP 续约命令")?;
            if status.success() {
                Ok("已重新向校园网 DHCP 续约 IPv4 地址".into())
            } else {
                Err("DHCP 续约未成功，请确认网线已连接且网卡设为自动获取 IP".into())
            }
        }
        "disable_proxy" => {
            let key = wide(r"Software\Microsoft\Windows\CurrentVersion\Internet Settings");
            let name = wide("ProxyEnable");
            let zero: u32 = 0;
            let rc = unsafe {
                RegSetKeyValueW(
                    HKEY_CURRENT_USER,
                    key.as_ptr(),
                    name.as_ptr(),
                    REG_DWORD,
                    (&zero as *const u32).cast(),
                    size_of::<u32>() as u32,
                )
            };
            if rc != 0 {
                return Err("无法修改当前用户的系统代理设置".into());
            }
            let mut _res = 0usize;
            let param = wide("Internet Settings");
            unsafe {
                SendMessageTimeoutW(
                    HWND_BROADCAST,
                    WM_SETTINGCHANGE,
                    0,
                    param.as_ptr() as isize,
                    SMTO_ABORTIFHUNG,
                    1000,
                    &mut _res,
                );
            }
            Ok("已关闭系统代理（保留原代理地址，代理软件重启后可恢复）".into())
        }
        "open_network_settings" => {
            Command::new("cmd")
                .args(["/C", "start", "", "ms-settings:network-ethernet"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .creation_flags(CREATE_NO_WINDOW)
                .spawn()
                .map_err(|_| "无法打开系统以太网设置")?;
            Ok("已打开 Windows 以太网设置".into())
        }
        _ => Err("不支持的修复项".into()),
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

const STARTUP_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

fn startup_name(path: &Path) -> String {
    if path
        .parent()
        .is_some_and(|p| p.join("portable.flag").is_file())
    {
        format!(
            "JLUConnect.Rust.{}",
            short_hash(&path.to_string_lossy().to_lowercase())
        )
    } else {
        "JLUConnect.Rust".to_string()
    }
}

fn owns_startup(path: &Path, value: &str) -> bool {
    value
        .trim()
        .eq_ignore_ascii_case(&format!("\"{}\" --tray", path.display()))
}

pub fn startup_enabled() -> Result<bool, String> {
    let path = std::env::current_exe().map_err(|_| "获取启动路径失败")?;
    Ok(
        reg_read_string(&wide(STARTUP_KEY), &wide(&startup_name(&path)))
            .is_some_and(|value| owns_startup(&path, &value)),
    )
}

pub fn startup(enable: bool) -> Result<(), String> {
    let path = std::env::current_exe().map_err(|_| "获取启动路径失败")?;
    let cmd = wide(&format!("\"{}\" --tray", path.display()));
    let key = wide(STARTUP_KEY);
    let name = wide(&startup_name(&path));
    if !enable {
        if !reg_read_string(&key, &name).is_some_and(|existing| owns_startup(&path, &existing)) {
            return Ok(());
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

fn sockaddr6(addr: Ipv6Addr) -> SOCKADDR_IN6 {
    let mut out = SOCKADDR_IN6 {
        sin6_family: AF_INET6,
        ..Default::default()
    };
    out.sin6_addr.u.Byte = addr.octets();
    out
}

pub(crate) fn v6_on_adapter(target: Ipv6Addr, adapter: &Adapter) -> bool {
    let mut index = 0;
    let addr = sockaddr6(target);
    unsafe {
        GetBestInterfaceEx((&addr as *const SOCKADDR_IN6).cast(), &mut index) == 0
            && index == adapter.index
    }
}

pub(crate) fn transfer_counters(adapter: &Adapter) -> Option<(u64, u64)> {
    let mut row = MIB_IF_ROW2 {
        InterfaceIndex: adapter.index,
        ..Default::default()
    };
    if unsafe { GetIfEntry2(&mut row) } != 0
        || row.OperStatus != 1
        || row.PhysicalAddressLength != 6
        || row.PhysicalAddress[..6] != adapter.mac
    {
        return None;
    }
    Some((row.InOctets, row.OutOctets))
}

pub(crate) fn echo6_from(source: Ipv6Addr, target: Ipv6Addr) -> Option<u32> {
    unsafe {
        let h = Icmp6CreateFile();
        if h.is_null() || h == INVALID_HANDLE_VALUE {
            return None;
        }
        let data = [0x4au8; 32];
        // Synchronous call. Leave space for the reply, payload, errors and IO_STATUS_BLOCK.
        let mut buf = [0u64; 64];
        let n = Icmp6SendEcho2(
            h,
            null_mut(),
            None,
            null(),
            &sockaddr6(source),
            &sockaddr6(target),
            data.as_ptr().cast(),
            data.len() as u16,
            null(),
            buf.as_mut_ptr().cast(),
            size_of::<[u64; 64]>() as u32,
            750,
        );
        IcmpCloseHandle(h);
        if n == 0 {
            return None;
        }
        let reply = &*buf.as_ptr().cast::<ICMPV6_ECHO_REPLY_LH>();
        let address = reply.Address.sin6_addr;
        (reply.Status == 0 && address.map(u16::from_be) == target.segments())
            .then_some(reply.RoundTripTime)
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn startup_only_tracks_the_current_installation() {
        let path = Path::new(r"D:\test dir\jlu-connect.exe");
        assert!(owns_startup(
            path,
            r#""D:\Test Dir\jlu-connect.exe" --tray"#
        ));
        assert!(!owns_startup(
            path,
            r#""E:\test dir\jlu-connect.exe" --tray"#
        ));
        assert!(!owns_startup(
            path,
            r#""D:\test dir\jlu-connect.exe" --demo"#
        ));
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
}
