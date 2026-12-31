//! Port of the project's JluDrcomPacketCodec and JluDrcomAuthProvider.
//! Only the configured physical interface and fixed campus endpoint are used in production.
use md5::{Digest, Md5};
use serde::Serialize;
use std::{io, net::Ipv4Addr, time::Duration};
use tokio::{net::UdpSocket, time::timeout};
use zeroize::{Zeroize, Zeroizing};

pub const CAMPUS: Ipv4Addr = Ipv4Addr::new(10, 100, 61, 3);
pub const PORT: u16 = 61440;
pub const PERIOD: Duration = Duration::from_secs(20);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Failure {
    WrongPassword,
    Arrears,
    IpMismatch,
    AlreadyOnline,
    MacMismatch,
    ClientVersion,
    DhcpRequired,
    PortOccupied,
    KickedByOtherDevice,
    NetworkTimeout,
    HeartbeatTimeout,
    NetworkUnavailable,
    ServerBusy,
    ServerRejected,
    MissingCredential,
    OtherClient,
    AdapterMissing,
    CredentialStore,
    Storage,
}
impl Failure {
    pub fn message(self) -> &'static str {
        use Failure::*;
        match self {
            WrongPassword => "账号或密码不正确，请重新填写",
            Arrears => "账户欠费或停用，请在校方营业厅核对",
            IpMismatch => "当前 IP 与账号绑定不符 (DRCOM_0x07)，请检查网卡或营业厅绑定",
            AlreadyOnline => "该 IP 或账号已在其他会话在线 (DRCOM_0x08)",
            MacMismatch => "网卡与登记信息不符，请核对有线绑定",
            ClientVersion => "服务端要求更新客户端版本 (DRCOM_0x15)",
            DhcpRequired => "请将有线网卡 IPv4 设为自动获取 DHCP (DRCOM_0x17)",
            PortOccupied => "认证端口已占用，请在诊断页查看占用程序",
            KickedByOtherDevice => "其他设备已登录或在线数已达上限，已暂停重连",
            NetworkTimeout => "认证服务器未响应，请确认已接入吉大有线网",
            HeartbeatTimeout => "连续三轮心跳超时",
            NetworkUnavailable => "等待有线网卡取得地址与校园网路由",
            ServerBusy => "认证服务器繁忙",
            ServerRejected => "服务器未接受请求，请检查校园网设置",
            MissingCredential => "请填写校园网账号与密码",
            OtherClient => "旧版吉连仍在运行，已阻止重复认证。请先从旧版托盘退出",
            AdapterMissing => "请选择可用的物理有线网卡",
            #[cfg(windows)]
            CredentialStore => "无法访问 Windows 凭据管理器",
            #[cfg(unix)]
            CredentialStore => "无法访问系统密钥库，请解锁后重试或使用临时登录",
            Storage => "无法写入本地配置",
        }
    }
    pub fn transient(self) -> bool {
        matches!(
            self,
            Self::NetworkTimeout
                | Self::HeartbeatTimeout
                | Self::ServerBusy
                | Self::NetworkUnavailable
        )
    }
    fn from_reply(code: u8) -> Self {
        match code {
            1 | 0x14 => Self::KickedByOtherDevice,
            2 => Self::ServerBusy,
            3 => Self::WrongPassword,
            4 | 5 => Self::Arrears,
            0x07 => Self::IpMismatch,
            0x08 => Self::AlreadyOnline,
            0x0b | 0x16 => Self::MacMismatch,
            0x15 => Self::ClientVersion,
            0x17 => Self::DhcpRequired,
            _ => Self::ServerRejected,
        }
    }
}

pub struct Login {
    pub user: String,
    pub password: Zeroizing<String>,
}
impl Login {
    pub fn new(user: String, pass: String) -> Result<Self, Failure> {
        let password = Zeroizing::new(pass);
        let name = user.trim();
        if name.is_empty()
            || name.len() > 36
            || password.is_empty()
            || password.len() > 512
            || name.chars().any(char::is_control)
            || password.contains('\0')
        {
            return Err(Failure::MissingCredential);
        }
        Ok(Self {
            user: name.to_owned(),
            password,
        })
    }
}
fn random() -> [u8; 2] {
    let mut b = [0; 2];
    let _ = getrandom::fill(&mut b);
    b.map(|v| v % 254 + 1)
}
fn hash(parts: &[&[u8]]) -> [u8; 16] {
    // The legacy wire format specifies MD5. This is not the credential store.
    let mut md = Md5::new();
    for bytes in parts {
        md.update(bytes);
    }
    md.finalize().into()
}
fn header(pkt: &mut [u8], op: u8, login: &Login, salt: &[u8], mac: [u8; 6]) -> [u8; 16] {
    let user = login.user.as_bytes();
    pkt[..4].copy_from_slice(&[op, 1, 0, (user.len() + 20) as u8]);
    let digest = hash(&[&pkt[..2], salt, login.password.as_bytes()]);
    pkt[4..20].copy_from_slice(&digest);
    pkt[20..20 + user.len()].copy_from_slice(user);
    pkt[56..58].copy_from_slice(&[0x20, 5]);
    for i in 0..6 {
        pkt[58 + i] = digest[i] ^ mac[i];
    }
    digest
}
fn login_packet(
    login: &Login,
    salt: &[u8],
    ip: [u8; 4],
    mac: [u8; 6],
    host: &str,
    nonce: [u8; 2],
) -> (Zeroizing<Vec<u8>>, [u8; 16]) {
    let pwd = login.password.as_bytes();
    let n = pwd.len().min(16);
    let size = 330 + n.next_multiple_of(4);
    let mut p = Zeroizing::new(vec![0u8; size]);
    let digest = header(&mut p, 3, login, salt, mac);
    p[64..80].copy_from_slice(&hash(&[&[1], pwd, salt, &[0; 4]]));
    p[80] = 1;
    p[81..85].copy_from_slice(&ip);
    let check = hash(&[&p[..97], &[0x14, 0, 7, 11]]);
    p[97..105].copy_from_slice(&check[..8]);
    p[105] = 1;
    for (out, c) in p[110..142].iter_mut().zip(host.chars()) {
        *out = if c.is_ascii() { c as u8 } else { b'?' };
    }
    p[142..146].fill(10);
    p[162] = 0x94;
    p[166] = 6;
    p[170] = 2;
    p[174] = 0xf0;
    p[175] = 0x23;
    p[178] = 2;
    p[182..191].copy_from_slice(b"DrCOM\0\xcf\x07\x6a");
    p[246..286].copy_from_slice(b"1c210c99585fd22ad03d35c956911aeec1eb449b");
    p[310] = 0x6a;
    p[313] = n as u8;
    for i in 0..n {
        p[314 + i] = (digest[i] ^ pwd[i]).rotate_left(3);
    }
    let pos = 316 + n;
    p[pos - 2..pos].copy_from_slice(&[2, 12]);
    p[pos..pos + 6].copy_from_slice(&[1, 38, 7, 17, 0, 0]);
    p[pos + 6..pos + 12].copy_from_slice(&mac);
    let mut sum = 1234u32;
    for chunk in p[..pos + 12].chunks(4) {
        let mut word = [0u8; 4];
        word[..chunk.len()].copy_from_slice(chunk);
        sum ^= u32::from_le_bytes(word);
    }
    p[pos..pos + 4].copy_from_slice(&sum.wrapping_mul(1968).to_le_bytes());
    p[pos + 4..pos + 6].fill(0);
    p[size - 2..].copy_from_slice(&nonce);
    (p, digest)
}
fn keep40(seq: u8, ver: [u8; 2], tail: [u8; 4], ip: Option<[u8; 4]>, nonce: [u8; 2]) -> [u8; 40] {
    let mut p = [0; 40];
    p[..10].copy_from_slice(&[
        7,
        seq,
        40,
        0,
        11,
        if ip.is_some() { 3 } else { 1 },
        ver[0],
        ver[1],
        nonce[0],
        nonce[1],
    ]);
    p[16..20].copy_from_slice(&tail);
    if let Some(addr) = ip {
        p[24..28].copy_from_slice(&addr);
        let sum = p.chunks_exact(2).fold(0u32, |acc, c| {
            acc ^ (u16::from_le_bytes([c[0], c[1]]) as u32)
        });
        p[24..28].copy_from_slice(&sum.wrapping_mul(711).to_le_bytes());
        p[28..32].copy_from_slice(&addr);
    }
    p
}

async fn exchange_rtt(
    socket: &UdpSocket,
    packet: &[u8],
    kind: u8,
    attempts: usize,
    ms: u64,
) -> Result<(Vec<u8>, f64), Failure> {
    for _ in 0..attempts {
        let sent_at = tokio::time::Instant::now();
        socket
            .send(packet)
            .await
            .map_err(|_| Failure::NetworkUnavailable)?;
        let response = timeout(Duration::from_millis(ms), async {
            let mut buf = [0u8; 2048];
            loop {
                let n = socket
                    .recv(&mut buf)
                    .await
                    .map_err(|_| Failure::NetworkTimeout)?;
                if n == 0 {
                    continue;
                }
                if buf[0] == 5 {
                    let code = *buf[..n].get(4).unwrap_or(&255);
                    let failure = Failure::from_reply(code);
                    crate::log::warn(
                        "auth",
                        &format!("服务端拒绝/下线: code=DRCOM_0x{code:02x} -> {failure:?}"),
                    );
                    return Err(failure);
                }
                if buf[0] == kind {
                    let rtt = sent_at.elapsed().as_secs_f64() * 1000.0;
                    return Ok((buf[..n].to_vec(), rtt));
                }
            }
        })
        .await;
        match response {
            Ok(Ok(data)) => return Ok(data),
            Ok(Err(e)) => return Err(e),
            Err(_) => continue,
        }
    }
    Err(Failure::NetworkTimeout)
}
async fn exchange(
    socket: &UdpSocket,
    packet: &[u8],
    kind: u8,
    attempts: usize,
    ms: u64,
) -> Result<Vec<u8>, Failure> {
    exchange_rtt(socket, packet, kind, attempts, ms)
        .await
        .map(|(data, _)| data)
}
async fn challenge(socket: &UdpSocket, seq: u8, ms: u64) -> Result<Vec<u8>, Failure> {
    let r = random();
    let mut p = [0; 20];
    p[..5].copy_from_slice(&[1, seq, r[0], r[1], 0x6a]);
    let data = exchange(socket, &p, 2, 1, ms).await?;
    if data.len() < 8 {
        return Err(Failure::ServerRejected);
    }
    Ok(data)
}

pub struct Session {
    socket: UdpSocket,
    mac: [u8; 6],
    ip: [u8; 4],
    digest: [u8; 16],
    ticket: [u8; 16],
    tail: [u8; 4],
    version: [u8; 2],
    seq: u8,
    cycle: u64,
    challenge_seq: u8,
}
impl Drop for Session {
    fn drop(&mut self) {
        self.digest.zeroize();
        self.ticket.zeroize();
        self.tail.zeroize();
    }
}
impl Session {
    pub async fn connect_to(
        login: &Login,
        local: Ipv4Addr,
        mac: [u8; 6],
        server_ip: Ipv4Addr,
        server_port: u16,
    ) -> Result<Self, Failure> {
        let socket = UdpSocket::bind((local, server_port))
            .await
            .map_err(|e| match e.kind() {
                io::ErrorKind::AddrInUse | io::ErrorKind::PermissionDenied => Failure::PortOccupied,
                _ => Failure::NetworkUnavailable,
            })?;
        socket
            .connect((server_ip, server_port))
            .await
            .map_err(|_| Failure::NetworkUnavailable)?;
        Self::start(socket, login, local, mac).await
    }
    pub async fn connect(login: &Login, local: Ipv4Addr, mac: [u8; 6]) -> Result<Self, Failure> {
        Self::connect_to(login, local, mac, CAMPUS, PORT).await
    }
    async fn start(
        socket: UdpSocket,
        login: &Login,
        local: Ipv4Addr,
        mac: [u8; 6],
    ) -> Result<Self, Failure> {
        let mut seq = 4;
        let c = loop {
            match challenge(&socket, seq, 2000).await {
                Ok(c) => break c,
                Err(Failure::NetworkTimeout) if seq < 6 => seq += 1,
                Err(e) => return Err(e),
            }
        };
        let mut ip = local.octets();
        if c.len() >= 24 && c[20..24] != [0; 4] {
            ip.copy_from_slice(&c[20..24]);
        }
        let host = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "JLU-PC".into());
        let (packet, digest) = login_packet(login, &c[4..8], ip, mac, &host, random());
        let resp = exchange(&socket, &packet, 4, 2, 2000).await?;
        let mut ticket = [0; 16];
        ticket.copy_from_slice(resp.get(23..39).ok_or(Failure::ServerRejected)?);
        Ok(Self {
            socket,
            mac,
            ip,
            digest,
            ticket,
            tail: [0; 4],
            version: [0xdc, 2],
            seq: 0,
            cycle: 0,
            challenge_seq: seq + 1,
        })
    }
    pub async fn heartbeat(&mut self) -> Result<f64, Failure> {
        let mut p = Zeroizing::new([0u8; 38]);
        p[0] = 0xff;
        p[1..17].copy_from_slice(&self.digest);
        p[20..36].copy_from_slice(&self.ticket);
        p[36..38].copy_from_slice(&random());
        let (data, rtt_ms) = exchange_rtt(&self.socket, &p[..], 7, 3, 2000).await?;
        if data.len() >= 30 && data[28..30] != [0, 0] {
            self.version.copy_from_slice(&data[28..30]);
        }
        for step in (if self.cycle % 10 == 0 { 0 } else { 1 })..3 {
            let packet = if step == 0 {
                keep40(self.seq, [15, 39], [0; 4], None, random())
            } else {
                keep40(
                    self.seq,
                    self.version,
                    self.tail,
                    (step == 2).then_some(self.ip),
                    random(),
                )
            };
            self.seq = self.seq.wrapping_add(1);
            let data = exchange(&self.socket, &packet, 7, 3, 2000).await?;
            if step == 0 {
                if data.len() >= 8 && data[6..8] != [0, 0] {
                    self.version.copy_from_slice(&data[6..8]);
                }
            } else if data.len() >= 20 {
                self.tail.copy_from_slice(&data[16..20]);
            }
        }
        self.cycle = self.cycle.wrapping_add(1);
        Ok(rtt_ms)
    }
    pub async fn wait_for_rejection(&self) -> Failure {
        let mut b = [0; 2048];
        loop {
            match self.socket.recv(&mut b).await {
                Ok(n) if n >= 5 && b[0] == 5 => {
                    let code = b[4];
                    let failure = Failure::from_reply(code);
                    crate::log::warn(
                        "auth",
                        &format!("服务端拒绝/下线: code=DRCOM_0x{code:02x} -> {failure:?}"),
                    );
                    return failure;
                }
                Err(_) => return Failure::NetworkUnavailable,
                _ => continue,
            }
        }
    }
    pub async fn logout(self, login: &Login) {
        if let Ok(c) = challenge(&self.socket, self.challenge_seq, 400).await {
            let mut pkt = Zeroizing::new([0u8; 80]);
            header(&mut pkt[..], 6, login, &c[4..8], self.mac);
            pkt[64..].copy_from_slice(&self.ticket);
            let _ = exchange(&self.socket, &pkt[..], 4, 1, 500).await;
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GatewayUsage {
    pub used_minutes: u64,
    pub used_flow_kb: u64,
    pub gateway_balance_cents: Option<i64>,
    pub fetched_at: i64,
}

fn extract_js_digits(html: &str, key: &str) -> Option<u64> {
    let bytes = html.as_bytes();
    let kbytes = key.as_bytes();
    let mut start = 0;
    while let Some(pos) = html[start..].find(key) {
        let abs = start + pos;
        let prev_ok = abs == 0 || !bytes[abs - 1].is_ascii_alphanumeric() && bytes[abs - 1] != b'_';
        let after = abs + kbytes.len();
        if prev_ok && after < bytes.len() && bytes[after] == b'=' {
            let mut idx = after + 1;
            while idx < bytes.len() && (bytes[idx] == b' ' || bytes[idx] == b'\t') {
                idx += 1;
            }
            if idx < bytes.len() && (bytes[idx] == b'\'' || bytes[idx] == b'"') {
                idx += 1;
            }
            while idx < bytes.len() && bytes[idx] == b' ' {
                idx += 1;
            }
            let digit_start = idx;
            while idx < bytes.len() && bytes[idx].is_ascii_digit() {
                idx += 1;
            }
            if idx > digit_start {
                if let Ok(val) = html[digit_start..idx].parse::<u64>() {
                    return Some(val);
                }
            }
        }
        start = abs + kbytes.len();
    }
    None
}

pub fn parse_gateway_html(html: &str, fetched_at: i64) -> Option<GatewayUsage> {
    let used_minutes = extract_js_digits(html, "time")?;
    let used_flow_kb = extract_js_digits(html, "flow")?;
    let fsele = extract_js_digits(html, "fsele").unwrap_or(0);
    let fee = extract_js_digits(html, "fee");
    let gateway_balance_cents = if fsele == 1 {
        fee.map(|v| (v / 100) as i64)
    } else {
        None
    };
    Some(GatewayUsage {
        used_minutes,
        used_flow_kb,
        gateway_balance_cents,
        fetched_at,
    })
}

pub async fn fetch_gateway_usage(server_ip: Ipv4Addr, source: Ipv4Addr) -> Option<GatewayUsage> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let res = timeout(Duration::from_millis(2500), async {
        let socket = tokio::net::TcpSocket::new_v4().ok()?;
        socket.bind((source, 0).into()).ok()?;
        let mut stream = socket.connect((server_ip, 80).into()).await.ok()?;
        let req = format!("GET / HTTP/1.0\r\nHost: {server_ip}\r\nConnection: close\r\n\r\n");
        stream.write_all(req.as_bytes()).await.ok()?;
        let mut buf = Vec::with_capacity(8192);
        let mut chunk = [0u8; 4096];
        while buf.len() < 65536 {
            let n = stream.read(&mut chunk).await.ok()?;
            if n == 0 {
                break;
            }
            let take = n.min(65536 - buf.len());
            buf.extend_from_slice(&chunk[..take]);
        }
        let html = String::from_utf8_lossy(&buf);
        parse_gateway_html(&html, chrono::Utc::now().timestamp())
    })
    .await;
    res.ok().flatten()
}

#[cfg(test)]
#[path = "auth_tests.rs"]
mod tests;
