use chrono::{Days, Local, Utc};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Write,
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
        }
    }
}
impl Preferences {
    pub fn validate(&self) -> Result<(), String> {
        if !matches!(self.theme.as_str(), "system" | "light" | "dark")
            || !matches!(self.accent.as_str(), "blue" | "teal" | "violet")
            || self.adapter_id.len() > 160
            || (!self.reminder.is_empty()
                && chrono::NaiveDate::parse_from_str(&self.reminder, "%Y-%m-%d").is_err())
        {
            return Err("请检查设置或提醒日期".into());
        }
        Ok(())
    }
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub prefs: Preferences,
    pub manual_stop: bool,
    pub paused: bool,
    pub account_hint: String,
}
impl Config {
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
        if let Ok(old) = fs::read(&path) {
            if serde_json::from_slice::<Config>(&old).is_ok() {
                let _ = write(&directory.join("settings.json.bak"), &old);
            }
        }
        write(
            &path,
            &serde_json::to_vec_pretty(self).map_err(|_| "设置序列化失败")?,
        )
        .map_err(|_| "本地设置写入失败".into())
    }
}
pub fn data_dir() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|_| "无法定位程序")?;
    let folder = exe.parent().ok_or("无法定位目录")?;
    let dir = if folder.join("portable.flag").is_file() {
        folder.join("data")
    } else {
        PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("本地目录不可用")?)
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
#[derive(Clone, Serialize, Default)]
pub struct Report {
    pub days: Vec<Day>,
    pub quality: Vec<Quality>,
    pub events: Vec<Event>,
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
    rx: u64,
    tx: u64,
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
            CREATE TABLE IF NOT EXISTS quality(minute INTEGER PRIMARY KEY,ok INTEGER,miss INTEGER,ms REAL,pairs INTEGER,delta REAL);")?;
        let mut h = Self {
            db,
            minute: Utc::now().timestamp() / 60,
            pending: Quality::default(),
            day: Local::now().date_naive().to_string(),
            rx: 0,
            tx: 0,
            previous: None,
            last_prune: 0,
        };
        h.flush()?;
        Ok(h)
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
        if self.minute != now || self.day != Local::now().date_naive().to_string() {
            self.flush()?;
        }
        self.rx = self.rx.saturating_add(rx);
        self.tx = self.tx.saturating_add(tx);
        Ok(())
    }
    pub fn has_pending(&self) -> bool {
        self.rx > 0 || self.tx > 0 || self.pending.received > 0 || self.pending.missed > 0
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
        let q = &self.pending;
        if q.received + q.missed > 0 {
            tx.execute("INSERT INTO quality VALUES(?,?,?,?,?,?) ON CONFLICT(minute) DO UPDATE SET
                ok=ok+excluded.ok,miss=miss+excluded.miss,ms=ms+excluded.ms,pairs=pairs+excluded.pairs,delta=delta+excluded.delta",
                params![self.minute,q.received,q.missed,q.total_ms,q.pairs,q.delta_ms])?;
        }
        if prune {
            tx.execute("DELETE FROM quality WHERE minute<?", [now - 1439])?;
            tx.execute("DELETE FROM events WHERE at<?", [(now - 30 * 1440) * 60])?;
            tx.execute(
                "DELETE FROM traffic WHERE day<?",
                [(Local::now().date_naive() - Days::new(29)).to_string()],
            )?;
        }
        tx.commit()?;
        if prune {
            self.last_prune = now
        }
        self.day = Local::now().date_naive().to_string();
        self.minute = now;
        self.rx = 0;
        self.tx = 0;
        self.pending = Quality::default();
        Ok(true)
    }
    pub fn report(&self) -> rusqlite::Result<Report> {
        let mut out = Report::default();
        let today = Local::now().date_naive();
        for i in (0..7).rev() {
            let date = (today - Days::new(i)).to_string();
            let (mut rx, mut tx): (u64, u64) = self.db.query_row(
                "SELECT COALESCE(SUM(rx),0),COALESCE(SUM(tx),0) FROM traffic WHERE day=?",
                [&date],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            if self.day == date {
                rx += self.rx;
                tx += self.tx
            }
            out.days.push(Day { date, rx, tx });
        }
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
    pub fn clear(&mut self) -> rusqlite::Result<()> {
        let tx = self.db.transaction()?;
        tx.execute_batch("DELETE FROM events;DELETE FROM traffic;DELETE FROM quality;")?;
        tx.commit()?;
        self.rx = 0;
        self.tx = 0;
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
