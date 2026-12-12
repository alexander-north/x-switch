//! In-app updates from GitHub Releases. Nothing is run unless its signature verifies.

use crate::config::Config;
use crate::verify::{self, PUBLIC_KEY};
use crate::{log, win, worker};
use serde::Deserialize;
use std::process::Command;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use std::{fs, io::Write};
use ureq::tls::{TlsConfig, TlsProvider};

const FEED: &str =
    "https://github.com/alexander-north/x-switch/releases/latest/download/latest.json";
/// Installers may only come from this repository's release downloads.
const DOWNLOADS: &str = "https://github.com/alexander-north/x-switch/releases/download/";
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

const FIRST_CHECK: Duration = Duration::from_secs(60);
const CHECK_EVERY: Duration = Duration::from_secs(12 * 60 * 60);
const FEED_LIMIT: u64 = 256 * 1024;
const INSTALLER_LIMIT: u64 = 64 * 1024 * 1024;

#[derive(Deserialize)]
struct Feed {
    version: String,
    url: String,
    signature: String,
    #[serde(default)]
    notes: String,
}

/// A newer release, as described by the feed. Not yet trusted: see [`install`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    pub notes: String,
    url: String,
    signature: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    Idle,
    Checking,
    UpToDate,
    Available(Release),
    Installing(String),
    /// The installer is running and will replace this process; the app should quit.
    Handover,
    Failed(String),
}

pub enum Command_ {
    Check,
    Install,
    Quit,
}

pub type Shared = Arc<Mutex<State>>;

fn set(shared: &Shared, state: State) {
    *shared.lock().unwrap_or_else(|e| e.into_inner()) = state;
}

fn get(shared: &Shared) -> State {
    shared.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

fn agent(timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .https_only(true)
        .timeout_global(Some(timeout))
        .user_agent(concat!("x-switch/", env!("CARGO_PKG_VERSION")))
        // The operating system's TLS stack and certificate store.
        .tls_config(
            TlsConfig::builder()
                .provider(TlsProvider::NativeTls)
                .build(),
        )
        .build()
        .new_agent()
}

fn fetch(url: &str, limit: u64, timeout: Duration) -> Result<Vec<u8>, String> {
    agent(timeout)
        .get(url)
        .call()
        .map_err(|e| e.to_string())?
        .body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()
        .map_err(|e| e.to_string())
}

/// Turn the feed's text into a release worth offering, or `None` if it is not newer.
fn parse_feed(text: &str, current: &str) -> Result<Option<Release>, String> {
    let feed: Feed = serde_json::from_str(text).map_err(|e| format!("unreadable feed: {e}"))?;
    if verify::parse_version(&feed.version).is_none() {
        return Err(format!("feed has an invalid version \"{}\"", feed.version));
    }
    if !verify::is_newer(&feed.version, current) {
        return Ok(None);
    }
    let expected = format!(
        "{DOWNLOADS}v{}/{}",
        feed.version,
        verify::installer_name(&feed.version)
    );
    if feed.url != expected {
        return Err(format!(
            "feed points at an unexpected download: {}",
            feed.url
        ));
    }
    Ok(Some(Release {
        version: feed.version,
        notes: feed.notes,
        url: feed.url,
        signature: feed.signature,
    }))
}

/// Ask GitHub whether a newer release exists.
pub fn check() -> Result<Option<Release>, String> {
    let bytes = fetch(FEED, FEED_LIMIT, Duration::from_secs(30))?;
    parse_feed(&String::from_utf8_lossy(&bytes), CURRENT)
}

/// Download the release, verify it, and start its installer silently. The installer stops
/// this process, replaces the files and starts the new version.
pub fn install(release: &Release) -> Result<(), String> {
    let installer = fetch(&release.url, INSTALLER_LIMIT, Duration::from_secs(600))?;
    verify::verify_installer(PUBLIC_KEY, &installer, &release.signature, &release.version)?;

    let dir = win::data_dir().join("updates");
    // Old installers are only removed here, when none can still be running.
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(verify::installer_name(&release.version));
    fs::File::create(&path)
        .and_then(|mut file| {
            file.write_all(&installer)?;
            file.sync_all()
        })
        .map_err(|e| format!("cannot save the installer: {e}"))?;
    Command::new(&path)
        .arg("/S")
        .spawn()
        .map_err(|e| format!("cannot start the installer: {e}"))?;
    Ok(())
}

/// `x-switch.exe --update`: check and install without the tray. Returns the process exit code.
pub fn run_from_command_line() -> i32 {
    log!("Update requested from the command line (running {CURRENT})");
    match check() {
        Ok(None) => {
            log!("Already up to date");
            0
        }
        Ok(Some(release)) => match install(&release) {
            Ok(()) => {
                log!("Verified {}; installer started", release.version);
                0
            }
            Err(error) => {
                log!("Update to {} failed: {error}", release.version);
                1
            }
        },
        Err(error) => {
            log!("Update check failed: {error}");
            1
        }
    }
}

fn automatic_checks_enabled() -> bool {
    // Defer background checks if the user preference cannot be read.
    fs::read_to_string(worker::config_path()).is_ok_and(|text| Config::updates_enabled(&text))
}

/// The updater thread: periodic checks, plus checks and installs requested from the menu.
pub fn run(commands: Receiver<Command_>, shared: Shared) {
    let mut wait = FIRST_CHECK;
    loop {
        let manual = match commands.recv_timeout(wait) {
            Ok(Command_::Quit) | Err(RecvTimeoutError::Disconnected) => return,
            Ok(Command_::Install) => {
                if let State::Available(release) = get(&shared) {
                    set(&shared, State::Installing(release.version.clone()));
                    log!("Downloading update {}", release.version);
                    match install(&release) {
                        Ok(()) => {
                            log!("Verified {}; installer started", release.version);
                            set(&shared, State::Handover);
                            return;
                        }
                        Err(error) => {
                            log!("Update to {} failed: {error}", release.version);
                            set(&shared, State::Failed(error));
                        }
                    }
                }
                continue;
            }
            Ok(Command_::Check) => true,
            Err(RecvTimeoutError::Timeout) => false,
        };
        wait = CHECK_EVERY;
        if !manual && !automatic_checks_enabled() {
            continue;
        }
        let before = get(&shared);
        if manual {
            set(&shared, State::Checking);
        }
        match check() {
            Ok(Some(release)) => {
                if before != State::Available(release.clone()) {
                    log!("Update {} is available", release.version);
                }
                set(&shared, State::Available(release));
            }
            Ok(None) => {
                if manual {
                    log!("No update available (running {CURRENT})");
                }
                set(&shared, State::UpToDate);
            }
            Err(error) => {
                log!("Update check failed: {error}");
                // A background failure (offline, say) should not replace a known offer.
                if manual || !matches!(before, State::Available(_)) {
                    set(&shared, if manual { State::Failed(error) } else { before });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(version: &str, url: &str) -> String {
        format!(
            r#"{{"version":"{version}","notes":"n","pub_date":"d","url":"{url}","signature":"sig"}}"#
        )
    }

    #[test]
    fn offers_only_newer_releases_from_this_repository() {
        let good = "https://github.com/alexander-north/x-switch/releases/download/v0.1.9/x-switch_0.1.9_x64-setup.exe";
        let offered = parse_feed(&feed("0.1.9", good), "0.1.8").unwrap().unwrap();
        assert_eq!(offered.version, "0.1.9");
        assert_eq!(offered.url, good);
        assert_eq!(offered.signature, "sig");
        assert_eq!(offered.notes, "n");
        let legacy = feed("0.1.9", good).replace(r#""notes":"n","#, "");
        assert!(parse_feed(&legacy, "0.1.8")
            .unwrap()
            .unwrap()
            .notes
            .is_empty());

        assert_eq!(parse_feed(&feed("0.1.9", good), "0.1.9"), Ok(None));
        assert_eq!(parse_feed(&feed("0.1.9", good), "0.2.0"), Ok(None));

        for bad in [
            "https://example.com/x-switch_0.1.9_x64-setup.exe",
            "https://github.com/someone-else/x-switch/releases/download/v0.1.9/x-switch_0.1.9_x64-setup.exe",
            "https://github.com/alexander-north/x-switch/releases/download/v0.1.8/x-switch_0.1.8_x64-setup.exe",
            "http://github.com/alexander-north/x-switch/releases/download/v0.1.9/x-switch_0.1.9_x64-setup.exe",
        ] {
            assert!(parse_feed(&feed("0.1.9", bad), "0.1.8").is_err(), "{bad}");
        }
        assert!(parse_feed(&feed("0.1.9-rc1", good), "0.1.8").is_err());
        assert!(parse_feed("not json", "0.1.8").is_err());
    }
}
