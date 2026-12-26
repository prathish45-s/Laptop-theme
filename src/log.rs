use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::PathBuf,
    sync::{Mutex, OnceLock},
    time::{SystemTime, UNIX_EPOCH},
};

const MAX_BYTES: u64 = 1024 * 1024;
static LOCK: OnceLock<Mutex<()>> = OnceLock::new();

pub fn path() -> Option<PathBuf> {
    Some(
        PathBuf::from(std::env::var_os("APPDATA")?)
            .join("Frostbar")
            .join("app.log"),
    )
}

fn timestamp() -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let secs = now.as_secs();
    let millis = now.subsec_millis();
    let days = (secs / 86_400) as i64;
    let sod = secs % 86_400;
    let hour = sod / 3_600;
    let min = (sod % 3_600) / 60;
    let sec = sod % 60;
    // Howard Hinnant's civil-from-days conversion (UTC).
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{min:02}:{sec:02}.{millis:03}Z")
}

fn write_line(level: &str, message: &str) {
    let Some(log_path) = path() else {
        return;
    };
    let guard = LOCK.get_or_init(|| Mutex::new(()));
    let Ok(_lock) = guard.lock() else {
        return;
    };
    if let Some(dir) = log_path.parent() {
        let _ = fs::create_dir_all(dir);
    }
    if fs::metadata(&log_path).is_ok_and(|m| m.len() >= MAX_BYTES) {
        let old = log_path.with_extension("log.old");
        let _ = fs::remove_file(&old);
        let _ = fs::rename(&log_path, &old);
    }
    let clean = message.replace(['\r', '\n'], " ");
    let line = format!(
        "[{}] [{level}] [pid={}] {clean}\n",
        timestamp(),
        std::process::id()
    );
    if let Ok(mut file) = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
    {
        let _ = file.write_all(line.as_bytes());
    }
}

pub fn info(message: &str) {
    write_line("INFO", message);
}

pub fn warn(message: &str) {
    write_line("WARN", message);
}

pub fn error(message: &str) {
    write_line("ERROR", message);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn timestamp_is_iso_utc() {
        let ts = timestamp();
        assert!(ts.len() == 24 && ts.ends_with('Z') && ts.contains('T'));
    }
}
