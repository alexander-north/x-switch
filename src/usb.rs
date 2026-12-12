//! USB device presence, used to tell which computer the USB switch is pointing at.

use crate::win::{from_wide, wide};
use std::io;
use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
    CM_Get_Device_ID_ListW, CM_Get_Device_ID_List_SizeW, CM_Locate_DevNodeW,
    CM_GETIDLIST_FILTER_ENUMERATOR, CM_GETIDLIST_FILTER_PRESENT, CM_LOCATE_DEVNODE_NORMAL,
    CR_BUFFER_SMALL, CR_NO_SUCH_DEVNODE, CR_SUCCESS,
};

fn error(what: &str, code: u32) -> io::Error {
    io::Error::other(format!("{what} failed with CONFIGRET {code}"))
}

/// Whether the device with this instance ID is currently connected.
pub fn present(instance_id: &str) -> io::Result<bool> {
    let id = wide(instance_id);
    let mut node = 0u32;
    // SAFETY: `id` is NUL-terminated and outlives the call.
    match unsafe { CM_Locate_DevNodeW(&mut node, id.as_ptr(), CM_LOCATE_DEVNODE_NORMAL) } {
        CR_SUCCESS => Ok(true),
        CR_NO_SUCH_DEVNODE => Ok(false),
        code => Err(error("CM_Locate_DevNodeW", code)),
    }
}

/// Whether any of the given devices is connected.
pub fn any_present(instance_ids: &[String]) -> io::Result<bool> {
    for id in instance_ids {
        if present(id)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Instance IDs of every connected USB device.
pub fn connected() -> io::Result<Vec<String>> {
    let filter = wide("USB");
    let flags = CM_GETIDLIST_FILTER_ENUMERATOR | CM_GETIDLIST_FILTER_PRESENT;
    // The list can grow between sizing and reading, so retry a few times.
    for _ in 0..4 {
        let mut len = 0u32;
        // SAFETY: `filter` is NUL-terminated; `len` is a valid out pointer.
        let code = unsafe { CM_Get_Device_ID_List_SizeW(&mut len, filter.as_ptr(), flags) };
        if code != CR_SUCCESS {
            return Err(error("CM_Get_Device_ID_List_SizeW", code));
        }
        let mut buffer = vec![0u16; len as usize];
        // SAFETY: `buffer` holds exactly `len` UTF-16 units.
        let code =
            unsafe { CM_Get_Device_ID_ListW(filter.as_ptr(), buffer.as_mut_ptr(), len, flags) };
        match code {
            CR_SUCCESS => {
                let mut ids: Vec<String> = buffer
                    .split(|&unit| unit == 0)
                    .filter(|id| !id.is_empty())
                    .map(from_wide)
                    .collect();
                ids.sort();
                return Ok(ids);
            }
            CR_BUFFER_SMALL => continue,
            code => return Err(error("CM_Get_Device_ID_ListW", code)),
        }
    }
    Err(io::Error::other("USB device list kept changing"))
}

fn disappeared<'a>(before: &'a [String], after: &[String]) -> Vec<&'a str> {
    before
        .iter()
        .filter(|id| !after.iter().any(|new| id.eq_ignore_ascii_case(new)))
        .map(String::as_str)
        .collect()
}

/// Run on a separate thread so the second sample needs no mouse or keyboard on this PC.
pub fn compare_snapshots() -> io::Result<()> {
    use crate::win;
    use std::fmt::Write;
    let prompt = "Start with the USB switch on this PC.\n\n\
        Click OK, then switch to the other computer within 10 seconds. \
        Leave it there for at least 15 seconds before switching back to see the results.";
    if !win::dialog("Find USB switch", prompt, true) {
        return Ok(());
    }
    let before = connected()?;
    std::thread::sleep(std::time::Duration::from_secs(12));
    let after = connected()?;
    let ids = disappeared(&before, &after);
    let mut report = String::from("USB devices that disappeared\r\n\r\n");
    if ids.is_empty() {
        report.push_str(
            "No devices disappeared. Try again, starting with the switch on this PC.\r\n",
        );
    } else {
        report.push_str("Choose one hub that consistently disappears. Other disconnected devices can also appear here.\r\n\
            Replace the usb_devices line in config.toml with one matching line below.\r\n\r\n");
        for id in ids {
            let _ = write!(report, "usb_devices = ['{id}']\r\n");
        }
    }
    let dir = win::data_dir();
    std::fs::create_dir_all(&dir)?;
    let path = dir.join("usb-comparison.txt");
    std::fs::write(&path, report)?;
    win::open(&path);
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn comparison_ignores_arrivals_order_and_case() {
        let before = ["usb1".into(), "usb2".into(), "usb3".into()];
        let after = ["USB3".into(), "usb4".into(), "usb1".into()];
        assert_eq!(super::disappeared(&before, &after), ["usb2"]);
        assert!(super::disappeared(&before, &before).is_empty());
    }
}
