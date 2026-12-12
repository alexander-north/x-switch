//! Win32 callbacks only wake the worker. Device presence still comes from Configuration Manager.
use crate::{log, worker::Command};
use std::ffi::c_void;
use std::sync::{
    atomic::{AtomicU32, Ordering},
    mpsc::Sender,
    OnceLock,
};
use std::{mem, ptr};
use windows_sys::Win32::{
    Devices::{DeviceAndDriverInstallation::*, Usb::GUID_DEVINTERFACE_USB_DEVICE},
    System::Power::{
        PowerRegisterSuspendResumeNotification, PowerUnregisterSuspendResumeNotification,
        DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS,
    },
    UI::WindowsAndMessaging::{
        DEVICE_NOTIFY_CALLBACK, PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMESUSPEND, PBT_APMSUSPEND,
    },
};

// One tray per process. Callbacks never borrow a worker stack or use a freed context.
static SENDER: OnceLock<Sender<Command>> = OnceLock::new();
// Low bit marks suspension. A changed generation invalidates even an in-flight pass.
static POWER: AtomicU32 = AtomicU32::new(0);
pub fn power() -> u32 {
    POWER.load(Ordering::Acquire)
}

fn wake() {
    if let Some(sender) = SENDER.get() {
        let _ = sender.send(Command::Wake);
    }
}

unsafe extern "system" fn usb_changed(
    _: HCMNOTIFICATION,
    _: *const c_void,
    _: CM_NOTIFY_ACTION,
    _: *const CM_NOTIFY_EVENT_DATA,
    _: u32,
) -> u32 {
    wake();
    0
}
unsafe extern "system" fn power_changed(_: *const c_void, event: u32, _: *const c_void) -> u32 {
    match event {
        PBT_APMSUSPEND => {
            POWER.fetch_or(1, Ordering::Release);
        }
        PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND => {
            let _ = POWER.fetch_update(Ordering::AcqRel, Ordering::Acquire, |old| {
                Some((old & !1).wrapping_add(2))
            });
        }
        _ => return 0,
    }
    wake();
    0
}

pub struct Notifications {
    usb: HCMNOTIFICATION,
    power: *mut c_void,
}

impl Notifications {
    pub fn register(sender: Sender<Command>) -> Self {
        let _ = SENDER.set(sender);
        let mut filter = CM_NOTIFY_FILTER {
            cbSize: mem::size_of::<CM_NOTIFY_FILTER>() as u32,
            FilterType: CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE,
            ..Default::default()
        };
        filter.u.DeviceInterface.ClassGuid = GUID_DEVINTERFACE_USB_DEVICE;
        let mut usb = ptr::null_mut();
        // SAFETY: the filter and output live through registration. No callback uses context.
        let code =
            unsafe { CM_Register_Notification(&filter, ptr::null(), Some(usb_changed), &mut usb) };
        if code != CR_SUCCESS {
            log!("USB notifications unavailable ({code}), using fast polling");
            usb = ptr::null_mut();
        }
        let mut params = DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS {
            Callback: Some(power_changed),
            Context: ptr::null_mut(),
        };
        let mut power = ptr::null_mut();
        // SAFETY: DEVICE_NOTIFY_CALLBACK takes a pointer to these parameters and copies them.
        let code = unsafe {
            PowerRegisterSuspendResumeNotification(
                DEVICE_NOTIFY_CALLBACK,
                ptr::from_mut(&mut params).cast(),
                &mut power,
            )
        };
        if code != 0 {
            log!("Power notifications unavailable ({code}), watching for long polling gaps");
            power = ptr::null_mut();
        }
        Self { usb, power }
    }
    pub fn listens_for_usb(&self) -> bool {
        !self.usb.is_null()
    }
}

impl Drop for Notifications {
    fn drop(&mut self) {
        // SAFETY: called once on the tray thread for each successful registration.
        unsafe {
            if !self.usb.is_null() {
                CM_Unregister_Notification(self.usb);
            }
            if !self.power.is_null() {
                PowerUnregisterSuspendResumeNotification(self.power as isize);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn register_and_release_windows_callbacks() {
        let (tx, _rx) = std::sync::mpsc::channel();
        let notifications = super::Notifications::register(tx);
        assert!(notifications.listens_for_usb());
        assert!(!notifications.power.is_null());
    }
}
