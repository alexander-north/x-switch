# x-switch

x-switch is a small Windows app that moves your monitors between two computers when you press the button on a shared USB switch. It runs in the system tray and has a compact window for checking inputs and switching manually.

## How it works

- x-switch listens for USB changes and checks periodically as a fallback. If any configured device is present, the switch is on this PC.
- Automatic switching starts 200 ms after x-switch detects the USB switch on this PC or 500 ms after it disappears. The longer wait filters out brief USB dropouts. Manual switching starts immediately.
- x-switch checks and changes monitor inputs in parallel using DDC/CI VCP code `0x60` (input select). Each monitor can change input as soon as its own check finishes.
- An early read checks whether each monitor switched. A monitor that stops replying after accepting a command gets extra time before another write. The log records input codes and timings.
- After wake, x-switch discards pending commands, waits three seconds, and starts watching again. A failed USB check blocks automatic switching until detection recovers. Manual switching remains available.

## Install

Download `x-switch_<version>_x64-setup.exe` from the [latest release](https://github.com/alexander-north/x-switch/releases/latest) and run it. It installs for the current user without administrator rights. Windows SmartScreen may warn because the installer is not Authenticode-signed. The installer offers "Start at login"; you can change it later from the tray menu. x-switch then lives in the notification area.

## Updates

x-switch checks GitHub Releases for a newer version about a minute after it starts and every 12 hours. "Check for updates" in the tray menu checks immediately. "Release notes" shows the available update's notes, or the installed version's notes when there is no offer. Choosing "Install update" downloads the installer, verifies its signature, installs it and restarts x-switch. `x-switch.exe --update` checks and installs from the command line. Set `check_for_updates = false` in the config to turn off the automatic checks. Unreadable or malformed TOML defers background checks.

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

With a configured switch and all monitors on this PC, `cargo test --locked read_only_desk_check -- --ignored --nocapture` checks USB presence and monitor inputs without changing them.

## Configure

The config file is `%APPDATA%\x-switch\config.toml`. It is created with a commented template on first run. The log is `%LOCALAPPDATA%\x-switch\x-switch.log`.

1. In **Devices**, choose **Find USB switch** with the switch on this PC. Start the comparison, switch away within 10 seconds and stay away for at least 15 seconds. On return, select a hub that consistently disappears and choose **Use in Config**. Other devices disconnected during the test may also appear.
2. In **Devices → Displays**, select each monitor and choose **Use in Config**. A new display starts with the detected input for this PC if available. Check both input codes and give each display a name.
3. Review **Config → General** and **Displays**, then choose **Save changes**. Drafts survive navigation until you reload or quit. Reload discards the draft and reads the file again.

You can also edit the TOML file directly. This example configures one monitor.

```toml
other_name = "Mac"            # label for the other computer
usb_devices = ['USB\VID_05E3&PID_0610\5&1a2b3c4d&0&1']   # instance IDs of the switch's hub as seen by this PC; present = switch is on this PC

[[monitors]]
name = "left"
device = '\\?\DISPLAY#DELA198#4&1a2b3c4d&0&UID4353#{e6f07b5f-ee97-4a90-b076-33f57bf4eaa7}'
pc_input = 0x0F      # DisplayPort 1
other_input = 0x12   # HDMI 2
```

Add one `[[monitors]]` section per monitor. Use nonblank USB IDs, monitor names and device paths. Saved changes are picked up within a few seconds. If an editor locks the file, x-switch retries and keeps using the last loaded settings. Input codes vary by model. Devices shows the current one when the monitor replies.

| Code | Input |
| --- | --- |
| `0x0F` | DisplayPort 1 |
| `0x10` | DisplayPort 2 |
| `0x11` | HDMI 1 |
| `0x12` | HDMI 2 |
| `0x1B` | USB-C |

## Control window

Left-click the tray icon or launch x-switch from the Start menu to open the window. From a source build, use `target\release\x-switch.exe --window`. Starting at login keeps the window hidden.

Select a computer to switch all monitors. A check mark shows the verified destination. The USB status is separate because a manual switch can leave the keyboard and monitors on different computers. The display list shows each monitor's last input and verification result. Use Next for more than three monitors.

Use the bottom tabs to move between **Switch**, **Config**, **Devices**, **Log** and **More**. Log shows the newest events first. Select a row to read or copy the full entry. More includes start at login, updates, release notes, USB discovery and Quit. The matching tray shortcuts open these views directly. Close the window or press Esc to return to the tray.

## Tray menu

The tray icon is blue while the monitors are on this PC, purple while they are on the other computer, amber when switching, USB detection or configuration needs attention, and grey until the switch has been seen. Its tooltip shows the status. Right-click it for:

- Open x-switch
- the current status and a Monitor status submenu with the last readback for each configured monitor
- Switch to this PC
- Switch to the other computer (labelled with `other_name`)
- Start at login (adds x-switch to the per-user Run registry key)
- Open config
- Open log
- Show detected devices
- Find USB switch
- Release notes
- Check for updates
- Quit

## Limits

- Windows only.
- This PC must be on and awake for switching in either direction.
- The monitors must have DDC/CI enabled in their on-screen menu.
- Only one instance runs at a time.
- If the switch is not on this PC when x-switch starts or resumes, the monitors are left alone until it has been seen here once.

## Releasing

Pushing to main publishes a release; see [docs/RELEASING.md](docs/RELEASING.md).

## License

Apache License 2.0. See `LICENSE` and `NOTICE`.
