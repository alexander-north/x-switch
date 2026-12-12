//! A small append-only log file, since a tray app has no console to report to.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use windows_sys::Win32::System::SystemInformation::GetLocalTime;

/// Size at which the log is moved aside before the next entry.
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
    *FILE.lock().unwrap_or_else(|e| e.into_inner()) = open(&path);
}

fn open(path: &Path) -> Option<File> {
    OpenOptions::new().create(true).append(true).open(path).ok()
}

fn rotate(path: &Path, file: &mut Option<File>) {
    if file
        .as_ref()
        .is_some_and(|f| f.metadata().is_ok_and(|m| m.len() >= ROTATE_AT))
    {
        *file = None;
        let _ = fs::rename(path, path.with_extension("log.1"));
    }
    if file.is_none() {
        *file = open(path);
    }
}

pub fn write(message: &str) {
    // SAFETY: SYSTEMTIME is plain data and GetLocalTime fills in the valid out pointer.
    let t = unsafe {
        let mut time = std::mem::zeroed();
        GetLocalTime(&mut time);
        time
    };
    let mut guard = FILE.lock().unwrap_or_else(|e| e.into_inner());
    if guard.is_none() {
        return;
    }
    rotate(&path(), &mut guard);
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

#[test]
fn rotates_without_restarting() {
    let dir = crate::test_dir("log");
    let path = dir.join("test.log");
    let mut file = open(&path);
    file.as_mut()
        .unwrap()
        .write_all(&vec![0; ROTATE_AT as usize])
        .unwrap();
    rotate(&path, &mut file);
    file.unwrap().write_all(b"new").unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"new");
    assert_eq!(
        fs::metadata(path.with_extension("log.1")).unwrap().len(),
        ROTATE_AT
    );
    fs::remove_dir_all(dir).unwrap();
}
