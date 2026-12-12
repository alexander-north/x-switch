//! Small Win32 helpers shared by the platform modules.

use std::path::{Path, PathBuf};
use std::{env, io, ptr};
use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND};
use windows_sys::Win32::System::Registry::{
    RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ,
};
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

pub const APP: &str = "x-switch";

/// NUL-terminated UTF-16 for passing to Win32.
pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

/// Text from a fixed-size or NUL-terminated UTF-16 buffer.
pub fn from_wide(buffer: &[u16]) -> String {
    let end = buffer
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..end])
}

fn dir(variable: &str) -> PathBuf {
    let base = env::var_os(variable).map_or_else(env::temp_dir, PathBuf::from);
    base.join(APP)
}

/// `%APPDATA%\x-switch`: settings the user edits.
pub fn config_dir() -> PathBuf {
    dir("APPDATA")
}

/// `%LOCALAPPDATA%\x-switch`: logs and generated reports.
pub fn data_dir() -> PathBuf {
    dir("LOCALAPPDATA")
}

/// Claim the per-session single-instance lock. `false` means another copy already runs.
/// The mutex is deliberately never closed: it must live as long as the process.
pub fn single_instance() -> bool {
    let name = wide(r"Local\x-switch");
    // SAFETY: `name` is NUL-terminated and outlives the call.
    unsafe {
        let handle = CreateMutexW(ptr::null(), 0, name.as_ptr());
        !handle.is_null() && GetLastError() != ERROR_ALREADY_EXISTS
    }
}

/// Open a file or folder with its default program.
pub fn open(path: &Path) {
    let (verb, target) = (wide("open"), wide(&path.to_string_lossy()));
    // SAFETY: both strings are NUL-terminated and outlive the call.
    unsafe {
        ShellExecuteW(
            ptr::null_mut(),
            verb.as_ptr(),
            target.as_ptr(),
            ptr::null(),
            ptr::null(),
            SW_SHOWNORMAL,
        );
    }
}

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

fn os_result(code: u32) -> io::Result<()> {
    match code {
        0 => Ok(()),
        code => Err(io::Error::from_raw_os_error(code as i32)),
    }
}

fn run_command() -> io::Result<String> {
    Ok(format!("\"{}\"", env::current_exe()?.display()))
}

/// Whether this executable is registered to start when the user signs in.
pub fn autostart_enabled() -> bool {
    let (key, value) = (wide(RUN_KEY), wide(APP));
    let mut buffer = [0u16; 1024];
    let mut bytes = (buffer.len() * 2) as u32;
    // SAFETY: the strings are NUL-terminated; `bytes` is the buffer's size in bytes.
    let code = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            ptr::null_mut(),
            buffer.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    // A copy registered from another location does not count: it would start that copy.
    code == 0 && run_command().is_ok_and(|expected| from_wide(&buffer) == expected)
}

/// Add or remove this executable from the user's sign-in programs.
pub fn set_autostart(enabled: bool) -> io::Result<()> {
    let (key, value) = (wide(RUN_KEY), wide(APP));
    if !enabled {
        // SAFETY: the strings are NUL-terminated.
        let code = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), value.as_ptr()) };
        return if code == ERROR_FILE_NOT_FOUND {
            Ok(())
        } else {
            os_result(code)
        };
    }
    let command = wide(&run_command()?);
    // SAFETY: the strings are NUL-terminated; the size is the data length in bytes.
    os_result(unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            value.as_ptr(),
            REG_SZ,
            command.as_ptr().cast(),
            (command.len() * 2) as u32,
        )
    })
}

pub fn dialog(title: &str, text: &str, confirm: bool) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        MessageBoxW, IDOK, MB_ICONINFORMATION, MB_OK, MB_OKCANCEL,
    };
    let (title, text) = (wide(title), wide(text));
    let buttons = if confirm { MB_OKCANCEL } else { MB_OK };
    // SAFETY: the strings live until the modal dialog closes.
    unsafe {
        MessageBoxW(
            ptr::null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            buttons | MB_ICONINFORMATION,
        ) == IDOK
    }
}
