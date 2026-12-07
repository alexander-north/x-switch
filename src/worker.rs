//! The background thread: watches the USB switch and moves the monitors.

use crate::config::Config;
use crate::core::{Outcome, Router, Side};
use crate::ddc::Monitors;
use crate::{log, usb, win};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};
use std::{fs, io, panic, thread};

/// How often the USB switch is checked.
const POLL: Duration = Duration::from_millis(400);
/// Polls between checks of the config file's modification time.
const CONFIG_CHECK_EVERY: u32 = 5;

pub enum Command {
    Switch(Side),
    Quit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Idle,
    Switching,
    Verified,
    Failed,
}

/// What the tray shows. Written by the worker, read by the UI thread.
#[derive(Clone, Debug, PartialEq)]
pub struct Status {
    pub other_name: String,
    /// Set while the app cannot work, e.g. the config file is incomplete.
    pub problem: Option<String>,
    pub side: Option<Side>,
    pub phase: Phase,
}

impl Status {
    pub fn new() -> Self {
        Status {
            other_name: "the other computer".into(),
            problem: None,
            side: None,
            phase: Phase::Idle,
        }
    }

    pub fn name(&self, side: Side) -> &str {
        match side {
            Side::Pc => "this PC",
            Side::Other => &self.other_name,
        }
    }

    pub fn text(&self) -> String {
        if let Some(problem) = &self.problem {
            return problem.clone();
        }
        match (self.side, self.phase) {
            (Some(side), Phase::Switching) => format!("Switching to {}…", self.name(side)),
            (Some(side), Phase::Verified) => format!("Monitors on {}", self.name(side)),
            (Some(side), Phase::Failed) => format!("Could not switch to {}", self.name(side)),
            _ => "Waiting for the USB switch".into(),
        }
    }

    pub fn healthy(&self) -> bool {
        self.problem.is_none() && self.phase != Phase::Failed
    }
}

pub type Shared = Arc<Mutex<Status>>;

fn update(shared: &Shared, change: impl FnOnce(&mut Status)) {
    change(&mut shared.lock().unwrap_or_else(|e| e.into_inner()));
}

pub fn config_path() -> PathBuf {
    win::config_dir().join("config.toml")
}

/// Create the config file from the template if there is none yet.
pub fn ensure_config() {
    let path = config_path();
    if path.exists() {
        return;
    }
    let written = path
        .parent()
        .map_or(Ok(()), fs::create_dir_all)
        .and_then(|()| fs::write(&path, crate::config::TEMPLATE));
    match written {
        Ok(()) => log!("Created {}", path.display()),
        Err(error) => log!("Could not create {}: {error}", path.display()),
    }
}

pub fn input_name(code: u8) -> String {
    match code {
        0x0F => "DisplayPort 1".into(),
        0x10 => "DisplayPort 2".into(),
        0x11 => "HDMI 1".into(),
        0x12 => "HDMI 2".into(),
        0x1B => "USB-C".into(),
        code => format!("input 0x{code:02X}"),
    }
}

/// Run the worker until told to quit. A panic is logged and the worker restarts, so a bug
/// cannot leave a healthy-looking tray icon with nothing behind it.
pub fn run(commands: Receiver<Command>, shared: Shared) {
    loop {
        let attempt = panic::catch_unwind(panic::AssertUnwindSafe(|| watch(&commands, &shared)));
        if attempt.is_ok() {
            return;
        }
        update(&shared, |s| {
            s.problem = Some("Internal error; restarting (see log)".into())
        });
        thread::sleep(Duration::from_secs(5));
    }
}

struct Loaded {
    config: Config,
    router: Router,
}

fn watch(commands: &Receiver<Command>, shared: &Shared) {
    let path = config_path();
    let mut stamp: Option<io::Result<SystemTime>> = None;
    let mut loaded: Option<Loaded> = None;
    let mut ticks = 0u32;
    log!("Listening for the USB switch");
    loop {
        let requested = match commands.recv_timeout(POLL) {
            Ok(Command::Switch(side)) => Some(side),
            Ok(Command::Quit) | Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => None,
        };

        if ticks.is_multiple_of(CONFIG_CHECK_EVERY) {
            reload_if_changed(&path, &mut stamp, &mut loaded, shared);
        }
        ticks = ticks.wrapping_add(1);
        let Some(Loaded { config, router }) = loaded.as_mut() else {
            continue;
        };

        match usb::any_present(&config.usb_devices) {
            Ok(present) => {
                if router.usb_present() != Some(present) {
                    log!(
                        "USB switch is on {}",
                        if present {
                            "this PC"
                        } else {
                            &config.other_name
                        }
                    );
                }
                router.observe_usb(present, Instant::now());
            }
            Err(error) => {
                log!("Could not check the USB switch: {error}");
                thread::sleep(Duration::from_secs(2));
            }
        }
        if let Some(side) = requested {
            log!("Switch to {} requested from the menu", name(config, side));
            router.request(side, Instant::now());
        }

        let Some(attempt) = router.poll(Instant::now()) else {
            continue;
        };
        if attempt.first {
            update(shared, |s| {
                s.side = Some(attempt.side);
                s.phase = Phase::Switching;
            });
        }
        let verified = route(config, attempt.side, attempt.write);
        match router.report(verified, Instant::now()) {
            Outcome::Verified => {
                log!("Verified all monitors on {}", name(config, attempt.side));
                update(shared, |s| s.phase = Phase::Verified);
            }
            Outcome::Retrying => {}
            Outcome::GaveUp => {
                log!(
                    "Could not verify all monitors on {}; waiting for the next switch",
                    name(config, attempt.side)
                );
                update(shared, |s| s.phase = Phase::Failed);
            }
        }
    }
}

fn name(config: &Config, side: Side) -> &str {
    match side {
        Side::Pc => "this PC",
        Side::Other => &config.other_name,
    }
}

fn reload_if_changed(
    path: &Path,
    stamp: &mut Option<io::Result<SystemTime>>,
    loaded: &mut Option<Loaded>,
    shared: &Shared,
) {
    let current = fs::metadata(path).and_then(|m| m.modified());
    let unchanged = match (&*stamp, &current) {
        (Some(Ok(old)), Ok(new)) => old == new,
        (Some(Err(_)), Err(_)) => true,
        _ => false,
    };
    if unchanged {
        return;
    }
    *stamp = Some(current);
    let parsed = fs::read_to_string(path)
        .map_err(|e| format!("cannot read config: {e}"))
        .and_then(|text| Config::parse(&text));
    match parsed {
        Ok(config) => {
            log!(
                "Configuration loaded: {} monitor(s), {} USB device ID(s)",
                config.monitors.len(),
                config.usb_devices.len()
            );
            update(shared, |s| {
                *s = Status::new();
                s.other_name = config.other_name.clone();
            });
            *loaded = Some(Loaded {
                config,
                router: Router::new(),
            });
        }
        Err(error) => {
            log!("Configuration problem: {error}");
            update(shared, |s| {
                *s = Status::new();
                s.problem = Some(format!("Config needs attention: {error}"));
            });
            *loaded = None;
        }
    }
}

/// One pass over the configured monitors. Returns whether all of them are on the target input.
fn route(config: &Config, side: Side, write: bool) -> bool {
    let monitors = match Monitors::open() {
        Ok(monitors) => monitors,
        Err(error) => {
            log!("Could not list monitors: {error}");
            return false;
        }
    };
    let mut verified = 0;
    for (wanted, (device, target)) in config.monitors.iter().zip(config.targets(side)) {
        let Some(monitor) = monitors.find(device) else {
            if !write {
                log!("{}: not found among the connected monitors", wanted.name);
            }
            continue;
        };
        let current = monitor.input();
        if current == Some(target) {
            verified += 1;
        } else if write {
            let accepted = monitor.set_input(target);
            log!(
                "{} -> {}: command {}",
                wanted.name,
                input_name(target),
                if accepted { "accepted" } else { "failed" }
            );
        } else {
            log!(
                "{}: still on {}",
                wanted.name,
                current.map_or_else(|| "an unknown input (no reply)".into(), input_name)
            );
        }
    }
    verified == config.monitors.len()
}

/// Write a report of the monitors and USB devices Windows can see, for filling in the config.
pub fn write_detected_report() -> io::Result<PathBuf> {
    let mut text = String::from(
        "x-switch: detected devices\r\n\r\n\
         MONITORS (copy `device` into a [[monitors]] section)\r\n\r\n",
    );
    let monitors = Monitors::open()?;
    for monitor in monitors.iter() {
        let input = monitor.input().map_or_else(
            || "no DDC/CI reply (enable DDC/CI in the monitor's menu)".into(),
            |code| format!("0x{code:02X} ({})", input_name(code)),
        );
        let _ = write!(
            text,
            "{}\r\n  device = '{}'\r\n  current input = {input}\r\n\r\n",
            monitor.description, monitor.device
        );
    }
    if monitors.iter().next().is_none() {
        text.push_str("(none found)\r\n\r\n");
    }
    text.push_str(
        "USB DEVICES CONNECTED NOW\r\n\
         To find the switch, open this report once with the switch on this PC and once with it\r\n\
         on the other computer. The IDs that disappear belong to the switch; one is enough.\r\n\r\n",
    );
    for id in usb::connected()? {
        let _ = write!(text, "'{id}'\r\n");
    }
    let path = win::data_dir().join("detected-devices.txt");
    fs::create_dir_all(win::data_dir())?;
    fs::write(&path, text)?;
    Ok(path)
}
