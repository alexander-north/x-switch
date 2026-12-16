//! The background thread: watches the USB switch and moves the monitors.

use crate::config::Config;
use crate::core::{Attempt, MonitorControl, MonitorRetry, Outcome, Router, Side};
use crate::ddc::Monitors;
use crate::{events, log, usb, win};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};
use std::{fs, io, panic, thread};

const FAST_POLL: Duration = Duration::from_millis(400);
const CONFIG_INTERVAL: Duration = Duration::from_secs(2);

pub enum Command {
    Wake,
    Detect(std::sync::mpsc::Sender<Inventory>),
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
    pub config_error: Option<String>,
    pub configured: bool,
    pub usb_error: bool,
    pub usb_present: Option<bool>,
    pub monitor_count: usize,
    pub monitors: Vec<MonitorStatus>,
    pub side: Option<Side>,
    pub phase: Phase,
}

impl Status {
    pub fn new() -> Self {
        Status {
            other_name: "the other computer".into(),
            config_error: None,
            configured: false,
            usb_error: false,
            usb_present: None,
            monitor_count: 0,
            monitors: Vec::new(),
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
        if let Some(problem) = &self.config_error {
            return problem.clone();
        }
        if self.usb_error {
            return "USB detection failed, retrying".into();
        }
        match (self.side, self.phase) {
            (Some(side), Phase::Switching) => format!("Switching to {}…", self.name(side)),
            (Some(side), Phase::Verified) => format!("Monitors on {}", self.name(side)),
            (Some(side), Phase::Failed) => format!("Could not switch to {}", self.name(side)),
            _ => "Waiting for the USB switch".into(),
        }
    }

    pub fn healthy(&self) -> bool {
        self.config_error.is_none() && !self.usb_error && self.phase != Phase::Failed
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
pub fn run(commands: Receiver<Command>, shared: Shared, notifications: bool) {
    loop {
        let attempt = panic::catch_unwind(panic::AssertUnwindSafe(|| {
            watch(&commands, &shared, notifications)
        }));
        if attempt.is_ok() {
            return;
        }
        update(&shared, |s| {
            *s = Status::new();
            s.config_error = Some("Internal error; restarting (see log)".into())
        });
        thread::sleep(Duration::from_secs(5));
    }
}

struct Loaded {
    config: Config,
    router: Router,
    retries: Vec<MonitorRetry>,
    last_inputs: Vec<Option<u8>>,
    started: Instant,
}

fn watch(commands: &Receiver<Command>, shared: &Shared, notifications: bool) {
    let path = config_path();
    let mut stamp = None;
    let mut loaded: Option<Loaded> = None;
    let mut next_config = Instant::now();
    let mut power = events::power();
    let mut settle_until = Instant::now();
    let mut wait = Duration::ZERO;
    let mut usb_failed = false;
    log!("Listening for the USB switch (notifications: {notifications})");
    loop {
        let waiting_since = SystemTime::now();
        let command = match commands.recv_timeout(wait) {
            Ok(Command::Quit) | Err(RecvTimeoutError::Disconnected) => return,
            Ok(cmd) => Some(cmd),
            Err(RecvTimeoutError::Timeout) => None,
        };
        let now = Instant::now();
        let current_power = events::power();
        if power != current_power
            || waiting_since
                .elapsed()
                .is_ok_and(|gap| gap > Duration::from_secs(10))
        {
            power = current_power;
            log!("Power transition or long gap, clearing pending switches");
            if let Some(state) = loaded.as_mut() {
                state.reset(shared);
            }
            settle_until = now + Duration::from_secs(3);
        }
        wait = CONFIG_INTERVAL;
        if power & 1 != 0 {
            continue;
        }
        if now >= next_config {
            reload_if_changed(&path, &mut stamp, &mut loaded, shared);
            next_config = now + CONFIG_INTERVAL;
        }
        if let Some(Command::Detect(reply)) = command {
            let _ = reply.send(detect(loaded.as_ref().map(|state| &state.config)));
            wait = Duration::ZERO;
            continue;
        }
        let Some(state) = loaded.as_mut() else {
            continue;
        };
        let manual = if let Some(Command::Switch(side)) = command {
            Some(side)
        } else {
            None
        };
        let now = Instant::now();
        if now < settle_until && manual.is_none() {
            wait = settle_until - now;
            continue;
        }
        if manual.is_some() {
            settle_until = now;
        }
        match usb::any_present(&state.config.usb_devices) {
            Ok(present) => {
                if usb_failed {
                    log!("USB detection recovered");
                    usb_failed = false;
                    update(shared, |s| s.usb_error = false);
                }
                if state.router.usb_present() != Some(present) {
                    update(shared, |s| s.usb_present = Some(present));
                    log!("USB switch {}", if present { "present" } else { "absent" });
                }
                state.router.observe_usb(present, Instant::now());
            }
            Err(error) => {
                if !usb_failed {
                    log!("Could not check the USB switch: {error}");
                    usb_failed = true;
                }
                update(shared, |s| s.usb_error = true);
                state.router.usb_error();
            }
        }
        if let Some(side) = manual {
            log!(
                "Switch to {} requested from the menu",
                name(&state.config, side)
            );
            state.router.request(side, Instant::now());
        }
        if let Some(attempt) = state.router.poll(Instant::now()) {
            state.perform(attempt, shared, power);
        }
        let now = Instant::now();
        // A removal notification can precede removal of the device node.
        if !notifications || matches!(command, Some(Command::Wake)) || usb_failed {
            wait = FAST_POLL;
        }
        wait = wait.min(next_config.saturating_duration_since(now));
        if let Some(due) = state.router.next_due() {
            wait = wait.min(due.saturating_duration_since(now));
        }
    }
}

impl Loaded {
    fn reset(&mut self, shared: &Shared) {
        self.router = Router::new();
        update(shared, |s| {
            s.usb_present = None;
            s.side = None;
            s.phase = Phase::Idle;
            s.monitors.clear();
        });
    }

    fn perform(&mut self, attempt: Attempt, shared: &Shared, power: u32) {
        if attempt.first {
            self.started = Instant::now();
            self.retries.fill(MonitorRetry::default());
            update(shared, |s| {
                s.side = Some(attempt.side);
                s.phase = Phase::Switching;
                s.monitors.clear();
            });
        }
        let details = route(self, attempt, power);
        if events::power() != power {
            return;
        }
        let verified =
            details.len() == self.config.monitors.len() && details.iter().all(|m| m.verified);
        let phase = match self.router.report(verified, Instant::now()) {
            Outcome::Verified => {
                log!(
                    "Verified all monitors on {} in {} ms",
                    name(&self.config, attempt.side),
                    self.started.elapsed().as_millis()
                );
                Phase::Verified
            }
            Outcome::Retrying => Phase::Switching,
            Outcome::GaveUp => {
                log!(
                    "Could not verify all monitors on {}",
                    name(&self.config, attempt.side)
                );
                Phase::Failed
            }
        };
        update(shared, |s| {
            s.phase = phase;
            s.monitors = details;
        });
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
    stamp: &mut Option<SystemTime>,
    loaded: &mut Option<Loaded>,
    shared: &Shared,
) {
    let modified = fs::metadata(path).and_then(|m| m.modified()).ok();
    if modified.is_some() && *stamp == modified {
        return;
    }
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) => {
            if error.kind() == io::ErrorKind::NotFound {
                *loaded = None;
                update(shared, |s| {
                    if s.configured {
                        *s = Status::new()
                    }
                });
            }
            // A writer may hold the file exclusively. Retry even without another mtime change.
            *stamp = None;
            let message = format!("Cannot read config ({error}), retrying");
            update(shared, |s| {
                if s.config_error.as_ref() != Some(&message) {
                    log!("{message}");
                }
                s.config_error = Some(message);
            });
            return;
        }
    };
    *stamp = modified;
    match Config::parse(&text) {
        Ok(config) => {
            if loaded.as_ref().is_some_and(|old| old.config == config) {
                update(shared, |s| s.config_error = None);
                return;
            }
            log!(
                "Configuration loaded: {} monitor(s), {} USB device ID(s)",
                config.monitors.len(),
                config.usb_devices.len()
            );
            update(shared, |s| {
                *s = Status::new();
                s.other_name = config.other_name.clone();
                s.configured = true;
                s.monitor_count = config.monitors.len();
            });
            *loaded = Some(Loaded {
                retries: vec![MonitorRetry::default(); config.monitors.len()],
                last_inputs: vec![None; config.monitors.len()],
                started: Instant::now(),
                config,
                router: Router::new(),
            });
        }
        Err(error) => {
            log!("Configuration problem: {error}");
            update(shared, |s| {
                *s = Status::new();
                s.config_error = Some(format!("Config needs attention: {error}"));
            });
            *loaded = None;
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MonitorStatus {
    pub text: String,
    pub verified: bool,
    pub name: String,
    pub input: String,
}

fn route(state: &mut Loaded, attempt: Attempt, power: u32) -> Vec<MonitorStatus> {
    let mut monitors = Monitors::open()
        .inspect_err(|error| log!("Could not list monitors: {error}"))
        .unwrap_or_default();
    let scanned = Instant::now();
    let targets = state.config.targets(attempt.side);
    let jobs = targets
        .iter()
        .map(|&(device, target)| (monitors.take(device), target));
    let readings = attempt.run(jobs, &mut state.retries, || events::power() == power);
    if events::power() != power {
        return Vec::new();
    }
    let mut results = Vec::new();
    for (index, ((wanted, (_, target)), reading)) in state
        .config
        .monitors
        .iter()
        .zip(targets)
        .zip(readings)
        .enumerate()
    {
        let input = reading.as_ref().and_then(|r| r.input);
        let verified = input == Some(target);
        let current = match (&reading, input) {
            (_, Some(code)) => format!("{} (0x{code:02X})", input_name(code)),
            (None, _) => "not found".into(),
            _ => "no DDC/CI reply".into(),
        };
        let mut text = format!("{}: {}", wanted.name, current);
        if let Some(code) = input {
            state.last_inputs[index] = Some(code);
        } else if let Some(code) = state.last_inputs[index] {
            let _ = write!(text, " (last read {})", input_name(code));
        }
        if verified {
            text.push_str(" — verified");
        } else {
            let _ = write!(text, " — wanted {}", input_name(target));
            if let Some(accepted) = reading.as_ref().and_then(|r| r.accepted) {
                text.push_str(if accepted {
                    " (command accepted)"
                } else {
                    " (command failed)"
                });
            }
        }
        let (read_ms, pass_ms, finished) = reading.map_or((0, 0, scanned), |r| {
            (r.read_time.as_millis(), r.pass_time.as_millis(), r.finished)
        });
        log!(
            "{text}, read {read_ms} ms, pass {pass_ms} ms, elapsed {} ms",
            (finished - state.started).as_millis()
        );
        results.push(MonitorStatus {
            text,
            verified,
            name: wanted.name.clone(),
            input: input.map(input_name).unwrap_or(current),
        });
    }
    results
}

pub struct Display {
    pub description: String,
    pub device: String,
    pub input: Option<u8>,
}

pub struct Inventory {
    pub displays: io::Result<Vec<Display>>,
    pub usb: io::Result<Vec<String>>,
}

// Serialize DDC reads with switching. A failed display scan must not hide USB results.
fn detect(config: Option<&Config>) -> Inventory {
    let displays = Monitors::open().map(|monitors| {
        monitors
            .iter()
            .map(|m| Display {
                description: config
                    .and_then(|c| {
                        c.monitors
                            .iter()
                            .find(|item| item.device.eq_ignore_ascii_case(&m.device))
                    })
                    .map_or_else(|| m.description.clone(), |item| item.name.clone()),
                device: m.device.clone(),
                input: m.input(),
            })
            .collect()
    });
    Inventory {
        displays,
        usb: usb::connected(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt;

    const VALID: &str =
        "usb_devices=['id']\n[[monitors]]\nname='m'\ndevice='d'\npc_input=15\nother_input=18";

    #[test]
    #[ignore = "requires a configured desk with the switch and displays on this PC"]
    fn read_only_desk_check() {
        let shared = Arc::new(Mutex::new(Status::new()));
        let mut loaded = None;
        reload_if_changed(&config_path(), &mut None, &mut loaded, &shared);
        let mut state = loaded.unwrap();
        assert!(usb::any_present(&state.config.usb_devices).unwrap());
        let inventory = detect(Some(&state.config));
        let connected = inventory.usb.unwrap();
        let displays = inventory.displays.unwrap();
        println!(
            "Devices found {} monitors and {} USB devices",
            displays.len(),
            connected.len()
        );
        assert!(state
            .config
            .usb_devices
            .iter()
            .any(|id| connected.iter().any(|other| other.eq_ignore_ascii_case(id))));
        for m in &state.config.monitors {
            assert!(displays.iter().any(|d| d.description == m.name
                && d.input == Some(m.pc_input)
                && d.device.eq_ignore_ascii_case(&m.device)));
        }
        let attempt = Attempt {
            side: Side::Pc,
            write: false,
            first: false,
        };
        let start = Instant::now();
        let details = route(&mut state, attempt, events::power());
        println!("Read-only pass took {} ms", start.elapsed().as_millis());
        assert_eq!(details.len(), state.config.monitors.len());
        for detail in details {
            println!("{}", detail.text);
            assert!(detail.verified);
        }
    }

    #[test]
    fn transient_lock_retries_without_another_edit() {
        let dir = crate::test_dir("reload");
        let path = dir.join("config.toml");
        fs::write(&path, VALID).unwrap();
        let shared = Arc::new(Mutex::new(Status::new()));
        let (mut stamp, mut loaded) = (None, None);
        let lock = || {
            fs::OpenOptions::new()
                .read(true)
                .share_mode(0)
                .open(&path)
                .unwrap()
        };
        let handle = lock();
        reload_if_changed(&path, &mut stamp, &mut loaded, &shared);
        assert!(loaded.is_none() && stamp.is_none());
        drop(handle);
        reload_if_changed(&path, &mut stamp, &mut loaded, &shared);
        assert!(shared.lock().unwrap().configured);
        let handle = lock();
        stamp = None;
        reload_if_changed(&path, &mut stamp, &mut loaded, &shared);
        assert!(loaded.is_some() && shared.lock().unwrap().config_error.is_some());
        drop(handle);
        reload_if_changed(&path, &mut stamp, &mut loaded, &shared);
        assert!(shared.lock().unwrap().config_error.is_none());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn power_reset_forgets_departure_and_waits_for_a_real_arrival() {
        let t = Instant::now();
        let shared = Arc::new(Mutex::new(Status::new()));
        let mut state = Loaded {
            config: Config::parse(VALID).unwrap(),
            router: Router::new(),
            retries: vec![MonitorRetry::default()],
            last_inputs: vec![None],
            started: t,
        };
        state.router.observe_usb(true, t);
        state.router.observe_usb(false, t + Duration::from_secs(5));
        state.reset(&shared);
        let wake = t + Duration::from_secs(35056);
        state.router.observe_usb(false, wake);
        assert!(state.router.poll(wake + Duration::from_secs(30)).is_none());
        state
            .router
            .observe_usb(true, wake + Duration::from_secs(31));
        assert_eq!(
            state
                .router
                .poll(wake + Duration::from_secs(33))
                .unwrap()
                .side,
            Side::Pc
        );
    }
}
