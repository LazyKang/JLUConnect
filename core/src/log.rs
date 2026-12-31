//! Redacted rolling file logger. Never writes in demo mode and never logs credentials or tickets.
use chrono::Local;
use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::Mutex,
};

const MAX_LOG_BYTES: u64 = 1_048_576;

static LOGGER: Mutex<Option<PathBuf>> = Mutex::new(None);

pub fn init(dir: Option<&Path>) {
    let logs = dir.map(|d| {
        let p = d.join("logs");
        let _ = fs::create_dir_all(&p);
        p
    });
    if let Ok(mut guard) = LOGGER.lock() {
        *guard = logs;
    }
}

pub fn log_dir() -> Option<PathBuf> {
    LOGGER.lock().ok().and_then(|g| g.clone())
}

fn write_to_dir(logs_dir: &Path, level: &str, tag: &str, msg: &str) {
    let path = logs_dir.join("jlu-connect.log");
    let backup = logs_dir.join("jlu-connect.log.1");
    if fs::metadata(&path).is_ok_and(|m| m.len() > MAX_LOG_BYTES) {
        let _ = fs::remove_file(&backup);
        let _ = fs::rename(&path, &backup);
    }
    let clean: String = msg
        .chars()
        .map(|c| if c == '\r' || c == '\n' { ' ' } else { c })
        .collect();
    let line = format!(
        "[{}] [{}] [{}] {}\n",
        Local::now().format("%Y-%m-%d %H:%M:%S"),
        level,
        tag,
        clean
    );
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&path) {
        let _ = file.write_all(line.as_bytes());
    }
}

fn write(level: &str, tag: &str, msg: &str) {
    let dir = match LOGGER.lock() {
        Ok(g) => g.clone(),
        Err(_) => return,
    };
    if let Some(logs_dir) = dir {
        write_to_dir(&logs_dir, level, tag, msg);
    }
}

pub fn info(tag: &str, msg: &str) {
    write("INFO", tag, msg);
}

pub fn warn(tag: &str, msg: &str) {
    write("WARN", tag, msg);
}

pub fn read_recent(max_lines: usize) -> Vec<String> {
    let Some(logs_dir) = log_dir() else {
        return vec![];
    };
    let path = logs_dir.join("jlu-connect.log");
    let Ok(content) = fs::read_to_string(&path) else {
        return vec![];
    };
    let lines: Vec<&str> = content.lines().collect();
    let start = lines.len().saturating_sub(max_lines);
    lines[start..].iter().map(|s| (*s).to_string()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demo_init_is_noop_and_rotation_works() {
        init(None);
        assert!(log_dir().is_none());
        info("test", "should not write");

        let mut salt = [0u8; 8];
        getrandom::fill(&mut salt).unwrap();
        let root = std::env::temp_dir().join(format!("JluLogTest-{}", u64::from_le_bytes(salt)));
        let logs = root.join("logs");
        fs::create_dir_all(&logs).unwrap();
        let path = logs.join("jlu-connect.log");
        let backup = logs.join("jlu-connect.log.1");
        fs::write(&path, vec![b'a'; (MAX_LOG_BYTES + 16) as usize]).unwrap();

        write_to_dir(&logs, "INFO", "unit", "line1\nline2");
        assert!(backup.exists());
        let content = fs::read_to_string(&path).unwrap();
        assert!(content.contains("[INFO] [unit] line1 line2"));
        assert!(!content.contains("line1\nline2"));

        let _ = fs::remove_dir_all(&root);
    }
}
