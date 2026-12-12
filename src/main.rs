//! x-switch: a tray app that moves monitors between two computers when a USB switch is pressed.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(not(windows))]
compile_error!("x-switch only supports Windows");

mod config;
mod core;
mod ddc;
mod events;
mod log;
mod update;
mod usb;
mod verify;
mod win;
mod window;
mod worker;

use crate::core::Side;
use crate::worker::{Command, Status};
use std::sync::{mpsc, Arc, Mutex};
use std::{mem, panic, ptr, thread};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use window::Action;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, PostQuitMessage, SetTimer, TranslateMessage, MSG,
};

/// How often the tray is brought in line with the worker's status, in milliseconds.
const REFRESH_MS: u32 = 500;

const BLUE: [u8; 3] = [0x3B, 0x82, 0xF6];
const PURPLE: [u8; 3] = [0xA8, 0x55, 0xF7];
const AMBER: [u8; 3] = [0xF5, 0x9E, 0x0B];
const GREY: [u8; 3] = [0x9C, 0xA3, 0xAF];

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--update") {
        log::init();
        std::process::exit(update::run_from_command_line());
    }
    if !win::single_instance() {
        window::show_existing();
        return;
    }
    log::init();
    panic::set_hook(Box::new(|info| log!("Panic: {info}")));
    log!("x-switch {} started", env!("CARGO_PKG_VERSION"));
    worker::ensure_config();

    let shared = Arc::new(Mutex::new(Status::new()));
    let (commands, receiver) = mpsc::channel();
    let notifications = events::Notifications::register(commands.clone());
    let listens = notifications.listens_for_usb();
    let worker = {
        let shared = Arc::clone(&shared);
        thread::spawn(move || worker::run(receiver, shared, listens))
    };

    let updates = Arc::new(Mutex::new(update::State::Idle));
    let (update_commands, update_receiver) = mpsc::channel();
    {
        // Not joined on exit: it may be in the middle of a download.
        let updates = Arc::clone(&updates);
        thread::spawn(move || update::run(update_receiver, updates));
    }

    if let Err(error) = run_tray(&shared, &commands, &updates, &update_commands) {
        log!("Tray failed: {error}");
    }
    let _ = update_commands.send(update::Command_::Quit);
    let _ = commands.send(Command::Quit);
    let _ = worker.join();
    log!("x-switch stopped");
}

fn run_tray(
    shared: &worker::Shared,
    commands: &mpsc::Sender<Command>,
    updates: &update::Shared,
    update_commands: &mpsc::Sender<update::Command_>,
) -> Result<(), Box<dyn std::error::Error>> {
    let window = window::Window::create()
        .map_err(|e| log!("Control window unavailable: {e}"))
        .ok();
    let open_window = MenuItem::new("Open x-switch", window.is_some(), None);
    let status = MenuItem::new("Starting…", false, None);
    let monitors = Submenu::new("Monitor status", false);
    let discover = MenuItem::new("Find USB switch…", true, None);
    let mut comparing = None::<thread::JoinHandle<()>>;
    let notes = MenuItem::new("Release notes", true, None);
    let to_pc = MenuItem::new("Switch to this PC", true, None);
    let to_other = MenuItem::new("Switch to the other computer", true, None);
    let autostart = CheckMenuItem::new("Start at login", true, win::autostart_enabled(), None);
    let open_config = MenuItem::new("Open config", true, None);
    let open_log = MenuItem::new("Open log", true, None);
    let detect = MenuItem::new("Show detected devices", true, None);
    let update_item = MenuItem::new(update_text(&update::State::Idle), true, None);
    let quit = MenuItem::new("Quit", true, None);
    let menu = Menu::new();
    menu.append_items(&[
        &open_window,
        &status,
        &monitors,
        &PredefinedMenuItem::separator(),
        &to_pc,
        &to_other,
        &PredefinedMenuItem::separator(),
        &autostart,
        &open_config,
        &open_log,
        &detect,
        &discover,
        &notes,
        &update_item,
        &PredefinedMenuItem::separator(),
        &quit,
    ])?;
    let tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu.clone()))
        .with_menu_on_left_click(window.is_none())
        .with_tooltip("x-switch")
        .with_icon(icon(GREY))
        .build()?;

    if std::env::args().any(|a| a == "--window") {
        if let Some(w) = &window {
            w.show();
        }
    }
    let mut shown: Option<Status> = None;
    let mut shown_update = update::State::Idle;
    // SAFETY: a thread timer with no window or callback; it only wakes the loop below.
    unsafe { SetTimer(ptr::null_mut(), 0, REFRESH_MS, None) };
    loop {
        // SAFETY: `message` is a valid out pointer; the struct is plain data.
        let mut message: MSG = unsafe { mem::zeroed() };
        if unsafe { GetMessageW(&mut message, ptr::null_mut(), 0, 0) } <= 0 {
            return Ok(());
        }
        if window.as_ref().is_some_and(|w| w.keyboard(&message)) {
            continue;
        }
        // SAFETY: `message` was filled in by GetMessageW.
        unsafe {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }

        while let Ok(event) = TrayIconEvent::receiver().try_recv() {
            if matches!(
                event,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
            ) {
                if let Some(w) = &window {
                    w.show();
                }
            }
        }
        // Route both surfaces through the same handlers and worker channels.
        let mut clicked = window.as_ref().and_then(|w| match w.action(&message)? {
            Action::Pc => Some(to_pc.id().clone()),
            Action::Other => Some(to_other.id().clone()),
            Action::Config => Some(open_config.id().clone()),
            Action::Devices => Some(detect.id().clone()),
            Action::Find => Some(discover.id().clone()),
            Action::Log => Some(open_log.id().clone()),
            Action::More => {
                w.menu(&menu);
                None
            }
            Action::Next => None,
        });
        while let Some(id) = clicked.take().or_else(|| {
            MenuEvent::receiver()
                .try_recv()
                .ok()
                .map(|event| event.id().clone())
        }) {
            let id = &id;
            if id == open_window.id() {
                if let Some(w) = &window {
                    w.show();
                }
            } else if id == to_pc.id() {
                let _ = commands.send(Command::Switch(Side::Pc));
            } else if id == to_other.id() {
                let _ = commands.send(Command::Switch(Side::Other));
            } else if id == autostart.id() {
                if let Err(error) = win::set_autostart(autostart.is_checked()) {
                    log!("Could not change start at login: {error}");
                }
                autostart.set_checked(win::autostart_enabled());
            } else if id == open_config.id() {
                worker::ensure_config();
                win::open(&worker::config_path());
            } else if id == open_log.id() {
                win::open(&log::path());
            } else if id == detect.id() {
                let _ = commands.send(Command::Detect);
            } else if id == discover.id() && comparing.is_none() {
                discover.set_enabled(false);
                comparing = Some(thread::spawn(|| {
                    if let Err(error) = usb::compare_snapshots() {
                        log!("USB comparison failed: {error}");
                        win::dialog("Find USB switch", &error.to_string(), false);
                    }
                }));
            } else if id == notes.id() {
                let (version, body) = match &shown_update {
                    update::State::Available(release) => {
                        (release.version.clone(), release.notes.clone())
                    }
                    _ => (
                        update::CURRENT.into(),
                        include_str!("../docs/RELEASE_NOTES.md").into(),
                    ),
                };
                thread::spawn(move || {
                    let text = if body.trim().is_empty() {
                        "No notes were published for this release."
                    } else {
                        &body
                    };
                    win::dialog(&format!("x-switch {version} release notes"), text, false);
                });
            } else if id == update_item.id() {
                let available = matches!(shown_update, update::State::Available(_));
                let _ = update_commands.send(if available {
                    update::Command_::Install
                } else {
                    update::Command_::Check
                });
            } else if id == quit.id() {
                // SAFETY: called on the thread that owns the message loop.
                unsafe { PostQuitMessage(0) };
            }
        }

        if comparing.as_ref().is_some_and(|task| task.is_finished()) {
            comparing = None;
            discover.set_enabled(true);
        }
        let update_now = updates.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if update_now != shown_update {
            if update_now == update::State::Handover {
                // The installer is waiting to replace this process.
                // SAFETY: called on the thread that owns the message loop.
                unsafe { PostQuitMessage(0) };
            }
            notes.set_text(match &update_now {
                update::State::Available(r) => format!("Release notes for {}", r.version),
                _ => "Release notes".to_owned(),
            });
            update_item.set_text(update_text(&update_now));
            update_item.set_enabled(!matches!(
                update_now,
                update::State::Checking | update::State::Installing(_) | update::State::Handover
            ));
            shown_update = update_now;
        }

        let current = shared.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if shown.as_ref() != Some(&current) {
            if let Some(w) = &window {
                w.refresh(&current);
            }
            let text = current.text();
            status.set_text(&text);
            to_other.set_text(format!("Switch to {}", current.other_name));
            if shown.as_ref().map(|s| &s.monitors) != Some(&current.monitors) {
                for _ in monitors.items() {
                    monitors.remove_at(0);
                }
                for detail in &current.monitors {
                    monitors.append(&MenuItem::new(detail.text.replace('&', "&&"), false, None))?;
                }
                monitors.set_enabled(!current.monitors.is_empty());
            }
            let configured = current.configured;
            to_pc.set_enabled(configured);
            to_other.set_enabled(configured);
            let _ = tray.set_tooltip(Some(format!("x-switch · {text}")));
            let color = match current.side {
                _ if !current.healthy() => AMBER,
                Some(Side::Pc) => BLUE,
                Some(Side::Other) => PURPLE,
                None => GREY,
            };
            let _ = tray.set_icon(Some(icon(color)));
            shown = Some(current);
        }
    }
}

fn update_text(state: &update::State) -> String {
    use update::State::*;
    match state {
        Idle => format!("Check for updates (version {})", update::CURRENT),
        Checking => "Checking for updates…".into(),
        UpToDate => format!("Up to date (version {}); check again", update::CURRENT),
        Available(release) => format!("Install update {} and restart", release.version),
        Installing(version) => format!("Installing update {version}…"),
        Handover => "Restarting to finish the update…".into(),
        Failed(_) => "Update failed (see log); try again".into(),
    }
}

/// A small monitor glyph in the given colour.
fn icon(color: [u8; 3]) -> Icon {
    const SIZE: usize = 32;
    let mut rgba = vec![0u8; SIZE * SIZE * 4];
    let mut fill = |x0: usize, y0: usize, x1: usize, y1: usize, rgb: [u8; 3]| {
        for y in y0..y1 {
            for x in x0..x1 {
                let at = (y * SIZE + x) * 4;
                rgba[at..at + 3].copy_from_slice(&rgb);
                rgba[at + 3] = 0xFF;
            }
        }
    };
    let dark = color.map(|channel| channel / 3);
    fill(2, 4, 30, 23, dark); // bezel
    fill(4, 6, 28, 21, color); // screen
    fill(14, 23, 18, 26, dark); // stand
    fill(9, 26, 23, 28, dark); // base
    Icon::from_rgba(rgba, SIZE as u32, SIZE as u32).expect("icon dimensions match the buffer")
}

#[cfg(test)]
fn test_dir(name: &str) -> std::path::PathBuf {
    let dir = std::path::Path::new(".tmp").join(format!(
        "test-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(".tmp").unwrap();
    std::fs::create_dir(&dir).unwrap();
    dir
}
