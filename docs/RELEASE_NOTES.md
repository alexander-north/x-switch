Switching and monitor status

- USB changes now wake x-switch immediately, with periodic checks as a fallback. After sleep, x-switch clears pending switches and waits for USB devices to settle.
- A failed USB check pauses automatic switching until detection recovers. Manual commands still work.
- An earlier read checks for success. Slow monitors get extra time to respond before another command.
- Open Monitor status in the tray to see each monitor’s last input and verification result. The log includes timings and rotates while the app runs.

Setup and updates

- Find USB switch compares two snapshots so you can identify the hub without using the PC while switched away. Show detected devices now runs in the background.
- Blank device IDs and monitor names are rejected. A temporary config lock no longer stops switching.
- Release notes are available from the tray. Monitor configuration errors no longer override the automatic update preference.
