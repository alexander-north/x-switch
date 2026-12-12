//! A draft survives navigation, including incomplete edits to input codes.
use crate::{config::Config, worker::Display};
use std::{fs, io::Write, path::Path};
use toml_edit::{Array, ArrayOfTables, DocumentMut, Table, Value};

#[derive(Default)]
pub(super) struct Draft {
    original: String,
    pub dirty: bool,
    pub raw: Option<String>,
    pub name: String,
    pub usb: String,
    pub checks: bool,
    pub displays: Vec<Fields>,
    pub index: usize,
}

#[derive(Default)]
pub(super) struct Fields {
    original: Option<usize>,
    pub name: String,
    pub device: String,
    pub pc: String,
    pub other: String,
}

fn code(s: &str, index: usize) -> Result<u8, String> {
    let s = s.trim();
    let n = match s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        Some(hex) => u8::from_str_radix(hex, 16),
        None => s.parse(),
    };
    n.ok().filter(|n| *n > 0).ok_or_else(|| {
        format!(
            "Display {} needs inputs from 1 to 255 (e.g. 0x0F).",
            index + 1
        )
    })
}

fn set(table: &mut Table, key: &str, mut value: Value) {
    if let Some(old) = table.get(key).and_then(|item| item.as_value()) {
        if old.as_str().is_some_and(|s| Some(s) == value.as_str())
            || old
                .as_integer()
                .is_some_and(|n| Some(n) == value.as_integer())
            || old.as_bool().is_some_and(|b| Some(b) == value.as_bool())
        {
            return;
        }
        *value.decor_mut() = old.decor().clone();
    }
    table[key] = toml_edit::Item::Value(value);
}

impl Draft {
    pub fn load(path: &Path) -> Result<Self, String> {
        fs::read_to_string(path)
            .map(Self::from_text)
            .map_err(|e| format!("Could not read settings. {e}"))
    }

    pub fn from_text(original: String) -> Self {
        // Allow repairs in place for broken files and nonstandard inline table layouts.
        if let Ok(cfg) = toml::from_str::<Config>(&original) {
            if original.parse::<DocumentMut>().is_ok_and(|doc| {
                doc.get("monitors")
                    .is_none_or(|m| m.is_array_of_tables() || cfg.monitors.is_empty())
            }) {
                return Self {
                    original,
                    name: cfg.other_name,
                    usb: cfg.usb_devices.join("\n"),
                    checks: cfg.check_for_updates,
                    displays: cfg
                        .monitors
                        .into_iter()
                        .enumerate()
                        .map(|(i, m)| Fields {
                            original: Some(i),
                            name: m.name,
                            device: m.device,
                            pc: format!("0x{:02X}", m.pc_input),
                            other: format!("0x{:02X}", m.other_input),
                        })
                        .collect(),
                    ..Self::default()
                };
            }
        }
        Self {
            raw: Some(original.clone()),
            original,
            ..Self::default()
        }
    }

    pub fn add_usb(&mut self, id: &str) {
        if !self.usb.lines().any(|s| s.trim().eq_ignore_ascii_case(id)) {
            self.usb = format!("{}\n{id}", self.usb.trim_end()).trim_start().into();
        }
    }

    pub fn add_display(&mut self, d: &Display) {
        if let Some(i) = self
            .displays
            .iter()
            .position(|m| m.device.trim().eq_ignore_ascii_case(&d.device))
        {
            self.index = i;
        } else {
            self.index = self.displays.len();
            self.displays.push(Fields {
                name: d.description.clone(),
                device: d.device.clone(),
                pc: d.input.map(|n| format!("0x{n:02X}")).unwrap_or_default(),
                ..Fields::default()
            });
        }
    }

    fn render(&self) -> Result<String, String> {
        if let Some(raw) = &self.raw {
            return Ok(raw.clone());
        }
        let mut doc = self
            .original
            .parse::<DocumentMut>()
            .map_err(|e| e.to_string())?;
        let root = doc.as_table_mut();
        set(root, "other_name", self.name.trim().into());
        set(root, "check_for_updates", self.checks.into());
        let ids: Vec<_> = self
            .usb
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        if ids.is_empty() {
            return Err("Add a USB switch ID in General or Devices.".into());
        }
        if !root
            .get("usb_devices")
            .and_then(|v| v.as_array())
            .is_some_and(|a| a.iter().filter_map(Value::as_str).eq(ids.iter().copied()))
        {
            set(
                root,
                "usb_devices",
                Value::Array(ids.into_iter().collect::<Array>()),
            );
        }
        if self.displays.is_empty() {
            return Err("Add at least one display in Devices.".into());
        }
        let old = root.get("monitors").and_then(|v| v.as_array_of_tables());
        let mut monitors = ArrayOfTables::new();
        for (i, m) in self.displays.iter().enumerate() {
            let mut t = m
                .original
                .and_then(|j| old?.get(j))
                .cloned()
                .unwrap_or_default();
            set(&mut t, "name", m.name.trim().into());
            set(&mut t, "device", m.device.trim().into());
            set(&mut t, "pc_input", i64::from(code(&m.pc, i)?).into());
            set(&mut t, "other_input", i64::from(code(&m.other, i)?).into());
            monitors.push(t);
        }
        root["monitors"] = toml_edit::Item::ArrayOfTables(monitors);
        Ok(doc.to_string())
    }

    pub fn save(&mut self, path: &Path) -> Result<(), String> {
        let text = self.render()?;
        Config::parse(&text)?;
        let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
        let mut file = fs::File::create_new(&tmp).map_err(|e| e.to_string())?;
        let result = file
            .write_all(text.as_bytes())
            .and_then(|_| file.sync_all());
        drop(file);
        if let Err(e) = result.and_then(|_| {
            if fs::read_to_string(path)? != self.original {
                return Err(std::io::Error::other(
                    "Settings changed on disk. Reload before saving.",
                ));
            }
            fs::rename(&tmp, path)
        }) {
            let _ = fs::remove_file(tmp);
            return Err(e.to_string());
        }
        let index = self.index;
        *self = Self::from_text(text);
        self.index = index.min(self.displays.len().saturating_sub(1));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn editing_and_removing_displays_keeps_the_correct_comments_and_inputs() {
        let mut d = Draft::from_text(
            r#"other_name = "Mac" # laptop
usb_devices = ['hub']
[[monitors]]
name='left'
device='one'
pc_input=15
other_input=18
[[monitors]]
name='right' # desk
device='two'
pc_input=0x10
other_input=17
"#
            .into(),
        );
        d.displays.remove(0);
        d.displays[0].name = "Centre".into();
        d.displays[0].other = "0x1B".into();
        d.checks = false;
        let text = d.render().unwrap();
        assert!(text.contains("# laptop") && text.contains("# desk") && text.contains("0x10"));
        let c = Config::parse(&text).unwrap();
        assert!(!c.check_for_updates);
        assert_eq!(c.monitors.len(), 1);
        assert_eq!(c.monitors[0].device, "two");
        assert_eq!(c.monitors[0].other_input, 27);
        assert_eq!(c.monitors[0].name, "Centre");
    }

    #[test]
    fn invalid_toml_is_available_for_repair() {
        let text = "other_name = [";
        let d = Draft::from_text(text.into());
        assert_eq!(d.raw.as_deref(), Some(text));
        assert_eq!(d.render().unwrap(), text);
    }

    #[test]
    fn save_preserves_comments_and_rejects_invalid_or_stale_edits() {
        let dir = crate::test_dir("draft");
        let path = dir.join("config.toml");
        fs::write(&path, crate::config::TEMPLATE).unwrap();
        let mut d = Draft::load(&path).unwrap();
        d.add_usb(r"USB\HUB");
        d.add_usb(r"usb\hub");
        let display = Display {
            description: "Centre".into(),
            device: r"\\?\DISPLAY#test".into(),
            input: Some(15),
        };
        d.add_display(&display);
        d.add_display(&display);
        assert!(d.save(&path).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), crate::config::TEMPLATE);
        d.displays[0].other = "0x12".into();
        d.save(&path).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("# One section per monitor"));
        let c = Config::parse(&text).unwrap();
        assert_eq!(c.usb_devices, [r"USB\HUB"]);
        assert_eq!(c.monitors[0].other_input, 18);
        fs::write(&path, "# external change").unwrap();
        assert!(d.save(&path).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "# external change");
        fs::remove_dir_all(dir).unwrap();
    }
}
