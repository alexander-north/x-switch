//! Monitor input selection over DDC/CI.

use crate::core::MonitorControl;
use crate::win::from_wide;
use std::{io, mem, ptr};
use windows_sys::core::BOOL;
use windows_sys::Win32::Devices::Display::{
    DestroyPhysicalMonitor, GetNumberOfPhysicalMonitorsFromHMONITOR,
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

/// Sole owner of one physical monitor handle.
pub struct Monitor {
    /// Device interface path, e.g. `\\?\DISPLAY#DELA198#...#{e6f07b5f-...}`.
    pub device: String,
    pub description: String,
    handle: HANDLE,
}

// SAFETY: This is an opaque physical monitor handle, not a window or a device
// context. It can move to a worker thread. It is never cloned or shared (no Sync).
unsafe impl Send for Monitor {}

impl Drop for Monitor {
    fn drop(&mut self) {
        // SAFETY: This handle came from GetPhysicalMonitorsFromHMONITOR and is closed once.
        unsafe { DestroyPhysicalMonitor(self.handle) };
    }
}

impl MonitorControl for Monitor {
    /// The selected input, or `None` if the monitor did not answer.
    fn input(&self) -> Option<u8> {
        let (mut current, mut maximum) = (0u32, 0u32);
        // SAFETY: self owns the handle and the out pointers are local.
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
    fn set_input(&self, input: u8) -> bool {
        // SAFETY: self owns the handle for the duration of the call.
        unsafe { SetVCPFeature(self.handle, INPUT_SELECT, u32::from(input)) != 0 }
    }
}

/// The monitors Windows currently drives.
#[derive(Default)]
pub struct Monitors {
    list: Vec<Monitor>,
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

        let mut monitors = Monitors::default();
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
                // One device path cannot distinguish the panels of a mirrored display.
                let mut count = 0u32;
                if GetNumberOfPhysicalMonitorsFromHMONITOR(handle, &mut count) == 0 || count != 1 {
                    continue;
                }
                let mut physical: PHYSICAL_MONITOR = mem::zeroed();
                if GetPhysicalMonitorsFromHMONITOR(handle, 1, &mut physical) == 0 {
                    continue;
                }
                let description = physical.szPhysicalMonitorDescription;
                monitors.list.push(Monitor {
                    device: from_wide(&device.DeviceID),
                    description: from_wide(&description),
                    handle: physical.hPhysicalMonitor,
                });
            }
        }
        Ok(monitors)
    }

    pub fn iter(&self) -> impl Iterator<Item = &Monitor> {
        self.list.iter()
    }

    pub fn take(&mut self, device: &str) -> Option<Monitor> {
        let index = self
            .list
            .iter()
            .position(|m| m.device.eq_ignore_ascii_case(device))?;
        Some(self.list.swap_remove(index))
    }
}
