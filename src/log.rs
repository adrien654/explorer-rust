//! Journal minimal : %LOCALAPPDATA%\ExplorerRs\explorer.log
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

static LOCK: Mutex<()> = Mutex::new(());
const MAX_LOG: u64 = 1_000_000;

pub fn data_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("EXPLORER_RS_DATA") {
        return PathBuf::from(d);
    }
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("ExplorerRs")
}

pub fn write(msg: &str) {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = data_dir();
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("explorer.log");
    if std::fs::metadata(&path).map(|m| m.len() > MAX_LOG).unwrap_or(false) {
        let _ = std::fs::rename(&path, dir.join("explorer.old.log"));
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let _ = writeln!(f, "[{t}] [{}] {msg}", std::process::id());
    }
}

pub fn install_panic_hook(role: &'static str) {
    std::panic::set_hook(Box::new(move |info| {
        let bt = std::backtrace::Backtrace::force_capture();
        write(&format!("PANIQUE ({role}) {info}\n{bt}"));
    }));
}
