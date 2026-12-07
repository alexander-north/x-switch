# x-switch

x-switch is a small Windows system-tray app that moves your monitors to the right computer when you press the button on a USB switch shared between two computers. When the switch's USB hub disappears from this PC, x-switch tells the configured monitors over DDC/CI to change to the other computer's input; when the hub comes back, it switches them back to this PC's input.

## How it works

- x-switch watches for the USB devices listed in the config. If any of them is present, the switch is on this PC.
- When that changes, it sets each monitor's input with DDC/CI VCP code `0x60` (input select).
- It reads the input back to verify each switch and retries a few times if the monitor did not change.

## Install

Download `x-switch_<version>_x64-setup.exe` from the [latest release](https://github.com/alexander-north/x-switch/releases/latest) and run it. It installs for the current user without administrator rights. Windows SmartScreen may warn because the installer is not Authenticode-signed. The installer offers "Start at login"; you can change it later from the tray menu. x-switch then lives in the notification area.

## Updates

x-switch checks GitHub Releases for a newer version about a minute after it starts and every 12 hours. "Check for updates" in the tray menu checks immediately. A new version is downloaded and verified against a signature, then installed only when you choose "Install update" in the tray menu; x-switch then restarts as the new version. `x-switch.exe --update` checks and installs from the command line. Set `check_for_updates = false` in the config to turn off the automatic checks.

## Build from source

Requires Windows and the Rust toolchain pinned in `rust-toolchain.toml`.

```
cargo build --release --locked
```

The app is `target\release\x-switch.exe`. To build the installer too, install [NSIS](https://nsis.sourceforge.io/) and run this from the repository root, with the version from `Cargo.toml`:

```
makensis /INPUTCHARSET UTF8 /DVERSION=0.1.0 installer\x-switch.nsi
```

It writes `target\release\x-switch_<version>_x64-setup.exe`.

Checks:

```
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
python -m unittest discover -s tests/release -v
```

## Configure

The config file is `%APPDATA%\x-switch\config.toml`. It is created with a commented template on first run. The log is `%LOCALAPPDATA%\x-switch\x-switch.log`.

Use "Show detected devices" in the tray menu to find the values to enter. It writes and opens a text file listing the DDC-capable monitors (with their device interface path and current input code) and the connected USB devices (instance IDs). To identify the switch's hub, compare the list with the switch on this PC and on the other computer.

```toml
other_name = "Mac"            # label for the other computer
usb_devices = ['USB\VID_05E3&PID_0610\5&1a2b3c4d&0&1']   # instance IDs of the switch's hub as seen by this PC; present = switch is on this PC

[[monitors]]
name = "left"
device = '\\?\DISPLAY#DELA198#4&1a2b3c4d&0&UID4353#{e6f07b5f-ee97-4a90-b076-33f57bf4eaa7}'
pc_input = 0x0F      # DisplayPort 1
other_input = 0x12   # HDMI 2
```

Add one `[[monitors]]` section per monitor. Saved changes to the config are picked up within a few seconds. Common input codes (they vary by monitor; "Show detected devices" shows the current one):

| Code | Input |
| --- | --- |
| `0x0F` | DisplayPort 1 |
| `0x10` | DisplayPort 2 |
| `0x11` | HDMI 1 |
| `0x12` | HDMI 2 |
| `0x1B` | USB-C |

## Tray menu

The tray icon is blue while the monitors are on this PC, purple while they are on the other computer, amber when a switch could not be verified or the config needs attention, and grey until the switch has been seen. Its tooltip shows the status. Right-click it for:

- the current status
- Switch to this PC
- Switch to the other computer (labelled with `other_name`)
- Start at login (adds x-switch to the per-user Run registry key)
- Open config
- Open log
- Show detected devices
- Check for updates
- Quit

## Limits

- Windows only.
- This PC must be on and awake for switching in either direction.
- The monitors must have DDC/CI enabled in their on-screen menu.
- Only one instance runs at a time.
- If the switch is not on this PC when x-switch starts, the monitors are left alone until it has been seen here once.

## Releasing

Pushing to main publishes a release; see [docs/RELEASING.md](docs/RELEASING.md).

## License

Apache License 2.0. See `LICENSE` and `NOTICE`.
