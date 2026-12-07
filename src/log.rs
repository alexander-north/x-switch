//! A small append-only log file, since a tray app has no console to report to.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use windows_sys::Win32::System::SystemInformation::GetLocalTime;

/// Size at which the log is moved aside when the app starts.
const ROTATE_AT: u64 = 256 * 1024;

static FILE: Mutex<Option<File>> = Mutex::new(None);

pub fn path() -> PathBuf {
    crate::win::data_dir().join("x-switch.log")
}

/// Open the log, keeping one previous file. Failure only means nothing is logged.
pub fn init() {
    let path = path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if fs::metadata(&path).is_ok_and(|m| m.len() > ROTATE_AT) {
        let _ = fs::rename(&path, Path::new(&path).with_extension("log.1"));
    }
    let file = OpenOptions::new().create(true).append(true).open(&path);
    *FILE.lock().unwrap_or_else(|e| e.into_inner()) = file.ok();
}

pub fn write(message: &str) {
    // SAFETY: SYSTEMTIME is plain data and GetLocalTime fills in the valid out pointer.
    let t = unsafe {
        let mut time = std::mem::zeroed();
        GetLocalTime(&mut time);
        time
    };
    let mut guard = FILE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(file) = guard.as_mut() {
        let _ = writeln!(
            file,
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02} {message}",
            t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
        );
    }
}

#[macro_export]
macro_rules! log {
    ($($arg:tt)*) => { $crate::log::write(&format!($($arg)*)) };
}
