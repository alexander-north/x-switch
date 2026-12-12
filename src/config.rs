//! The user's configuration file.

use crate::core::Side;
use serde::Deserialize;

pub const TEMPLATE: &str = r#"# x-switch configuration. Saved changes are picked up within a few seconds.
#
# Use "Find USB switch" for hub IDs and "Show detected devices" for monitor paths.

# Label for the other computer in the tray menu.
other_name = "Other computer"

# Look for a newer x-switch on GitHub about a minute after starting and every 12 hours.
# Updates are only installed when you choose "Install update" in the tray menu.
check_for_updates = true

# Device instance IDs of the USB switch as this PC sees it. While any of them is connected
# the switch is on this PC. Use single quotes so backslashes are kept as they are.
usb_devices = []
# usb_devices = ['USB\VID_05E3&PID_0610\5&1a2b3c4d&0&1']

# One section per monitor. Input codes vary by model; common ones are
# 0x0F DisplayPort 1, 0x10 DisplayPort 2, 0x11 HDMI 1, 0x12 HDMI 2, 0x1B USB-C.
#
# [[monitors]]
# name = "left"
# device = '\\?\DISPLAY#DELA198#4&1a2b3c4d&0&UID4353#{e6f07b5f-ee97-4a90-b076-33f57bf4eaa7}'
# pc_input = 0x0F
# other_input = 0x12
"#;

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default = "default_other_name")]
    pub other_name: String,
    #[serde(default)]
    pub usb_devices: Vec<String>,
    #[serde(default)]
    pub monitors: Vec<Monitor>,
    /// Whether to look for a newer release in the background.
    #[serde(default = "default_true")]
    pub check_for_updates: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Monitor {
    pub name: String,
    pub device: String,
    pub pc_input: u8,
    pub other_input: u8,
}

fn default_true() -> bool {
    true
}

fn default_other_name() -> String {
    "Other computer".into()
}

impl Config {
    /// Only the update preference matters here. Ignore unrelated schema errors.
    pub fn updates_enabled(text: &str) -> bool {
        #[derive(Deserialize)]
        struct Preferences {
            #[serde(default = "default_true")]
            check_for_updates: bool,
        }
        toml::from_str::<Preferences>(text).is_ok_and(|p| p.check_for_updates)
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let config: Config = toml::from_str(text).map_err(|e| e.to_string())?;
        if config.other_name.trim().is_empty() {
            return Err("other_name is empty".into());
        }
        if config.usb_devices.is_empty() {
            return Err("usb_devices is empty: add the USB switch's device instance ID".into());
        }
        if config
            .usb_devices
            .iter()
            .any(|id| id.trim().is_empty() || id.contains('\0'))
        {
            return Err("usb_devices contains a blank or invalid device ID".into());
        }
        if config.monitors.is_empty() {
            return Err("no [[monitors]] sections: add one per monitor".into());
        }
        for (index, monitor) in config.monitors.iter().enumerate() {
            if [&monitor.name, &monitor.device]
                .iter()
                .any(|v| v.trim().is_empty() || v.contains('\0'))
            {
                return Err(format!(
                    "monitor {} needs a name and device path",
                    index + 1
                ));
            }
            if monitor.pc_input == 0 || monitor.other_input == 0 {
                return Err(format!(
                    "monitor \"{}\": input codes start at 1",
                    monitor.name
                ));
            }
            if config.monitors[..index]
                .iter()
                .any(|m| m.device.eq_ignore_ascii_case(&monitor.device))
            {
                return Err(format!(
                    "monitor \"{}\": device is listed twice",
                    monitor.name
                ));
            }
        }
        Ok(config)
    }

    /// The input each monitor should be on for `side`, as (device, input) pairs.
    pub fn targets(&self, side: Side) -> Vec<(&str, u8)> {
        self.monitors
            .iter()
            .map(|m| {
                let input = match side {
                    Side::Pc => m.pc_input,
                    Side::Other => m.other_input,
                };
                (m.device.as_str(), input)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VALID: &str = r#"
other_name = "Mac"
usb_devices = ['USB\VID_05E3&PID_0610\5&1a2b3c4d&0&1']

[[monitors]]
name = "left"
device = '\\?\DISPLAY#DELA198#1#{e6f07b5f}'
pc_input = 0x0F
other_input = 0x12

[[monitors]]
name = "right"
device = '\\?\DISPLAY#DELA198#2#{e6f07b5f}'
pc_input = 15
other_input = 0x11
"#;

    #[test]
    fn parses_hex_inputs_and_literal_device_paths() {
        let config = Config::parse(VALID).unwrap();
        assert_eq!(config.other_name, "Mac");
        assert_eq!(
            config.usb_devices,
            [r"USB\VID_05E3&PID_0610\5&1a2b3c4d&0&1"]
        );
        assert_eq!(
            config.targets(Side::Pc),
            [
                (r"\\?\DISPLAY#DELA198#1#{e6f07b5f}", 0x0F),
                (r"\\?\DISPLAY#DELA198#2#{e6f07b5f}", 0x0F)
            ]
        );
        assert_eq!(
            config.targets(Side::Other),
            [
                (r"\\?\DISPLAY#DELA198#1#{e6f07b5f}", 0x12),
                (r"\\?\DISPLAY#DELA198#2#{e6f07b5f}", 0x11)
            ]
        );
    }

    #[test]
    fn template_parses_but_is_reported_as_unconfigured() {
        let error = Config::parse(TEMPLATE).unwrap_err();
        assert!(error.contains("usb_devices"), "{error}");
    }

    #[test]
    fn rejects_incomplete_or_ambiguous_configuration() {
        let no_monitors = "usb_devices = ['USB\\X']";
        assert!(Config::parse(no_monitors).unwrap_err().contains("monitors"));

        let duplicate = VALID.replace("DELA198#2", "dela198#1");
        assert!(Config::parse(&duplicate).unwrap_err().contains("twice"));

        let out_of_range = VALID.replace("0x12", "0x112");
        assert!(Config::parse(&out_of_range).is_err());

        let unknown_key = format!("{VALID}\nother_inptu = 3\n");
        assert!(Config::parse(&unknown_key).is_err());
    }

    #[test]
    fn update_checks_default_on_and_are_readable_from_an_unfinished_config() {
        assert!(Config::parse(VALID).unwrap().check_for_updates);
        assert!(Config::updates_enabled(TEMPLATE));
        let off = TEMPLATE.replace("check_for_updates = true", "check_for_updates = false");
        assert!(!Config::updates_enabled(&off));
        assert!(!Config::updates_enabled("not toml ="));
        assert!(!Config::updates_enabled(&format!(
            "{off}\n[[monitors]]\npc_inptu = 1"
        )));
        assert!(Config::updates_enabled(&format!("{VALID}\nextra = 3")));
    }

    #[test]
    fn rejects_blank_identifiers_and_names() {
        for bad in [
            VALID.replace("usb_devices = [", "usb_devices = ['', "),
            VALID.replace("usb_devices = [", "usb_devices = ['  ', "),
            VALID.replace("left", "  "),
            VALID.replace(r"\\?\DISPLAY#DELA198#1#{e6f07b5f}", ""),
        ] {
            assert!(Config::parse(&bad).is_err());
        }
    }
}
