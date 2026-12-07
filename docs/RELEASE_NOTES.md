# x-switch: first release

x-switch is a small Windows tray app that moves your monitors to the right computer when you press the button on a USB switch shared with another computer. It changes the monitors' inputs over DDC/CI when the switch's USB hub leaves or returns to this PC.

- **Tray icon and menu.** The icon colour shows where the monitors are and when something needs attention. The menu switches manually, opens the config and log, and lists detected monitors and USB devices to help with setup.
- **Automatic switching with verification.** x-switch reads each monitor's input back after switching and retries if a monitor did not change.
- **Start at login.** Turn it on from the tray menu or during installation.
- **Installer.** Installs for the current user without administrator rights. Windows SmartScreen may warn because the installer is not Authenticode-signed.
- **In-app updates.** Use "Check for updates" in the tray menu. Updates are downloaded from GitHub Releases, verified against a signature, and installed only when you choose.

Verify downloads against `SHA256SUMS.txt`.
