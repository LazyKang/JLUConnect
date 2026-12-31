use chrono::{Datelike, Days, Local, NaiveDate, Utc};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    net::Ipv4Addr,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Preferences {
    pub adapter_id: String,
    pub auto_login: bool,
    pub retry: bool,
    pub wake: bool,
    pub start_at_login: bool,
    pub theme: String,
    pub accent: String,
    pub compact: bool,
    pub tray_speed: bool,
    pub reminder: String,
    pub quiet: bool,
    pub hotkey: bool,
    pub quota_gb: u32,
    pub server_ip: String,
    pub server_port: u16,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            adapter_id: String::new(),
            auto_login: false,
            retry: true,
            wake: true,
            start_at_login: false,
            theme: "system".into(),
            accent: "blue".into(),
            compact: false,
            tray_speed: true,
            reminder: String::new(),
            quiet: true,
            hotkey: false,
            quota_gb: 0,
            server_ip: String::new(),
            server_port: crate::auth::PORT,
        }
    }
}
impl Preferences {
    pub fn validate(&self) -> Result<(), String> {
        if !matches!(self.theme.as_str(), "system" | "light" | "dark")
            || !matches!(self.accent.as_str(), "blue" | "teal" | "violet")
            || self.adapter_id.len() > 160
            || self.quota_gb > 10_000
            || self.server_port == 0
            || (!self.server_ip.is_empty() && self.server_ip.parse::<Ipv4Addr>().is_err())
            || (!self.reminder.is_empty()
                && chrono::NaiveDate::parse_from_str(&self.reminder, "%Y-%m-%d").is_err())
        {
            return Err("请检查设置、提醒日期或认证服务器地址".into());
        }
        Ok(())
    }
    pub fn resolved_server(&self) -> (Ipv4Addr, u16) {
        let ip = self
            .server_ip
            .parse::<Ipv4Addr>()
            .unwrap_or(crate::auth::CAMPUS);
        let port = if self.server_port == 0 {
            crate::auth::PORT
        } else {
            self.server_port
        };
        (ip, port)
    }
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct SavedAccount {
    pub id: String,
    pub hint: String,
    pub label: String,
}
pub fn account_id(name: &str) -> String {
    Sha256::digest(name.trim().to_lowercase().as_bytes())[..6]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct BillingProfile {
    pub source: String,
    pub synced_at: i64,
    pub synced_balance_cents: Option<i64>,
    pub synced_date: String,
    pub registered_mac: String,
}

#[derive(Clone, Debug, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BillingView {
    pub source: &'static str,
    pub synced_at: i64,
    pub stale: bool,
    pub gateway_stale: bool,
    pub synced_balance_cents: Option<i64>,
    pub synced_date: String,
    pub estimated_balance_cents: Option<i64>,
    pub paid_through: String,
    pub remaining_months: u32,
    pub alert: String,
    pub registered_mac: String,
    pub current_mac: String,
    pub mac_mismatch: bool,
}

#[derive(Clone, Debug, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ParsedPortalInfo {
    pub balance_cents: Option<i64>,
    pub registered_mac: Option<String>,
}

pub fn format_mac(mac: [u8; 6]) -> String {
    if mac == [0; 6] {
        return String::new();
    }
    format!(
        "{:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}",
        mac[0], mac[1], mac[2], mac[3], mac[4], mac[5]
    )
}

pub fn normalize_mac(raw: &str) -> Option<String> {
    let hex: String = raw
        .chars()
        .filter(|c| c.is_ascii_hexdigit())
        .map(|c| c.to_ascii_uppercase())
        .collect();
    if hex.len() != 12 || hex == "000000000000" {
        return None;
    }
    Some(format!(
        "{}:{}:{}:{}:{}:{}",
        &hex[0..2],
        &hex[2..4],
        &hex[4..6],
        &hex[6..8],
        &hex[8..10],
        &hex[10..12]
    ))
}

fn next_ym(y: i32, m: u32) -> (i32, u32) {
    if m == 12 {
        (y + 1, 1)
    } else {
        (y, m + 1)
    }
}

fn is_free_month(m: u32) -> bool {
    m == 2 || m == 7
}

pub fn estimate_billing(
    profile: &BillingProfile,
    gateway_balance_cents: Option<i64>,
    current_mac: [u8; 6],
    today: NaiveDate,
) -> BillingView {
    const MONTHLY_CENTS: i64 = 2000;
    let estimated = if gateway_balance_cents.is_some() {
        gateway_balance_cents
    } else if let Some(base) = profile.synced_balance_cents {
        let mut bal = base;
        if let Ok(synced) = NaiveDate::parse_from_str(&profile.synced_date, "%Y-%m-%d") {
            let (mut y, mut m) = (synced.year(), synced.month());
            let (ty, tm) = (today.year(), today.month());
            let mut steps = 0;
            while (y, m) < (ty, tm) && steps < 240 {
                let (ny, nm) = next_ym(y, m);
                y = ny;
                m = nm;
                if !is_free_month(m) {
                    bal = bal.saturating_sub(MONTHLY_CENTS);
                }
                steps += 1;
            }
        }
        Some(bal)
    } else {
        None
    };

    let (paid_through, remaining_months, alert) = match estimated {
        None => (String::new(), 0, "none".to_string()),
        Some(est) if est < 0 => (String::new(), 0, "arrears".to_string()),
        Some(est) => {
            let (mut cy, mut cm) = (today.year(), today.month());
            let mut rem = est;
            let mut covered = 0u32;
            for _ in 0..120 {
                let (ny, nm) = next_ym(cy, cm);
                if is_free_month(nm) {
                    cy = ny;
                    cm = nm;
                    covered += 1;
                    continue;
                }
                if rem >= MONTHLY_CENTS {
                    rem -= MONTHLY_CENTS;
                    cy = ny;
                    cm = nm;
                    covered += 1;
                } else {
                    break;
                }
            }
            let level = if est == 0 {
                "zero"
            } else if est <= MONTHLY_CENTS {
                "low"
            } else {
                "none"
            };
            (format!("{cy:04}-{cm:02}"), covered, level.to_string())
        }
    };

    let current_mac_str = format_mac(current_mac);
    let mac_mismatch = !profile.registered_mac.is_empty()
        && !current_mac_str.is_empty()
        && !profile
            .registered_mac
            .eq_ignore_ascii_case(&current_mac_str);

    let source = if gateway_balance_cents.is_some() {
        "gateway"
    } else if profile.synced_balance_cents.is_none() {
        "none"
    } else {
        match profile.source.as_str() {
            "portal" => "portal",
            "manual" => "manual",
            _ => "legacy",
        }
    };
    let stale = !matches!(source, "gateway" | "none")
        && NaiveDate::parse_from_str(&profile.synced_date, "%Y-%m-%d")
            .map_or(true, |d| !(0..=30).contains(&(today - d).num_days()));
    BillingView {
        source,
        synced_at: profile.synced_at,
        stale,
        gateway_stale: false,
        synced_balance_cents: profile.synced_balance_cents,
        synced_date: profile.synced_date.clone(),
        estimated_balance_cents: estimated,
        paid_through,
        remaining_months,
        alert,
        registered_mac: profile.registered_mac.clone(),
        current_mac: current_mac_str,
        mac_mismatch,
    }
}

fn parse_signed_amount_after(s: &str) -> Option<i64> {
    let mut rest = s;
    loop {
        let trimmed = rest.trim_start();
        if let Some(next) = trimmed
            .strip_prefix(':')
            .or_else(|| trimmed.strip_prefix('：'))
            .or_else(|| trimmed.strip_prefix('¥'))
            .or_else(|| trimmed.strip_prefix('￥'))
            .or_else(|| trimmed.strip_prefix("RMB"))
            .or_else(|| trimmed.strip_prefix("rmb"))
            .or_else(|| trimmed.strip_prefix("人民币"))
            .or_else(|| trimmed.strip_prefix('\t'))
        {
            rest = next;
            continue;
        }
        rest = trimmed;
        break;
    }
    let bytes = rest.as_bytes();
    if bytes.is_empty() {
        return None;
    }
    let mut end = 0;
    if bytes[0] == b'-' || bytes[0] == b'+' {
        end = 1;
    }
    let digits_start = end;
    let mut dot_seen = false;
    while end < bytes.len() {
        let b = bytes[end];
        if b.is_ascii_digit() {
            end += 1;
        } else if b == b'.' && !dot_seen {
            dot_seen = true;
            end += 1;
        } else {
            break;
        }
    }
    if end == digits_start {
        return None;
    }
    let val = rest[..end].parse::<f64>().ok()?;
    let cents = (val * 100.0).round() as i64;
    if (-100_000..=10_000_000).contains(&cents) {
        Some(cents)
    } else {
        None
    }
}

fn find_delimited_mac(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    if bytes.len() < 17 {
        return None;
    }
    for i in 0..=bytes.len() - 17 {
        let sep = bytes[i + 2];
        if sep != b':' && sep != b'-' {
            continue;
        }
        let chunk = &bytes[i..i + 17];
        let mut ok = true;
        for group in 0..6 {
            let base = group * 3;
            if !chunk[base].is_ascii_hexdigit() || !chunk[base + 1].is_ascii_hexdigit() {
                ok = false;
                break;
            }
            if group < 5 && chunk[base + 2] != sep {
                ok = false;
                break;
            }
        }
        if ok {
            let prev_ok = i == 0 || !bytes[i - 1].is_ascii_hexdigit();
            let next_ok = i + 17 == bytes.len() || !bytes[i + 17].is_ascii_hexdigit();
            if prev_ok && next_ok {
                if let Some(m) = normalize_mac(&s[i..i + 17]) {
                    return Some(m);
                }
            }
        }
    }
    None
}

// Table cells and inline labels use different separators. Only consume a value
// immediately following the label, never an unrelated number later on the page.
fn portal_fields(text: &str) -> String {
    text.replace(['|', '\r', '\n'], " ").to_ascii_lowercase()
}

fn field_value(tail: &str) -> &str {
    tail.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, ':' | '：' | '='))
        .split(|c: char| c.is_whitespace() || "，,;；、()（）".contains(c))
        .next()
        .unwrap_or("")
}

pub fn portal_owner_matches(text: &str, session_id: &str) -> Result<bool, String> {
    let fields = portal_fields(text);
    let mut matched = false;
    for label in ["账号", "帐号", "用户名", "username", "account"] {
        for (i, _) in fields.match_indices(label) {
            if label.is_ascii() && fields[..i].ends_with(|c: char| c.is_ascii_alphanumeric()) {
                continue;
            }
            let tail = &fields[i + label.len()..];
            if !tail.starts_with(|c: char| c.is_whitespace() || matches!(c, ':' | '：' | '=')) {
                continue;
            }
            let user = field_value(tail);
            if user.is_empty()
                || matches!(user, "-" | "--" | "balance" | "status" | "null")
                || !user
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "._-@".contains(c))
            {
                continue;
            }
            let name = user.strip_suffix("@jlu.edu.cn").unwrap_or(user);
            if account_id(name) != session_id
                && account_id(user) != session_id
                && (name.contains('@') || account_id(&format!("{name}@jlu.edu.cn")) != session_id)
            {
                return Err("营业厅账号与当前连接账号不一致，未写入任何数据".into());
            }
            matched = true;
        }
    }
    Ok(matched)
}

pub fn parse_portal_text(text: &str) -> ParsedPortalInfo {
    let fields = portal_fields(text);
    let balance_cents = [
        "账户余额",
        "网费余额",
        "当前余额",
        "剩余金额",
        "预存款",
        "余额",
        "balance",
        "fee",
    ]
    .into_iter()
    .find_map(|key| {
        fields
            .match_indices(key)
            .find_map(|(i, _)| parse_signed_amount_after(&fields[i + key.len()..]))
    });
    let registered_mac = ["mac", "物理地址", "网卡"]
        .into_iter()
        .find_map(|key| {
            fields.match_indices(key).find_map(|(i, _)| {
                let tail = fields[i + key.len()..].trim_start();
                normalize_mac(field_value(tail.strip_prefix("地址").unwrap_or(tail)))
            })
        })
        .or_else(|| find_delimited_mac(text));
    ParsedPortalInfo {
        balance_cents,
        registered_mac,
    }
}

#[derive(Clone, Default, Serialize, Deserialize, Debug, PartialEq, Eq)]
#[serde(default)]
pub struct AccountData {
    pub billing: BillingProfile,
    pub reminder: String,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub prefs: Preferences,
    pub manual_stop: bool,
    pub paused: bool,
    pub account_hint: String,
    pub accounts: Vec<SavedAccount>,
    pub active_account_id: String,
    pub account_data: BTreeMap<String, AccountData>,
    // Only present in pre-0.7.1 files. Never attach ambiguous data to the next login.
    #[serde(rename = "billing", skip_serializing_if = "Option::is_none")]
    pub legacy_billing: Option<BillingProfile>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unassigned: Option<AccountData>,
}
impl Config {
    pub fn migrate_account_data(&mut self) -> bool {
        if self.legacy_billing.is_none() && self.prefs.reminder.is_empty() {
            return false;
        }
        let old = AccountData {
            billing: self.legacy_billing.take().unwrap_or_default(),
            reminder: std::mem::take(&mut self.prefs.reminder),
        };
        if old != AccountData::default() {
            if let [account] = self.accounts.as_slice() {
                self.account_data.entry(account.id.clone()).or_insert(old);
            } else {
                self.unassigned = Some(old);
            }
        }
        true
    }

    pub fn remove_accounts(
        &mut self,
        only: Option<&str>,
        mut remove: impl FnMut(&str) -> Result<(), crate::auth::Failure>,
    ) -> usize {
        let mut failures = 0;
        self.accounts.retain(|a| {
            if only.is_some_and(|id| id != a.id) {
                return true;
            }
            if remove(&a.id).is_err() {
                failures += 1;
                return true;
            }
            self.account_data.remove(&a.id);
            false
        });
        if only.is_none() || self.accounts.is_empty() {
            self.unassigned = None;
        }
        let changed_default = !self.accounts.iter().any(|a| a.id == self.active_account_id);
        self.sync_hint();
        if changed_default {
            self.prefs.auto_login = false;
        }
        failures
    }

    pub fn sync_hint(&mut self) {
        if self.accounts.is_empty() {
            self.active_account_id.clear();
            self.account_hint.clear();
            return;
        }
        if !self.accounts.iter().any(|a| a.id == self.active_account_id) {
            self.active_account_id = self.accounts[0].id.clone();
        }
        if let Some(active) = self
            .accounts
            .iter()
            .find(|a| a.id == self.active_account_id)
        {
            self.account_hint = active.hint.clone();
        }
    }
    pub fn startup(&self) -> bool {
        self.prefs.auto_login && !self.manual_stop && !self.paused && !self.account_hint.is_empty()
    }
    pub fn load(directory: &Path) -> Result<Self, String> {
        let path = directory.join("settings.json");
        if !path.exists() && !directory.join("settings.json.bak").exists() {
            return Ok(Self::default());
        }
        for file in [path, directory.join("settings.json.bak")] {
            if let Some(mut c) = fs::read(&file)
                .ok()
                .and_then(|b| serde_json::from_slice::<Config>(&b).ok())
            {
                if c.prefs.validate().is_ok() {
                    // A recovered copy may predate an intentional pause.
                    if file.ends_with("settings.json.bak") {
                        c.paused = true;
                    }
                    return Ok(c);
                }
            }
        }
        Err("配置和备份均无法读取，已停止自动登录".into())
    }
    pub fn save(&self, directory: &Path) -> Result<(), String> {
        fn write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
            let tmp = path.with_extension("new");
            let mut f = fs::File::create(&tmp)?;
            f.write_all(bytes)?;
            f.sync_all()?;
            drop(f);
            fs::rename(tmp, path)
        }
        self.prefs.validate()?;
        let path = directory.join("settings.json");
        let bytes = serde_json::to_vec_pretty(self).map_err(|_| "设置序列化失败")?;
        let backup = directory.join("settings.json.bak");
        // After recovery the backup may be the only valid copy. Sanitize that
        // copy as well when the first action after recovery removes a profile.
        let previous = fs::read(&path).ok().and_then(|old| {
            let config = serde_json::from_slice::<Config>(&old).ok()?;
            config.prefs.validate().ok()?;
            Some((old, config))
        });
        if let Some((old, previous)) = previous {
            if previous
                .accounts
                .iter()
                .any(|a| !self.accounts.iter().any(|b| b.id == a.id))
                || previous
                    .account_data
                    .keys()
                    .any(|id| !self.account_data.contains_key(id))
                || (previous.unassigned.is_some() && self.unassigned.is_none())
            {
                write(&backup, &bytes).map_err(|_| "无法从设置备份中移除账号")?;
            } else {
                let _ = write(&backup, &old);
            }
        } else if backup.exists() {
            write(&backup, &bytes).map_err(|_| "无法更新恢复后的设置备份")?;
        }
        write(&path, &bytes).map_err(|_| "本地设置写入失败".into())
    }
}
fn local_data_root() -> Option<PathBuf> {
    let existing = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    #[cfg(windows)]
    return existing;
    #[cfg(unix)]
    existing.or_else(|| {
        #[cfg(target_os = "macos")]
        return std::env::var_os("HOME")
            .map(|p| PathBuf::from(p).join("Library/Application Support"));
        #[cfg(not(target_os = "macos"))]
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".local/share")))
    })
}

pub fn data_dir() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|_| "无法定位程序")?;
    let folder = exe.parent().ok_or("无法定位目录")?;
    let dir = if folder.join("portable.flag").is_file() {
        folder.join("data")
    } else {
        local_data_root()
            .ok_or("本地目录不可用")?
            .join("JLUConnect-Rust")
    };
    fs::create_dir_all(&dir).map_err(|_| "无法建立本地数据目录")?;
    Ok(dir)
}
pub fn mask(name: &str) -> String {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) => format!(
            "{first}•••{}",
            if name.chars().count() > 3 {
                name.chars().last().unwrap().to_string()
            } else {
                String::new()
            }
        ),
        None => String::new(),
    }
}
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Quality {
    pub received: i64,
    pub missed: i64,
    pub total_ms: f64,
    pub pairs: i64,
    pub delta_ms: f64,
}
impl Quality {
    fn merge(&mut self, other: &Self) {
        self.received += other.received;
        self.missed += other.missed;
        self.total_ms += other.total_ms;
        self.pairs += other.pairs;
        self.delta_ms += other.delta_ms;
    }
}
#[derive(Clone, Serialize)]
pub struct Day {
    pub date: String,
    pub rx: u64,
    pub tx: u64,
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DaySummary {
    pub date: String,
    pub rx: u64,
    pub tx: u64,
    pub online_secs: u64,
    pub drops: u64,
}
#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ConfigBackup {
    pub version: String,
    pub exported_at: i64,
    pub preferences: Preferences,
    #[serde(default)]
    pub reminder: String,
}
#[derive(Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub days: Vec<Day>,
    pub days30: Vec<DaySummary>,
    pub quality: Vec<Quality>,
    pub events: Vec<Event>,
    pub month_rx: u64,
    pub month_tx: u64,
    pub today_online_secs: u64,
    pub week_online_secs: u64,
    pub month_online_secs: u64,
    pub week_drops: u64,
    pub month_drops: u64,
}
#[derive(Clone, Serialize)]
pub struct Event {
    pub at: i64,
    pub kind: String,
    pub detail: String,
}
pub struct History {
    db: Connection,
    minute: i64,
    pending: Quality,
    day: String,
    month_prefix: String,
    rx: u64,
    tx: u64,
    month_rx: u64,
    month_tx: u64,
    pending_online_secs: u64,
    pending_drops: u64,
    previous: Option<f64>,
    last_prune: i64,
}
impl History {
    pub fn open(directory: Option<&Path>) -> rusqlite::Result<Self> {
        let db = match directory {
            Some(dir) => Connection::open(dir.join("history.db"))?,
            None => Connection::open_in_memory()?,
        };
        db.busy_timeout(std::time::Duration::from_millis(600))?;
        db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL;
            CREATE TABLE IF NOT EXISTS traffic(day TEXT PRIMARY KEY,rx INTEGER NOT NULL,tx INTEGER NOT NULL);
            CREATE TABLE IF NOT EXISTS events(at INTEGER NOT NULL,kind TEXT NOT NULL,detail TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS quality(minute INTEGER PRIMARY KEY,ok INTEGER,miss INTEGER,ms REAL,pairs INTEGER,delta REAL);
            CREATE TABLE IF NOT EXISTS speed_tests(id INTEGER PRIMARY KEY, result TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS daily_stats(day TEXT PRIMARY KEY,online_secs INTEGER NOT NULL,drops INTEGER NOT NULL);")?;
        let day = Local::now().date_naive().to_string();
        let month_prefix = day[..7].to_string();
        let (month_rx, month_tx): (u64, u64) = db.query_row(
            "SELECT COALESCE(SUM(rx),0),COALESCE(SUM(tx),0) FROM traffic WHERE substr(day,1,7)=?",
            [&month_prefix],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let mut h = Self {
            db,
            minute: Utc::now().timestamp() / 60,
            pending: Quality::default(),
            day,
            month_prefix,
            rx: 0,
            tx: 0,
            month_rx,
            month_tx,
            pending_online_secs: 0,
            pending_drops: 0,
            previous: None,
            last_prune: 0,
        };
        h.flush()?;
        Ok(h)
    }
    fn month_usage(&self, date: &str) -> (u64, u64) {
        // A disconnected adapter can go all night without a traffic sample.
        if self.month_prefix == &date[..7] {
            (self.month_rx, self.month_tx)
        } else {
            (0, 0)
        }
    }
    pub fn month_total(&self) -> u64 {
        let (rx, tx) = self.month_usage(&Local::now().date_naive().to_string());
        rx.saturating_add(tx)
    }
    pub fn add_online_secs(&mut self, secs: u64) {
        if self.day != Local::now().date_naive().to_string() {
            let _ = self.flush();
        }
        self.pending_online_secs = self.pending_online_secs.saturating_add(secs);
    }
    pub fn record_drop(&mut self) {
        if self.day != Local::now().date_naive().to_string() {
            let _ = self.flush();
        }
        self.pending_drops = self.pending_drops.saturating_add(1);
    }
    pub fn event(&self, kind: &str, detail: &str) -> rusqlite::Result<()> {
        self.db.execute(
            "INSERT INTO events VALUES(?,?,?)",
            params![Utc::now().timestamp(), kind, detail],
        )?;
        Ok(())
    }
    pub fn break_pair(&mut self) {
        self.previous = None;
    }
    pub fn heartbeat(&mut self, rtt: Option<f64>) -> rusqlite::Result<()> {
        if self.minute != Utc::now().timestamp() / 60 {
            self.flush()?;
        }
        if let Some(ms) = rtt {
            self.pending.received += 1;
            self.pending.total_ms += ms;
            if let Some(prev) = self.previous {
                self.pending.pairs += 1;
                self.pending.delta_ms += (prev - ms).abs()
            }
        } else {
            self.pending.missed += 1
        }
        self.previous = rtt;
        Ok(())
    }
    pub fn traffic(&mut self, rx: u64, tx: u64) -> rusqlite::Result<()> {
        let now = Utc::now().timestamp() / 60;
        let today = Local::now().date_naive().to_string();
        if self.minute != now || self.day != today {
            self.flush()?;
        }
        let prefix = &today[..7];
        if self.month_prefix != prefix {
            self.month_prefix = prefix.to_string();
            self.month_rx = 0;
            self.month_tx = 0;
        }
        self.rx = self.rx.saturating_add(rx);
        self.tx = self.tx.saturating_add(tx);
        self.month_rx = self.month_rx.saturating_add(rx);
        self.month_tx = self.month_tx.saturating_add(tx);
        Ok(())
    }
    pub fn has_pending(&self) -> bool {
        self.rx > 0
            || self.tx > 0
            || self.pending.received > 0
            || self.pending.missed > 0
            || self.pending_online_secs > 0
            || self.pending_drops > 0
    }
    pub fn flush(&mut self) -> rusqlite::Result<bool> {
        let now = Utc::now().timestamp() / 60;
        let prune = now - self.last_prune >= 60;
        if !self.has_pending() && !prune {
            self.day = Local::now().date_naive().to_string();
            self.minute = now;
            return Ok(false);
        }
        let tx = self.db.transaction()?;
        if self.rx + self.tx > 0 {
            tx.execute("INSERT INTO traffic VALUES(?,?,?) ON CONFLICT(day) DO UPDATE SET rx=rx+excluded.rx,tx=tx+excluded.tx",
            params![self.day,self.rx,self.tx])?;
        }
        if self.pending_online_secs + self.pending_drops > 0 {
            tx.execute("INSERT INTO daily_stats VALUES(?,?,?) ON CONFLICT(day) DO UPDATE SET online_secs=online_secs+excluded.online_secs,drops=drops+excluded.drops",
            params![self.day,self.pending_online_secs,self.pending_drops])?;
        }
        let q = &self.pending;
        if q.received + q.missed > 0 {
            tx.execute("INSERT INTO quality VALUES(?,?,?,?,?,?) ON CONFLICT(minute) DO UPDATE SET
                ok=ok+excluded.ok,miss=miss+excluded.miss,ms=ms+excluded.ms,pairs=pairs+excluded.pairs,delta=delta+excluded.delta",
                params![self.minute,q.received,q.missed,q.total_ms,q.pairs,q.delta_ms])?;
        }
        if prune {
            tx.execute("DELETE FROM quality WHERE minute<?", [now - 1439])?;
            tx.execute("DELETE FROM events WHERE at<?", [(now - 30 * 1440) * 60])?;
            let cutoff = (Local::now().date_naive() - Days::new(35)).to_string();
            tx.execute("DELETE FROM traffic WHERE day<?", [&cutoff])?;
            tx.execute("DELETE FROM daily_stats WHERE day<?", [&cutoff])?;
        }
        tx.commit()?;
        if prune {
            self.last_prune = now
        }
        self.day = Local::now().date_naive().to_string();
        self.minute = now;
        self.rx = 0;
        self.tx = 0;
        self.pending_online_secs = 0;
        self.pending_drops = 0;
        self.pending = Quality::default();
        Ok(true)
    }
    pub fn report(&self) -> rusqlite::Result<Report> {
        let mut out = Report::default();
        let today = Local::now().date_naive();
        let today_str = today.to_string();
        let week_start = (today - Days::new(6)).to_string();
        let month_start = format!("{}-01", &today_str[..7]);
        for i in (0..30).rev() {
            let date = (today - Days::new(i)).to_string();
            let (mut rx, mut tx): (u64, u64) = self.db.query_row(
                "SELECT COALESCE(SUM(rx),0),COALESCE(SUM(tx),0) FROM traffic WHERE day=?",
                [&date],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            let (mut online_secs, mut drops): (u64, u64) = self.db.query_row(
                "SELECT COALESCE(SUM(online_secs),0),COALESCE(SUM(drops),0) FROM daily_stats WHERE day=?",
                [&date],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            if self.day == date {
                rx = rx.saturating_add(self.rx);
                tx = tx.saturating_add(self.tx);
                online_secs = online_secs.saturating_add(self.pending_online_secs);
                drops = drops.saturating_add(self.pending_drops);
            }
            if i < 7 {
                out.days.push(Day {
                    date: date.clone(),
                    rx,
                    tx,
                });
            }
            out.days30.push(DaySummary {
                date,
                rx,
                tx,
                online_secs,
                drops,
            });
        }
        (out.month_rx, out.month_tx) = self.month_usage(&today_str);
        let (t_on, _t_drops): (u64, u64) = self.db.query_row(
            "SELECT COALESCE(SUM(online_secs),0),COALESCE(SUM(drops),0) FROM daily_stats WHERE day=?",
            [&today_str],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let (w_on, w_drops): (u64, u64) = self.db.query_row(
            "SELECT COALESCE(SUM(online_secs),0),COALESCE(SUM(drops),0) FROM daily_stats WHERE day>=?",
            [&week_start],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let (m_on, m_drops): (u64, u64) = self.db.query_row(
            "SELECT COALESCE(SUM(online_secs),0),COALESCE(SUM(drops),0) FROM daily_stats WHERE day>=?",
            [&month_start],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let add_today = if self.day == today_str {
            self.pending_online_secs
        } else {
            0
        };
        let add_drops = if self.day == today_str {
            self.pending_drops
        } else {
            0
        };
        out.today_online_secs = t_on.saturating_add(add_today);
        out.week_online_secs = w_on.saturating_add(add_today);
        out.month_online_secs = m_on.saturating_add(add_today);
        out.week_drops = w_drops.saturating_add(add_drops);
        out.month_drops = m_drops.saturating_add(add_drops);
        let start = Utc::now().timestamp() / 60 - 1439;
        out.quality = vec![Quality::default(); 24];
        let mut stmt=self.db.prepare("SELECT (minute-?1)/60 AS bucket,sum(ok),sum(miss),sum(ms),sum(pairs),sum(delta) FROM quality
            WHERE minute>=?1 AND minute<?1+1440 GROUP BY bucket")?;
        let mut rows = stmt.query([start])?;
        while let Some(r) = rows.next()? {
            let idx: usize = r.get(0)?;
            out.quality[idx] = Quality {
                received: r.get(1)?,
                missed: r.get(2)?,
                total_ms: r.get(3)?,
                pairs: r.get(4)?,
                delta_ms: r.get(5)?,
            };
        }
        if (start..start + 1440).contains(&self.minute) {
            out.quality[((self.minute - start) / 60) as usize].merge(&self.pending)
        }
        let mut stmt = self
            .db
            .prepare("SELECT at,kind,detail FROM events ORDER BY rowid DESC LIMIT 50")?;
        out.events = stmt
            .query_map([], |r| {
                Ok(Event {
                    at: r.get(0)?,
                    kind: r.get(1)?,
                    detail: r.get(2)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(out)
    }
    pub fn export_csv(&self) -> rusqlite::Result<String> {
        let rep = self.report()?;
        let mut lines = Vec::with_capacity(rep.days30.len() + 4);
        lines.push("\u{feff}日期,下载(MB),上传(MB),合计(MB),在线时长(分钟),掉线次数".to_string());
        for d in &rep.days30 {
            let rx_mb = d.rx as f64 / 1_048_576.0;
            let tx_mb = d.tx as f64 / 1_048_576.0;
            let sum_mb = (d.rx + d.tx) as f64 / 1_048_576.0;
            let mins = d.online_secs as f64 / 60.0;
            lines.push(format!(
                "{},{:.2},{:.2},{:.2},{:.1},{}",
                d.date, rx_mb, tx_mb, sum_mb, mins, d.drops
            ));
        }
        Ok(lines.join("\r\n"))
    }
    pub fn save_speed(&mut self, result: &crate::speed::Measurement) -> rusqlite::Result<()> {
        let tx = self.db.transaction()?;
        let raw = serde_json::to_string(result)
            .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
        tx.execute("INSERT INTO speed_tests(result) VALUES(?)", [raw])?;
        tx.execute("DELETE FROM speed_tests WHERE id NOT IN (SELECT id FROM speed_tests ORDER BY id DESC LIMIT 10)",[])?;
        tx.commit()
    }
    pub fn speed_history(&self) -> rusqlite::Result<Vec<crate::speed::Measurement>> {
        let mut stmt = self
            .db
            .prepare("SELECT result FROM speed_tests ORDER BY id DESC LIMIT 10")?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        let mut history = Vec::new();
        for raw in rows {
            if let Ok(test) = serde_json::from_str(&raw?) {
                history.push(test);
            }
        }
        Ok(history)
    }
    pub fn clear(&mut self) -> rusqlite::Result<()> {
        let tx = self.db.transaction()?;
        tx.execute_batch(
            "DELETE FROM speed_tests;DELETE FROM events;DELETE FROM traffic;DELETE FROM quality;DELETE FROM daily_stats;",
        )?;
        tx.commit()?;
        self.rx = 0;
        self.tx = 0;
        self.month_rx = 0;
        self.month_tx = 0;
        self.pending_online_secs = 0;
        self.pending_drops = 0;
        self.pending = Quality::default();
        self.previous = None;
        Ok(())
    }
}
impl Drop for History {
    fn drop(&mut self) {
        let _ = self.flush();
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn speed_history_keeps_latest_ten_and_clears_with_stats() {
        let mut h = History::open(None).unwrap();
        for at in 1..=13 {
            h.save_speed(&crate::speed::Measurement {
                at,
                target: crate::speed::Target::Campus,
                details: None,
                download: 80.5,
                upload: 22.4,
                latency: None,
                jitter: None,
                loss: None,
            })
            .unwrap();
        }
        let results = h.speed_history().unwrap();
        assert_eq!(results.len(), 10);
        assert_eq!((results[0].at, results[9].at), (13, 4));
        assert_eq!(results[0].latency, None);
        h.clear().unwrap();
        assert!(h.speed_history().unwrap().is_empty());
    }
    #[test]
    fn quality_and_daily_totals_do_not_double_count() {
        let mut h = History::open(None).unwrap();
        h.heartbeat(Some(10.)).unwrap();
        h.traffic(12, 8).unwrap();
        h.flush().unwrap();
        h.heartbeat(Some(20.)).unwrap();
        h.heartbeat(None).unwrap();
        h.heartbeat(Some(33.)).unwrap();
        h.traffic(30, 10).unwrap();
        h.event("online", "ok").unwrap();
        for _ in 0..2 {
            let r = h.report().unwrap();
            let q = r.quality.last().unwrap();
            assert_eq!((q.received, q.missed, q.pairs, q.delta_ms), (3, 1, 1, 10.));
            assert_eq!(r.days.last().unwrap().rx, 42);
            assert_eq!(r.events.len(), 1);
            h.flush().unwrap();
        }
        h.clear().unwrap();
        let r = h.report().unwrap();
        assert_eq!(r.days.last().unwrap().rx, 0);
        assert_eq!(r.quality.last().unwrap().received, 0);
    }
    #[test]
    fn jlu_billing_skips_feb_and_july_free_months() {
        let p = BillingProfile {
            synced_balance_cents: Some(6000),
            synced_date: "2026-12-30".into(),
            registered_mac: "AA:BB:CC:DD:EE:FF".into(),
            ..Default::default()
        };
        let d0 = NaiveDate::from_ymd_opt(2026, 12, 30).unwrap();
        let v0 = estimate_billing(&p, None, [0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff], d0);
        assert_eq!(v0.estimated_balance_cents, Some(6000));
        assert_eq!(v0.paid_through, "2027-04");
        assert_eq!(v0.remaining_months, 4);
        assert_eq!(v0.alert, "none");
        assert!(!v0.mac_mismatch);

        let d_feb = NaiveDate::from_ymd_opt(2027, 2, 15).unwrap();
        let v_feb = estimate_billing(&p, None, [0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0x00], d_feb);
        assert_eq!(v_feb.estimated_balance_cents, Some(4000));
        assert!(v_feb.mac_mismatch);

        let d_aug = NaiveDate::from_ymd_opt(2027, 8, 5).unwrap();
        let v_aug = estimate_billing(&p, None, [0; 6], d_aug);
        assert!(v_aug.stale && !v0.stale);
        assert_eq!(v_aug.source, "legacy");
        assert_eq!(v_aug.estimated_balance_cents, Some(-6000));
        assert_eq!(v_aug.alert, "arrears");
        assert_eq!(v_aug.remaining_months, 0);
    }
    #[test]
    fn portal_text_parser_extracts_balance_and_mac() {
        let sample = "姓名：示例\n账户余额：60.00 元\n登记MAC地址：aa-bb-cc-dd-ee-ff\n";
        let info = parse_portal_text(sample);
        assert_eq!(info.balance_cents, Some(6000));
        assert_eq!(info.registered_mac.as_deref(), Some("AA:BB:CC:DD:EE:FF"));

        let neg = "当前余额: -20元\n网卡物理地址: 00112233aabb";
        let info2 = parse_portal_text(neg);
        assert_eq!(info2.balance_cents, Some(-2000));
        assert_eq!(info2.registered_mac.as_deref(), Some("00:11:22:33:AA:BB"));

        let empty = parse_portal_text("无关文本 2026-12-30 123456");
        assert_eq!(empty.balance_cents, None);
        assert_eq!(empty.registered_mac, None);
    }
    #[test]
    fn monthly_stats_and_accounts_work() {
        let mut h = History::open(None).unwrap();
        h.traffic(100, 50).unwrap();
        h.add_online_secs(45);
        h.record_drop();
        h.flush().unwrap();
        h.traffic(20, 10).unwrap();
        h.add_online_secs(15);
        h.record_drop();
        let r = h.report().unwrap();
        assert_eq!((r.month_rx, r.month_tx), (120, 60));
        assert_eq!(
            (r.today_online_secs, r.week_online_secs, r.week_drops),
            (60, 60, 2)
        );
        h.flush().unwrap();
        let r2 = h.report().unwrap();
        assert_eq!(
            (r2.month_rx, r2.today_online_secs, r2.week_drops),
            (120, 60, 2)
        );
        h.clear().unwrap();
        let r3 = h.report().unwrap();
        assert_eq!(
            (r3.month_rx, r3.today_online_secs, r3.week_drops),
            (0, 0, 0)
        );

        let mut p = Preferences::default();
        assert_eq!(
            p.resolved_server(),
            (crate::auth::CAMPUS, crate::auth::PORT)
        );
        p.server_ip = "bad-ip".into();
        assert!(p.validate().is_err());
        p.server_ip = "10.100.61.9".into();
        p.server_port = 61441;
        p.quota_gb = 100;
        assert!(p.validate().is_ok());
        assert_eq!(p.resolved_server(), (Ipv4Addr::new(10, 100, 61, 9), 61441));

        let mut c = Config::default();
        let id = account_id("Alice");
        assert_eq!(id, account_id(" alice "));
        c.accounts.push(SavedAccount {
            id: id.clone(),
            hint: mask("Alice"),
            label: "宿舍".into(),
        });
        c.sync_hint();
        assert_eq!(c.active_account_id, id);
        assert_eq!(c.account_hint, mask("Alice"));
    }
    #[test]
    fn manual_and_pause_override_startup() {
        let mut c = Config {
            account_hint: mask("user-123"),
            ..Default::default()
        };
        c.prefs.auto_login = true;
        assert!(c.startup());
        c.paused = true;
        assert!(!c.startup());
        c.paused = false;
        c.manual_stop = true;
        assert!(!c.startup());
        assert!(!serde_json::to_string(&c).unwrap().contains("user-123"))
    }
}

#[cfg(test)]
mod recovery {
    use super::*;
    #[test]
    fn deleted_profile_is_not_restored_by_settings_recovery() {
        let mut salt = [0; 8];
        getrandom::fill(&mut salt).unwrap();
        let root = std::env::temp_dir().join(format!("JluSettings-{}", u64::from_le_bytes(salt)));
        fs::create_dir(&root).unwrap();
        let mut c = Config::default();
        let id = account_id("example");
        c.accounts.push(SavedAccount {
            id: id.clone(),
            hint: "e***e".into(),
            label: String::new(),
        });
        c.account_data.insert(id.clone(), AccountData::default());
        c.sync_hint();
        c.save(&root).unwrap();
        assert_eq!(c.remove_accounts(Some(&id), |_| Ok(())), 0);
        c.save(&root).unwrap();
        fs::write(root.join("settings.json"), b"invalid").unwrap();
        let restored = Config::load(&root).unwrap();
        assert!(restored.accounts.is_empty() && restored.account_data.is_empty());
        for file in ["settings.json", "settings.json.bak"] {
            fs::remove_file(root.join(file)).unwrap();
        }
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn deleted_profiles_stay_deleted_after_a_second_recovery() {
        let dir = std::env::temp_dir().join(format!("JluRecovery-{}", getrandom::u64().unwrap()));
        std::fs::create_dir(&dir).unwrap();
        let mut c = Config::default();
        c.accounts.push(SavedAccount {
            id: "synthetic".into(),
            hint: "s***c".into(),
            label: String::new(),
        });
        c.account_data.insert(
            "synthetic".into(),
            AccountData {
                reminder: "2027-01-01".into(),
                ..Default::default()
            },
        );
        c.sync_hint();
        c.save(&dir).unwrap();
        c.save(&dir).unwrap();
        let path = dir.join("settings.json");
        fs::write(&path, b"invalid").unwrap();
        let mut restored = Config::load(&dir).unwrap();
        assert!(restored.paused);
        assert_eq!(restored.remove_accounts(None, |_| Ok(())), 0);
        restored.save(&dir).unwrap();
        assert!(Config::load(&dir).unwrap().accounts.is_empty());
        fs::write(&path, b"invalid").unwrap();
        let second = Config::load(&dir).unwrap();
        assert!(second.accounts.is_empty() && second.account_data.is_empty() && !second.startup());
        for name in ["settings.json", "settings.json.bak"] {
            fs::remove_file(dir.join(name)).unwrap();
        }
        fs::remove_dir(&dir).unwrap();
    }
    #[test]
    fn month_rolls_over_without_an_adapter() {
        let mut h = History::open(None).unwrap();
        let previous_month = Local::now()
            .date_naive()
            .with_day(1)
            .unwrap()
            .pred_opt()
            .unwrap()
            .to_string();
        h.day = previous_month.clone();
        h.month_prefix = previous_month[..7].into();
        h.rx = 1_073_741_824;
        h.month_rx = h.rx;
        h.flush().unwrap();
        let rep = h.report().unwrap();
        assert_eq!(rep.month_rx, 0);
        assert_eq!(h.month_total(), 0);
        let stored: u64 =
            h.db.query_row(
                "SELECT rx FROM traffic WHERE day=?",
                [&previous_month],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(stored, 1_073_741_824);
        h.traffic(1, 0).unwrap();
        assert_eq!(h.month_total(), 1);
    }

    #[test]
    fn persisted_settings_survive_replace_and_recovered_backup_pauses_login() {
        let mut salt = [0; 8];
        getrandom::fill(&mut salt).unwrap();
        let root = std::env::temp_dir().join(format!("JluSettings-{}", u64::from_le_bytes(salt)));
        fs::create_dir(&root).unwrap();
        let mut c = Config {
            account_hint: "a•••e".into(),
            ..Default::default()
        };
        c.prefs.auto_login = true;
        c.save(&root).unwrap();
        c.prefs.theme = "dark".into();
        c.save(&root).unwrap();
        assert_eq!(Config::load(&root).unwrap().prefs.theme, "dark");
        fs::write(root.join("settings.json"), b"bad").unwrap();
        let restored = Config::load(&root).unwrap();
        assert!(restored.paused);
        assert!(!restored.startup());
        for f in ["settings.json", "settings.json.bak"] {
            fs::remove_file(root.join(f)).unwrap()
        }
        fs::remove_dir(root).unwrap();
    }
}
