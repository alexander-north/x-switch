//! Monitor input selection over DDC/CI.

use crate::win::from_wide;
use std::{io, mem, ptr};
use windows_sys::core::BOOL;
use windows_sys::Win32::Devices::Display::{
    DestroyPhysicalMonitors, GetNumberOfPhysicalMonitorsFromHMONITOR,
    GetPhysicalMonitorsFromHMONITOR, GetVCPFeatureAndVCPFeatureReply, SetVCPFeature,
    PHYSICAL_MONITOR,
};
use windows_sys::Win32::Foundation::{HANDLE, LPARAM, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    EnumDisplayDevicesW, EnumDisplayMonitors, GetMonitorInfoW, DISPLAY_DEVICEW, HDC, HMONITOR,
    MONITORINFO, MONITORINFOEXW,
};

/// VCP feature code for input source selection.
const INPUT_SELECT: u8 = 0x60;
/// Makes `EnumDisplayDevicesW` return the device interface path, which is stable across reboots.
const EDD_GET_DEVICE_INTERFACE_NAME: u32 = 1;

/// A monitor that can be addressed over DDC/CI for as long as its [`Monitors`] is alive.
pub struct Monitor {
    /// Device interface path, e.g. `\\?\DISPLAY#DELA198#...#{e6f07b5f-...}`.
    pub device: String,
    pub description: String,
    handle: HANDLE,
}

impl Monitor {
    /// The selected input, or `None` if the monitor did not answer.
    pub fn input(&self) -> Option<u8> {
        let (mut current, mut maximum) = (0u32, 0u32);
        // SAFETY: the handle is valid while the owning `Monitors` lives; out pointers are local.
        let ok = unsafe {
            GetVCPFeatureAndVCPFeatureReply(
                self.handle,
                INPUT_SELECT,
                ptr::null_mut(),
                &mut current,
                &mut maximum,
            )
        };
        // Some monitors report vendor bits in the high byte.
        (ok != 0).then_some((current & 0xff) as u8)
    }

    /// Ask the monitor to change input. `true` means the command was accepted, not completed.
    pub fn set_input(&self, input: u8) -> bool {
        // SAFETY: the handle is valid while the owning `Monitors` lives.
        unsafe { SetVCPFeature(self.handle, INPUT_SELECT, u32::from(input)) != 0 }
    }
}

/// The monitors Windows currently drives. Physical monitor handles are released on drop.
pub struct Monitors {
    list: Vec<Monitor>,
    groups: Vec<Vec<PHYSICAL_MONITOR>>,
}

impl Monitors {
    pub fn open() -> io::Result<Self> {
        unsafe extern "system" fn collect(
            monitor: HMONITOR,
            _dc: HDC,
            _rect: *mut RECT,
            list: LPARAM,
        ) -> BOOL {
            // SAFETY: `list` is the `Vec` passed to `EnumDisplayMonitors` below, which outlives
            // the enumeration and is not otherwise accessed during it.
            unsafe { (*(list as *mut Vec<HMONITOR>)).push(monitor) };
            1
        }
        let mut logical: Vec<HMONITOR> = Vec::new();
        // SAFETY: the callback only touches `logical`, passed through the LPARAM.
        let ok = unsafe {
            EnumDisplayMonitors(
                ptr::null_mut(),
                ptr::null(),
                Some(collect),
                &mut logical as *mut Vec<HMONITOR> as LPARAM,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }

        let mut monitors = Monitors {
            list: Vec::new(),
            groups: Vec::new(),
        };
        for handle in logical {
            // SAFETY: plain-data structs; every pointer refers to a correctly sized local.
            unsafe {
                let mut info: MONITORINFOEXW = mem::zeroed();
                info.monitorInfo.cbSize = mem::size_of::<MONITORINFOEXW>() as u32;
                if GetMonitorInfoW(handle, &mut info as *mut MONITORINFOEXW as *mut MONITORINFO)
                    == 0
                {
                    continue;
                }
                let mut device: DISPLAY_DEVICEW = mem::zeroed();
                device.cb = mem::size_of::<DISPLAY_DEVICEW>() as u32;
                if EnumDisplayDevicesW(
                    info.szDevice.as_ptr(),
                    0,
                    &mut device,
                    EDD_GET_DEVICE_INTERFACE_NAME,
                ) == 0
                {
                    continue;
                }
                let mut count = 0u32;
                if GetNumberOfPhysicalMonitorsFromHMONITOR(handle, &mut count) == 0 || count == 0 {
                    continue;
                }
                let mut physical: Vec<PHYSICAL_MONITOR> = vec![mem::zeroed(); count as usize];
                if GetPhysicalMonitorsFromHMONITOR(handle, count, physical.as_mut_ptr()) == 0 {
                    continue;
                }
                // A mirrored display has several physical monitors behind one device path, so
                // the path cannot tell them apart; only unambiguous monitors are offered.
                if count == 1 {
                    let description = physical[0].szPhysicalMonitorDescription;
                    monitors.list.push(Monitor {
                        device: from_wide(&device.DeviceID),
                        description: from_wide(&description),
                        handle: physical[0].hPhysicalMonitor,
                    });
                }
                monitors.groups.push(physical);
            }
        }
        Ok(monitors)
    }

    pub fn iter(&self) -> impl Iterator<Item = &Monitor> {
        self.list.iter()
    }

    pub fn find(&self, device: &str) -> Option<&Monitor> {
        self.list
            .iter()
            .find(|m| m.device.eq_ignore_ascii_case(device))
    }
}

impl Drop for Monitors {
    fn drop(&mut self) {
        for group in &self.groups {
            // SAFETY: each group came from `GetPhysicalMonitorsFromHMONITOR` and is freed once.
            unsafe { DestroyPhysicalMonitors(group.len() as u32, group.as_ptr()) };
        }
    }
}
