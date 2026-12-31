//! Unix (macOS / Linux) platform implementation using std + OS utilities (zero extra crates).
use super::{physical, route_category, short_hash, Adapter, SystemProxy, WirelessScene};
use crate::auth::{Failure, Login, CAMPUS, PORT};
use std::{
    fs::{self, OpenOptions},
    io::Write,
    net::{Ipv4Addr, Ipv6Addr},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

pub struct Guard {
    path: PathBuf,
}
impl Drop for Guard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

fn runtime_dir() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .unwrap_or_else(std::env::temp_dir)
}

fn user_tag() -> String {
    let user = std::env::var("USER")
        .or_else(|_| std::env::var("LOGNAME"))
        .unwrap_or_else(|_| "user".into());
    short_hash(&user)
}

pub fn single_instance(suffix: &str) -> Result<Guard, Failure> {
    let clean = suffix.replace(['/', '\\'], "_");
    let path = runtime_dir().join(format!("jlu-connect.{}{clean}.lock", user_tag()));
    let create = || {
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
    };
    let mut file = match create() {
        Ok(f) => f,
        Err(_) => {
            // Clean up stale lock if owning PID is no longer alive.
            let stale = fs::read_to_string(&path)
                .ok()
                .and_then(|s| s.trim().parse::<u32>().ok())
                .is_some_and(|pid| {
                    Command::new("kill")
                        .args(["-0", &pid.to_string()])
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .status()
                        .map(|s| !s.success())
                        .unwrap_or(false)
                });
            if stale {
                let _ = fs::remove_file(&path);
                create().map_err(|_| Failure::OtherClient)?
            } else {
                return Err(Failure::OtherClient);
            }
        }
    };
    let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
    let _ = write!(file, "{}", std::process::id());
    Ok(Guard { path })
}

pub fn legacy_busy() -> bool {
    false
}

pub fn pipe_name(demo: bool) -> Result<String, Failure> {
    let flag = if demo { ".demo" } else { "" };
    let path = runtime_dir().join(format!("jlu-connect.{}{flag}.sock", user_tag()));
    Ok(path.to_string_lossy().into_owned())
}

pub fn process_path(_pid: u32, _check_sid: bool) -> Option<PathBuf> {
    None
}

fn parse_mac(s: &str) -> Option<[u8; 6]> {
    let parts: Vec<&str> = s.trim().split(':').collect();
    if parts.len() != 6 {
        return None;
    }
    let mut out = [0u8; 6];
    for (dst, part) in out.iter_mut().zip(parts) {
        *dst = u8::from_str_radix(part, 16).ok()?;
    }
    (out != [0; 6]).then_some(out)
}

fn route_interface(target: Ipv4Addr) -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        let out = Command::new("ip")
            .args(["-o", "route", "get", &target.to_string()])
            .output()
            .ok()?;
        let txt = String::from_utf8_lossy(&out.stdout);
        let tokens: Vec<&str> = txt.split_whitespace().collect();
        tokens
            .windows(2)
            .find(|w| w[0] == "dev")
            .map(|w| w[1].to_string())
    }
    #[cfg(target_os = "macos")]
    {
        let out = Command::new("route")
            .args(["-n", "get", &target.to_string()])
            .output()
            .ok()?;
        let txt = String::from_utf8_lossy(&out.stdout);
        txt.lines()
            .find_map(|l| l.trim().strip_prefix("interface:").map(|v| v.trim().to_string()))
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = target;
        None
    }
}

pub fn adapters() -> Vec<Adapter> {
    adapters_for(CAMPUS)
}

pub fn adapters_for(target: Ipv4Addr) -> Vec<Adapter> {
    let routed_dev = route_interface(target);
    let has_dns = fs::read_to_string("/etc/resolv.conf")
        .map(|s| s.lines().any(|l| l.trim_start().starts_with("nameserver")))
        .unwrap_or(false);
    let mut result = Vec::new();

    #[cfg(target_os = "linux")]
    {
        if let Ok(entries) = fs::read_dir("/sys/class/net") {
            let mut idx = 1u32;
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                let dir = entry.path();
                if name == "lo" || dir.join("wireless").exists() || !physical(&name, "") {
                    continue;
                }
                let addr_str = fs::read_to_string(dir.join("address")).unwrap_or_default();
                let Some(mac) = parse_mac(&addr_str) else {
                    continue;
                };
                let oper = fs::read_to_string(dir.join("operstate"))
                    .unwrap_or_default()
                    .trim()
                    .to_string();
                let speed = fs::read_to_string(dir.join("speed"))
                    .ok()
                    .and_then(|s| s.trim().parse::<u64>().ok())
                    .unwrap_or(0);
                let rx = fs::read_to_string(dir.join("statistics/rx_bytes"))
                    .ok()
                    .and_then(|s| s.trim().parse::<u64>().ok())
                    .unwrap_or(0);
                let tx = fs::read_to_string(dir.join("statistics/tx_bytes"))
                    .ok()
                    .and_then(|s| s.trim().parse::<u64>().ok())
                    .unwrap_or(0);
                let (ip, ipv6) = linux_ips(&name);
                let routed = routed_dev.as_deref() == Some(name.as_str());
                result.push(Adapter {
                    index: idx,
                    id: name.clone(),
                    name,
                    ip,
                    ipv6,
                    up: oper == "up" || ip.is_some(),
                    routed,
                    gateway: routed,
                    dns: has_dns,
                    speed,
                    mac,
                    rx,
                    tx,
                });
                idx += 1;
            }
        }
    }

    #[cfg(target_os = "macos")]
    {
        if let Ok(out) = Command::new("ifconfig").output() {
            let txt = String::from_utf8_lossy(&out.stdout);
            let mut idx = 1u32;
            let mut cur_name = String::new();
            let mut cur_mac = None;
            let mut cur_ip = None;
            let mut cur_v6 = None;
            let mut cur_up = false;
            let flush = |result: &mut Vec<Adapter>,
                         idx: &mut u32,
                         name: &str,
                         mac: Option<[u8; 6]>,
                         ip: Option<Ipv4Addr>,
                         ipv6: Option<Ipv6Addr>,
                         up: bool| {
                if name.starts_with("en") && physical(name, "") {
                    if let Some(mac) = mac {
                        let routed = routed_dev.as_deref() == Some(name);
                        result.push(Adapter {
                            index: *idx,
                            id: name.to_string(),
                            name: name.to_string(),
                            ip,
                            ipv6,
                            up,
                            routed,
                            gateway: routed,
                            dns: has_dns,
                            speed: if up { 1000 } else { 0 },
                            mac,
                            rx: 0,
                            tx: 0,
                        });
                        *idx += 1;
                    }
                }
            };
            for line in txt.lines() {
                if !line.starts_with('\t') && !line.starts_with(' ') && line.contains(':') {
                    if !cur_name.is_empty() {
                        flush(&mut result, &mut idx, &cur_name, cur_mac, cur_ip, cur_v6, cur_up);
                    }
                    cur_name = line.split(':').next().unwrap_or("").trim().to_string();
                    cur_mac = None;
                    cur_ip = None;
                    cur_v6 = None;
                    cur_up = false;
                } else {
                    let t = line.trim();
                    if let Some(rest) = t.strip_prefix("ether ") {
                        cur_mac = parse_mac(rest.split_whitespace().next().unwrap_or(""));
                    } else if let Some(rest) = t.strip_prefix("inet ") {
                        if let Ok(v) = rest.split_whitespace().next().unwrap_or("").parse::<Ipv4Addr>() {
                            if !v.is_loopback() && !v.is_link_local() {
                                cur_ip = Some(v);
                            }
                        }
                    } else if let Some(rest) = t.strip_prefix("inet6 ") {
                        let raw = rest.split_whitespace().next().unwrap_or("").split('%').next().unwrap_or("");
                        if let Ok(v) = raw.parse::<Ipv6Addr>() {
                            let seg0 = v.segments()[0];
                            if !v.is_loopback() && !v.is_multicast() && (seg0 & 0xffc0) != 0xfe80 {
                                cur_v6 = Some(v);
                            }
                        }
                    } else if t == "status: active" {
                        cur_up = true;
                    }
                }
            }
            if !cur_name.is_empty() {
                flush(&mut result, &mut idx, &cur_name, cur_mac, cur_ip, cur_v6, cur_up);
            }
        }
    }

    result.sort_by_key(|a| (!a.ready(), !a.up, a.id.clone()));
    result
}

#[cfg(target_os = "linux")]
fn linux_ips(dev: &str) -> (Option<Ipv4Addr>, Option<Ipv6Addr>) {
    let mut ip = None;
    let mut ipv6 = None;
    if let Ok(out) = Command::new("ip").args(["-o", "addr", "show", "dev", dev]).output() {
        let txt = String::from_utf8_lossy(&out.stdout);
        for line in txt.lines() {
            let parts: Vec<&str> = line.split_whitespace().collect();
            for w in parts.windows(2) {
                if w[0] == "inet" && ip.is_none() {
                    if let Ok(v) = w[1].split('/').next().unwrap_or("").parse::<Ipv4Addr>() {
                        if !v.is_loopback() && !v.is_link_local() {
                            ip = Some(v);
                        }
                    }
                } else if w[0] == "inet6" && ipv6.is_none() {
                    if let Ok(v) = w[1].split('/').next().unwrap_or("").parse::<Ipv6Addr>() {
                        let seg0 = v.segments()[0];
                        if !v.is_loopback() && !v.is_multicast() && (seg0 & 0xffc0) != 0xfe80 && (seg0 & 0xfe00) != 0xfc00 {
                            ipv6 = Some(v);
                        }
                    }
                }
            }
        }
    }
    (ip, ipv6)
}

pub fn detect_wireless_scene(wired_up: bool) -> WirelessScene {
    #[cfg(target_os = "linux")]
    {
        if let Ok(out) = Command::new("iwgetid").arg("-r").output() {
            if out.status.success() {
                let ssid = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !ssid.is_empty() {
                    return WirelessScene::classify(&ssid, wired_up);
                }
            }
        }
        WirelessScene::none()
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(out) = Command::new("networksetup")
            .args(["-getairportnetwork", "en0"])
            .output()
        {
            if out.status.success() {
                let txt = String::from_utf8_lossy(&out.stdout);
                if let Some((_, ssid)) = txt.split_once(':') {
                    let ssid = ssid.trim();
                    if !ssid.is_empty() && !txt.contains("not associated") {
                        return WirelessScene::classify(ssid, wired_up);
                    }
                }
            }
        }
        WirelessScene::none()
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = wired_up;
        WirelessScene::none()
    }
}

pub fn port_owner(ip: Option<Ipv4Addr>) -> Result<Option<String>, Failure> {
    port_owner_on(ip, PORT)
}
pub fn port_owner_on(_ip: Option<Ipv4Addr>, _port: u16) -> Result<Option<String>, Failure> {
    Ok(None)
}

pub struct Vault(PathBuf);
impl Vault {
    pub fn new(dir: &Path) -> Self {
        Self(dir.join(".cred-default"))
    }
    pub fn for_account(dir: &Path, account_id: &str) -> Self {
        let safe: String = account_id
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
            .collect();
        Self(dir.join(format!(".cred-{safe}")))
    }
    pub fn save(&self, login: &Login) -> Result<(), Failure> {
        if let Some(parent) = self.0.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let payload = serde_json::json!({
            "user": login.user,
            "password": login.password.as_str(),
        })
        .to_string();
        fs::write(&self.0, payload).map_err(|_| Failure::CredentialStore)?;
        let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o600));
        Ok(())
    }
    pub fn read(&self) -> Result<Login, Failure> {
        let raw = fs::read_to_string(&self.0).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                Failure::MissingCredential
            } else {
                Failure::CredentialStore
            }
        })?;
        let val: serde_json::Value =
            serde_json::from_str(&raw).map_err(|_| Failure::CredentialStore)?;
        let user = val["user"].as_str().ok_or(Failure::CredentialStore)?;
        let pass = val["password"].as_str().ok_or(Failure::CredentialStore)?;
        Login::new(user.to_string(), pass.to_string())
    }
    pub fn forget(&self) -> Result<(), Failure> {
        match fs::remove_file(&self.0) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(_) => Err(Failure::CredentialStore),
        }
    }
}

pub fn copy_text(text: &str) -> bool {
    #[cfg(target_os = "macos")]
    let bin = ("pbcopy", &[][..]);
    #[cfg(not(target_os = "macos"))]
    let bin = ("wl-copy", &[][..]);
    let Ok(mut child) = Command::new(bin.0)
        .args(bin.1)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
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
    let server = std::env::var("HTTPS_PROXY")
        .or_else(|_| std::env::var("https_proxy"))
        .or_else(|_| std::env::var("HTTP_PROXY"))
        .or_else(|_| std::env::var("http_proxy"))
        .or_else(|_| std::env::var("ALL_PROXY"))
        .unwrap_or_default();
    SystemProxy {
        enabled: !server.trim().is_empty(),
        server,
        pac_url: String::new(),
    }
}

pub fn repair(action: &str, _adapter_name: Option<&str>) -> Result<String, String> {
    match action {
        "flush_dns" => {
            #[cfg(target_os = "macos")]
            let status = Command::new("dscacheutil").arg("-flushcache").status();
            #[cfg(not(target_os = "macos"))]
            let status = Command::new("resolvectl").arg("flush-caches").status();
            if status.is_ok_and(|s| s.success()) {
                Ok("已刷新系统 DNS 缓存".into())
            } else {
                Err("刷新 DNS 缓存失败，可能需要系统网络服务权限".into())
            }
        }
        "renew_dhcp" => Err("Linux/macOS 请通过 NetworkManager 或系统网络偏好设置续约 DHCP".into()),
        "disable_proxy" => Err("Linux/macOS 请在系统网络设置或终端环境变量中调整代理".into()),
        "open_network_settings" => {
            #[cfg(target_os = "macos")]
            let _ = Command::new("open")
                .arg("x-apple.systempreferences:com.apple.Network-Settings.extension")
                .spawn();
            #[cfg(not(target_os = "macos"))]
            let _ = Command::new("nm-connection-editor").spawn();
            Ok("已尝试打开系统网络设置".into())
        }
        _ => Err("不支持的修复项".into()),
    }
}

pub fn migrate_startup_path() -> Result<(), String> {
    Ok(())
}

pub fn startup(enable: bool) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|_| "获取启动路径失败")?;
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or("无法定位用户目录")?;
    #[cfg(target_os = "macos")]
    {
        let plist = home
            .join("Library")
            .join("LaunchAgents")
            .join("cn.jluconnect.desktop.plist");
        if !enable {
            let _ = fs::remove_file(plist);
            return Ok(());
        }
        let _ = fs::create_dir_all(plist.parent().unwrap());
        let body = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\"><dict><key>Label</key><string>cn.jluconnect.desktop</string><key>ProgramArguments</key><array><string>{}</string><string>--tray</string></array><key>RunAtLoad</key><true/></dict></plist>\n",
            exe.display()
        );
        fs::write(plist, body).map_err(|_| "无法写入 macOS 启动项")
    }
    #[cfg(not(target_os = "macos"))]
    {
        let file = home
            .join(".config")
            .join("autostart")
            .join("jlu-connect.desktop");
        if !enable {
            let _ = fs::remove_file(file);
            return Ok(());
        }
        let _ = fs::create_dir_all(file.parent().unwrap());
        let body = format!(
            "[Desktop Entry]\nType=Application\nName=JLU Connect\nExec=\"{}\" --tray\nX-GNOME-Autostart-enabled=true\n",
            exe.display()
        );
        fs::write(file, body).map_err(|_| "无法写入 Linux 自启动配置")
    }
}

pub fn route_to(target: Ipv4Addr, selected_index: u32) -> &'static str {
    let Some(dev) = route_interface(target) else {
        return "unknown";
    };
    if adapters_for(target)
        .iter()
        .any(|a| a.index == selected_index && a.id == dev)
    {
        "wired"
    } else {
        route_category(&dev)
    }
}

pub(crate) fn echo_from(_source: Ipv4Addr, target: Ipv4Addr) -> Option<u32> {
    let out = Command::new("ping")
        .args(["-c", "1", "-W", "1", &target.to_string()])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let txt = String::from_utf8_lossy(&out.stdout);
    let idx = txt.find("time=")?;
    let rest = &txt[idx + 5..];
    let num: String = rest
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    num.parse::<f64>().ok().map(|v| v.round().max(0.0) as u32)
}
