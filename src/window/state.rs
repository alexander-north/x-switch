//! Navigation, drafts and pending worker replies owned by the UI thread.
use super::*;
use crate::{log, update, usb, win, worker};
use settings::Draft;
use std::{fs, sync::mpsc, thread};

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum Page {
    #[default]
    Switch,
    Config,
    Displays,
    Devices,
    Usb,
    Find,
    Results,
    Log,
    More,
    Notes,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Go(Page),
    Pc,
    Other,
    Next,
    Previous,
    Row(usize),
    Back,
    Use,
    Scan,
    Compare,
    Save,
    Reload,
    Checks,
    Remove,
    Add,
    Login,
    Check,
    Install,
    Quit,
}

pub(super) struct View {
    pub status: Status,
    pub page: usize,
    pub screen: Page,
    pub draft: Option<Draft>,
    pub inventory: Option<worker::Inventory>,
    pub(super) scan: Option<mpsc::Receiver<worker::Inventory>>,
    pub(super) comparison: Option<mpsc::Receiver<io::Result<Vec<String>>>>,
    pub(super) results: io::Result<Vec<String>>,
    pub entries: Vec<String>,
    pub(super) log_size: Option<(u64, Option<std::time::SystemTime>)>,
    pub selected: Option<usize>,
    pub update: update::State,
    pub login: bool,
    pub notice: String,
}

impl Default for View {
    fn default() -> Self {
        Self {
            status: Status::new(),
            page: 0,
            screen: Page::Switch,
            draft: None,
            inventory: None,
            scan: None,
            comparison: None,
            results: Ok(vec![]),
            entries: vec![],
            log_size: None,
            selected: None,
            update: update::State::Idle,
            login: false,
            notice: String::new(),
        }
    }
}

use Action::*;
use Page::*;

pub(super) fn is_timestamp(line: &str) -> bool {
    line.get(..20).is_some_and(|s| {
        s.bytes().zip(b"0000-00-00 00:00:00 ").all(|(c, &mask)| {
            if mask == b'0' {
                c.is_ascii_digit()
            } else {
                c == mask
            }
        })
    })
}

impl View {
    pub fn capture(&mut self, read: impl Fn(i32) -> String) {
        if !matches!(self.screen, Config | Displays) {
            return;
        }
        let Some(d) = self.draft.as_mut() else { return };
        if d.raw.is_some() {
            d.raw = Some(read(MULTI))
        } else if self.screen == Config {
            d.name = read(FIRST);
            d.usb = read(MULTI)
        } else if let Some(m) = d.displays.get_mut(d.index) {
            m.name = read(FIRST);
            m.device = read(FIRST + 1);
            m.pc = read(FIRST + 2);
            m.other = read(FIRST + 3);
        }
    }

    fn load(&mut self) {
        match Draft::load(&worker::config_path()) {
            Ok(d) => self.draft = Some(d),
            Err(e) => {
                if !self.draft.as_ref().is_some_and(|d| d.dirty) {
                    self.draft = None;
                }
                self.notice = e;
            }
        }
    }

    fn history_refresh(&mut self, force: bool) -> bool {
        let path = log::path();
        let size = fs::metadata(&path)
            .ok()
            .map(|m| (m.len(), m.modified().ok()));
        if !force && size == self.log_size {
            return false;
        }
        self.log_size = size;
        self.entries.clear();
        self.notice.clear();
        match fs::read_to_string(path) {
            Ok(text) => self.entries = parse_log(&text),
            Err(e) => self.notice = format!("Could not read log. {e}"),
        }
        true
    }

    fn scan(&mut self, commands: &mpsc::Sender<worker::Command>) {
        if self.scan.is_some() {
            return;
        }
        self.inventory = None;
        let (tx, rx) = mpsc::channel();
        self.scan = Some(rx);
        let _ = commands.send(worker::Command::Detect(tx));
    }

    pub fn tick(&mut self, visible: bool) -> bool {
        let mut changed = false;
        if let Some(rx) = &self.scan {
            match rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => {}
                result => {
                    self.inventory = Some(result.unwrap_or_else(|_| worker::Inventory {
                        displays: Err(io::Error::other("Scan interrupted.")),
                        usb: Err(io::Error::other("Scan interrupted.")),
                    }));
                    self.scan = None;
                    changed = matches!(self.screen, Devices | Usb);
                }
            }
        }
        if let Some(rx) = &self.comparison {
            match rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => {}
                result => {
                    self.results =
                        result.unwrap_or_else(|_| Err(io::Error::other("Comparison interrupted.")));
                    self.comparison = None;
                    changed |= self.screen == Results;
                }
            }
        }
        if visible && self.screen == Log && self.page == 0 && self.selected.is_none() {
            changed |= self.history_refresh(false);
        }
        changed
    }

    // Only application-level commands leave the window. Navigation and edits are local.
    pub fn act(&mut self, a: Action, commands: &mpsc::Sender<worker::Command>) -> Option<Action> {
        self.notice.clear();
        if matches!(a, Add | Remove | Checks) {
            self.draft.as_mut()?.dirty = true;
        }
        match a {
            Go(mut page) => {
                if page == Find && self.comparison.is_some() {
                    page = Results
                }
                if page == Devices
                    && (!matches!(self.screen, Devices | Usb) || self.inventory.is_none())
                {
                    self.scan(commands)
                }
                if page == Log {
                    self.history_refresh(true);
                }
                if page == More {
                    self.login = win::autostart_enabled()
                }
                if matches!(page, Config | Displays)
                    && !matches!(self.screen, Config | Displays)
                    && self.draft.as_ref().is_none_or(|d| !d.dirty)
                {
                    self.load()
                }
                self.screen = page;
                self.selected = None;
                self.page = 0;
            }
            Next if self.screen == Displays => {
                if let Some(d) = &mut self.draft {
                    d.index = (d.index + 1) % d.displays.len().max(1)
                }
            }
            Previous | Next => {
                let n = self.pages();
                self.page = (self.page + if a == Next { 1 } else { n - 1 }) % n;
            }
            Row(i) => self.selected = Some(i),
            Back => self.selected = None,
            Compare => {
                let (tx, rx) = mpsc::channel();
                self.comparison = Some(rx);
                thread::spawn(move || {
                    let _ = tx.send(usb::compare_snapshots());
                });
                self.screen = Results;
            }
            Scan => {
                self.page = 0;
                self.scan(commands);
            }
            Use => {
                let i = self.selected.take()?;
                if self.draft.as_ref().is_none_or(|d| !d.dirty) {
                    self.load()
                }
                let id = if self.screen != Devices {
                    self.ids()?.as_ref().ok()?.get(i).cloned()
                } else {
                    None
                };
                self.screen = Config;
                self.page = 0;
                let d = self.draft.as_mut()?;
                if d.raw.is_some() {
                    self.notice = "Repair the configuration before adding devices.".into()
                } else if let Some(id) = id {
                    d.dirty = true;
                    d.add_usb(&id)
                } else {
                    let before = d.displays.len();
                    d.add_display(self.inventory.as_ref()?.displays.as_ref().ok()?.get(i)?);
                    d.dirty |= before != d.displays.len();
                    self.screen = Displays;
                }
            }
            Reload => self.load(),
            Save => {
                let d = self.draft.as_mut()?;
                self.notice = match d.save(&worker::config_path()) {
                    Ok(()) => "Saved. Changes apply within a few seconds.".into(),
                    Err(e) => e,
                }
            }
            Checks => {
                let d = self.draft.as_mut()?;
                d.checks = !d.checks
            }
            Add => {
                let d = self.draft.as_mut()?;
                d.index = d.displays.len();
                d.displays.push(Default::default());
            }
            Remove => {
                let d = self.draft.as_mut()?;
                d.displays.remove(d.index);
                d.index = d.index.min(d.displays.len().saturating_sub(1));
            }
            Check
                if matches!(
                    self.update,
                    update::State::Checking
                        | update::State::Installing(_)
                        | update::State::Handover
                ) => {}
            Pc | Other | Check | Install | Quit | Login => return Some(a),
        }
        None
    }
}

fn parse_log(text: &str) -> Vec<String> {
    let mut entries = Vec::<String>::new();
    for line in text.lines() {
        if let Some(last) = entries.last_mut().filter(|_| !is_timestamp(line)) {
            last.push('\n');
            last.push_str(line)
        } else {
            entries.push(line.into())
        }
    }
    entries.reverse();
    entries
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn log_is_newest_first_with_multiline_details() {
        let entries = parse_log(
            "2026-12-12 01:01:05 Config error\nbad field\n2026-12-12 01:01:06 Recovered\n",
        );
        assert_eq!(
            entries,
            [
                "2026-12-12 01:01:06 Recovered",
                "2026-12-12 01:01:05 Config error\nbad field"
            ]
        );
        let mut v = View {
            screen: Log,
            entries,
            selected: Some(1),
            ..View::default()
        };
        assert!(!v.tick(true));
        assert_eq!(v.scene().fields[0].text, v.entries[1]);
    }
    #[test]
    fn failed_display_scan_still_lists_usb_and_does_not_steal_focus() {
        let mut v = View::default();
        let (tx, rx) = mpsc::channel();
        v.act(Go(Devices), &tx);
        v.act(Scan, &tx);
        let worker::Command::Detect(reply) = rx.try_recv().unwrap() else {
            panic!()
        };
        assert!(rx.try_recv().is_err());
        v.act(Go(Switch), &tx);
        reply
            .send(worker::Inventory {
                displays: Err(io::Error::other("unavailable")),
                usb: Ok(vec!["hub".into(); 5]),
            })
            .unwrap();
        assert!(!v.tick(true));
        assert_eq!(v.screen, Switch);
        v.screen = Devices;
        assert!(v.scene().labels[0].2.contains("unavailable"));
        v.act(Go(Usb), &tx);
        v.act(Next, &tx);
        v.act(Row(4), &tx);
        assert_eq!(v.scene().fields[0].text, "hub");
        v.act(Back, &tx);
        assert_eq!(v.page, 1);
    }
}
