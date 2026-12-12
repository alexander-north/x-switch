//! Page contents in logical pixels. Native controls and painting share the same layout.
use super::*;
use crate::{update, worker};
use state::is_timestamp;
use Action::*;
use Page::*;

pub(super) struct Button {
    pub action: Action,
    pub label: String,
    pub bounds: [i32; 4],
    pub glyph: char,
    pub active: bool,
    pub detail: Option<String>,
}

pub(super) struct Field {
    pub id: i32,
    pub bounds: [i32; 4],
    pub text: String,
    pub read_only: bool,
}

#[derive(Default)]
pub(super) struct Scene {
    pub buttons: Vec<Button>,
    pub labels: Vec<(i32, i32, String)>,
    pub fields: Vec<Field>,
    pub title: String,
    pub subtitle: String,
    pub notice: String,
    pub steps: Vec<(&'static str, &'static str)>,
}

impl Scene {
    fn button(
        &mut self,
        action: Action,
        label: impl Into<String>,
        bounds: [i32; 4],
        glyph: char,
        active: bool,
    ) {
        self.buttons.push(Button {
            action,
            label: label.into(),
            bounds,
            glyph,
            active,
            detail: None,
        });
    }
    fn row(
        &mut self,
        action: Action,
        y: i32,
        glyph: char,
        label: impl Into<String>,
        detail: impl Into<String>,
    ) {
        self.button(action, label, [22, y, 352, 54], glyph, false);
        self.buttons.last_mut().unwrap().detail = Some(detail.into());
    }
    fn label(&mut self, x: i32, y: i32, text: impl Into<String>) {
        self.labels.push((x, y, text.into()))
    }
    fn field(&mut self, id: i32, bounds: [i32; 4], text: &str) {
        self.fields.push(Field {
            id,
            bounds,
            text: text.into(),
            read_only: false,
        })
    }
    fn reader(&mut self, text: &str) {
        self.field(MULTI, [22, 86, 352, 292], text);
        self.fields[0].read_only = true;
    }
    fn tabs(&mut self, left: (Page, &str), right: (Page, &str), selected: Page) {
        for (x, (page, label)) in [(22, left), (202, right)] {
            self.button(
                Action::Go(page),
                label,
                [x, 81, 172, 34],
                '\0',
                page == selected,
            );
        }
    }
    fn pager(&mut self, y: i32, index: usize, count: usize) {
        if count > 1 {
            self.button(Action::Previous, "", [22, y, 40, 34], '\u{e76b}', false);
            self.label(166, y + 6, format!("{}   /   {count}", index + 1));
            self.button(Action::Next, "", [334, y, 40, 34], '\u{e76c}', false);
        }
    }
}

pub(super) const FIRST: i32 = 100;
pub(super) const MULTI: i32 = 104;

impl View {
    pub fn scene(&self) -> Scene {
        let mut ui = Scene {
            notice: self.notice.clone(),
            ..Default::default()
        };
        let tab = match self.screen {
            Switch => {
                self.home(&mut ui);
                Switch
            }
            Config | Displays => {
                self.settings(&mut ui);
                Config
            }
            Devices | Usb | Results | Find => {
                self.devices(&mut ui);
                Devices
            }
            Log => {
                self.history(&mut ui);
                Log
            }
            More | Notes => {
                self.more(&mut ui);
                More
            }
        };
        for (i, (page, label, glyph)) in [
            (Switch, "Switch", '\u{e8ab}'),
            (Config, "Config", '\u{e713}'),
            (Devices, "Devices", '\u{e772}'),
            (Log, "Log", '\u{e9d5}'),
            (More, "More", '\u{e712}'),
        ]
        .into_iter()
        .enumerate()
        {
            ui.button(
                Go(page),
                label,
                [10 + 76 * i as i32, HEIGHT - 64, 72, 54],
                glyph,
                tab == page,
            );
        }
        ui
    }
    fn home(&self, ui: &mut Scene) {
        let s = &self.status;
        if s.configured {
            let on = |side| s.phase == Phase::Verified && s.side == Some(side);
            ui.button(Pc, "This PC", [22, 197, 171, 48], '\u{e7f4}', on(Side::Pc));
            ui.button(
                Other,
                &s.other_name,
                [203, 197, 171, 48],
                '\u{e770}',
                on(Side::Other),
            );
        } else {
            ui.button(
                Go(Find),
                "Find USB switch",
                [22, 197, 352, 48],
                '\u{e88e}',
                true,
            )
        }
        if s.monitors.len() > 3 {
            ui.button(
                Next,
                format!("Next  {}/{}", self.page + 1, s.monitors.len().div_ceil(3)),
                [269, 256, 105, 33],
                '\u{e76c}',
                false,
            )
        }
    }
    fn settings(&self, ui: &mut Scene) {
        ui.title = "Config".into();
        ui.subtitle = "Computers & connections".into();
        ui.button(Reload, "Reload", [22, 394, 132, 40], '\u{e72c}', false);
        let Some(d) = &self.draft else { return };
        if d.dirty {
            ui.subtitle = "Unsaved changes".into()
        }
        ui.button(Save, "Save changes", [162, 394, 212, 40], '\u{e74e}', true);
        if let Some(raw) = &d.raw {
            if !d.dirty {
                ui.subtitle = "Edit configuration file".into();
            }
            ui.field(MULTI, [22, 84, 352, 266], raw);
            return;
        }
        ui.tabs((Config, "General"), (Displays, "Displays"), self.screen);
        if self.screen == Config {
            ui.label(24, 124, "Other computer");
            ui.field(FIRST, [22, 148, 352, 38], &d.name);
            ui.label(24, 193, "USB switch IDs  ·  one per line");
            ui.field(MULTI, [22, 216, 352, 80], &d.usb);
            ui.button(
                Checks,
                "Check for updates automatically",
                [22, 307, 352, 43],
                '\u{e895}',
                d.checks,
            );
        } else {
            ui.button(Add, "Add", [22, 124, 79, 32], '\u{e710}', false);
            if let Some(m) = d.displays.get(d.index) {
                ui.button(Remove, "Remove", [274, 124, 100, 32], '\u{e738}', false);
                if d.displays.len() > 1 {
                    ui.button(
                        Next,
                        format!("Display {} / {}", d.index + 1, d.displays.len()),
                        [108, 124, 159, 32],
                        '\u{e76c}',
                        false,
                    );
                }
                ui.label(24, 159, "Display name");
                ui.field(FIRST, [22, 181, 352, 34], &m.name);
                ui.label(24, 218, "Device path");
                ui.field(FIRST + 1, [22, 240, 352, 34], &m.device);
                ui.label(24, 280, "This PC input");
                ui.label(204, 280, "Other input");
                ui.field(FIRST + 2, [22, 303, 172, 36], &m.pc);
                ui.field(FIRST + 3, [202, 303, 172, 36], &m.other);
                if ui.notice.is_empty() {
                    ui.notice = "DP 1 / 2    0x0F / 0x10     ·     HDMI 1 / 2    0x11 / 0x12".into()
                }
            } else {
                ui.label(24, 210, "Add a display here or select one in Devices.")
            }
        }
    }
    pub(super) fn ids(&self) -> Option<&io::Result<Vec<String>>> {
        if self.screen == Results {
            Some(&self.results)
        } else {
            self.inventory.as_ref().map(|inv| &inv.usb)
        }
    }
    fn devices(&self, ui: &mut Scene) {
        ui.title = "Devices".into();
        ui.subtitle = "Connected to this PC".into();
        if self.screen == Find || (self.screen == Results && self.comparison.is_some()) {
            ui.title = "Find USB switch".into();
            ui.subtitle = "Compare two USB snapshots".into();
            let running = self.comparison.is_some();
            ui.steps = vec![
                ("Start on this PC", "Keep the USB hub connected here."),
                (
                    "Switch away within 10 seconds",
                    "Press the physical switch after Start.",
                ),
                (
                    "Wait 15 seconds, then return",
                    "Look for the hub that disappeared.",
                ),
            ];
            if !running && self.results.as_ref().is_ok_and(|r| !r.is_empty()) {
                ui.button(
                    Go(Results),
                    "Previous results",
                    [22, 326, 352, 40],
                    '\u{e8a5}',
                    false,
                );
            }
            if running {
                ui.label(24, 335, "Comparing devices… Switch away now.")
            } else {
                ui.button(
                    Compare,
                    "Start comparison",
                    [22, 394, 352, 40],
                    '\u{e768}',
                    true,
                )
            }
            return;
        }
        if let Some(i) = self.selected {
            let (name, body) = if self.screen == Devices {
                let m = &self.inventory.as_ref().unwrap().displays.as_ref().unwrap()[i];
                (
                    &m.description[..],
                    format!("{}\n\nDevice path\n{}", input_text(m.input), m.device),
                )
            } else {
                (
                    "USB device",
                    self.ids().unwrap().as_ref().unwrap()[i].clone(),
                )
            };
            ui.subtitle = name.into();
            ui.reader(&body);
            ui.button(Back, "Back", [22, 394, 112, 40], '\u{e72b}', false);
            ui.button(Use, "Use in Config", [142, 394, 232, 40], '\u{e710}', true);
            return;
        }
        if self.screen == Results {
            ui.title = "USB results".into();
            ui.subtitle = "Devices that disconnected".into();
            ui.label(22, 84, "Select the switch’s hub to add it to Config.");
        } else {
            ui.tabs((Devices, "Displays"), (Usb, "USB devices"), self.screen);
        }
        let start = self.page * 4;
        if self.screen == Devices {
            match self.inventory.as_ref().map(|inv| &inv.displays) {
                Some(Ok(items)) => {
                    if items.is_empty() {
                        ui.label(24, 170, "No displays found.")
                    }
                    for (i, m) in items.iter().enumerate().skip(start).take(4) {
                        ui.row(
                            Row(i),
                            124 + (i - start) as i32 * 58,
                            '\u{e7f4}',
                            &m.description,
                            input_text(m.input),
                        );
                    }
                }
                Some(Err(e)) => ui.label(24, 170, format!("Display scan failed. {e}")),
                None => ui.label(24, 170, "Reading display inputs…"),
            }
        } else {
            match self.ids() {
                Some(Ok(items)) => {
                    if items.is_empty() {
                        ui.label(
                            24,
                            170,
                            if self.screen == Results {
                                "No changes detected. Try the comparison again."
                            } else {
                                "No USB devices found."
                            },
                        )
                    }
                    for (i, id) in items.iter().enumerate().skip(start).take(4) {
                        let (name, path) = id.rsplit_once('\\').unwrap_or((id, ""));
                        ui.row(
                            Row(i),
                            124 + (i - start) as i32 * 58,
                            '\u{e88e}',
                            name,
                            path,
                        );
                    }
                }
                Some(Err(e)) => ui.label(24, 170, format!("USB scan failed. {e}")),
                None => ui.label(24, 170, "Scanning USB devices…"),
            }
        }
        ui.pager(355, self.page, self.pages());
        if self.screen == Results {
            ui.button(
                Go(Devices),
                "Devices",
                [22, 394, 122, 40],
                '\u{e72b}',
                false,
            );
        } else {
            ui.button(Scan, "Refresh", [22, 394, 122, 40], '\u{e72c}', false);
        }
        ui.button(
            Go(Find),
            "Find USB switch",
            [152, 394, 222, 40],
            '\u{e88e}',
            true,
        );
    }
    fn history(&self, ui: &mut Scene) {
        ui.title = "Activity log".into();
        if let Some(i) = self.selected {
            ui.subtitle = "Event details".into();
            ui.reader(&self.entries[i]);
            ui.button(Back, "Back to log", [22, 394, 352, 40], '\u{e72b}', false);
            return;
        }
        ui.subtitle = "Most recent first".into();
        if self.entries.is_empty() && self.notice.is_empty() {
            ui.label(24, 140, "No activity recorded yet.")
        }
        let start = self.page * 5;
        for (i, entry) in self.entries.iter().enumerate().skip(start).take(5) {
            let (stamp, message) = if is_timestamp(entry) {
                (&entry[..19], &entry[20..])
            } else {
                ("Activity", entry.as_str())
            };
            let lower = message.to_ascii_lowercase();
            let glyph = if [
                "fail",
                "error",
                "no ddc/ci reply",
                "invalid",
                "could not",
                "problem",
                "not found",
            ]
            .iter()
            .any(|w| lower.contains(w))
            {
                '\u{e7ba}'
            } else if lower.contains("— verified") {
                '\u{e73e}'
            } else {
                '\u{e946}'
            };
            ui.row(
                Row(i),
                84 + (i - start) as i32 * 60,
                glyph,
                message
                    .split(" — verified")
                    .next()
                    .unwrap_or_default()
                    .lines()
                    .next()
                    .unwrap_or_default(),
                stamp,
            );
        }
        ui.pager(394, self.page, self.pages());
    }
    fn more(&self, ui: &mut Scene) {
        let (version, body) = match &self.update {
            update::State::Available(r) => (r.version.as_str(), r.notes.as_str()),
            _ => (update::CURRENT, include_str!("../../docs/RELEASE_NOTES.md")),
        };
        if self.screen == Notes {
            ui.title = "Release notes".into();
            ui.subtitle = format!("x-switch  {version}");
            ui.reader(if body.trim().is_empty() {
                "No notes were published for this release."
            } else {
                body.trim()
            });
            ui.button(
                Go(More),
                "Back to More",
                [22, 394, 352, 40],
                '\u{e72b}',
                false,
            );
            return;
        }
        ui.title = "More".into();
        ui.subtitle = format!("x-switch  ·  {}", update::CURRENT);
        ui.button(
            Login,
            "Start at login",
            [22, 87, 352, 49],
            '\u{e77b}',
            self.login,
        );
        use update::State::*;
        let (action, title, detail) = match &self.update {
            Idle => (
                Check,
                "Check for updates",
                "Look for a new version on GitHub".into(),
            ),
            Checking => (Check, "Checking for updates…", "Contacting GitHub".into()),
            UpToDate => (Check, "You’re up to date", "Check again".into()),
            Available(r) => (
                Install,
                "Install update",
                format!("Install {} and restart x-switch", r.version),
            ),
            Installing(v) => (Check, "Installing update…", v.clone()),
            Handover => (Check, "Restarting…", String::new()),
            Failed(_) => (
                Check,
                "Update failed",
                "Try again or see the log for details".into(),
            ),
        };
        ui.row(action, 148, '\u{e895}', title, detail);
        ui.row(
            Go(Notes),
            212,
            '\u{e8a5}',
            "Release notes",
            format!("What’s new in {version}"),
        );
        ui.row(
            Go(Find),
            276,
            '\u{e88e}',
            "Find USB switch",
            "Identify the hub by switching away",
        );
        ui.button(Quit, "Quit x-switch", [22, 394, 352, 40], '\u{e7e8}', false);
    }
    pub(super) fn pages(&self) -> usize {
        match self.screen {
            Log => self.entries.len().div_ceil(5),
            Switch => self.status.monitors.len().div_ceil(3),
            Devices => self
                .inventory
                .as_ref()
                .and_then(|i| i.displays.as_ref().ok())
                .map_or(0, Vec::len)
                .div_ceil(4),
            _ => self
                .ids()
                .and_then(|r| r.as_ref().ok())
                .map_or(0, Vec::len)
                .div_ceil(4),
        }
        .max(1)
    }
}

fn input_text(input: Option<u8>) -> String {
    input.map_or_else(
        || "No DDC/CI reply".into(),
        |n| format!("{}   ·   0x{n:02X}", worker::input_name(n)),
    )
}
