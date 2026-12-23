//! App log: stderr (debug builds have a console) and `%APPDATA%\mpvg\mpvg-windows.log`
//! (release builds have none). The file starts empty at each launch.

use std::io::Write as _;
use std::sync::Mutex;

static FILE: Mutex<Option<std::fs::File>> = Mutex::new(None);

#[macro_export]
macro_rules! app_log {
    ($($arg:tt)*) => {
        $crate::log::append(&format!($($arg)*))
    };
}

pub fn path() -> std::path::PathBuf {
    let mut p = dirs::config_dir().unwrap_or_else(|| std::path::PathBuf::from("."));
    p.push("mpvg");
    p.push("mpvg-windows.log");
    p
}

/// Opens (truncates) the log file
pub fn init() {
    let p = path();
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(f) = std::fs::File::create(&p) {
        *FILE.lock().unwrap() = Some(f);
    }
}

pub fn append(line: &str) {
    eprintln!("{line}");
    if let Ok(mut f) = FILE.lock() {
        if let Some(f) = f.as_mut() {
            let _ = writeln!(f, "{line}");
        }
    }
}

/// Folder of the running .exe (bundled tools live in `bin\` next to it)
pub fn app_dir() -> Option<std::path::PathBuf> {
    std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf()))
}
