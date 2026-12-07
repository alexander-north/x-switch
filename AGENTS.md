# Agent instructions

## Start here
- x-switch is a Windows-only Rust system-tray app. `README.md` covers behaviour, configuration, and the build and check commands.
- `src/core.rs` holds the platform-independent switching state machine and its unit tests. The other modules are Win32.
- Hardware behaviour (DDC/CI, USB detection) cannot be tested in CI. Check it on a real desk setup with a USB switch and DDC/CI monitors, and say so when that was not possible.
- Pushing to main publishes a release automatically once CI passes. See `docs/RELEASING.md`.
- Inspect `git status` before editing. Preserve existing work and limit staging to your own files.

## Own verification
- Run as much testing as is feasible before handing work back for review: `cargo fmt --check`, `cargo clippy --all-targets --locked -- -D warnings`, and `cargo test --locked`. When touching the release scripts or workflow, also run `python -m unittest discover -s tests/release -v`.
- Put switching logic in `src/core.rs` where it can be unit tested, and keep the Win32 modules thin.
- Fix failures caused by your changes. Add meaningful regression coverage for bugs and substantive behaviour changes.
- Report what changed, what you verified, and any remaining gaps or blockers. State clearly when a check could not run.

## Keep the repository tidy
- Put temporary notes, working Markdown, plans, logs, screenshots, and other scratch artifacts in `.tmp/`, which is ignored by Git. Create it as needed.
- Keep durable source files and agreed documentation outside `.tmp/`. Never commit secrets or temporary artifacts.
- Keep changes focused and preserve unrelated work.

## Keep documentation lean and current
- The documentation is `README.md`, plus `docs/RELEASING.md` for the release pipeline and `docs/RELEASE_NOTES.md` for the notes shown on GitHub Releases and in the app. Do not add a spec, status, or design document.
- Update `README.md` in the same change as the behaviour it describes, and update `docs/RELEASE_NOTES.md` when user-visible behaviour changes. Remove obsolete guidance and avoid duplicate explanations.
- Keep `README.md` limited to orientation, configuration, and the build and check commands that actually exist.
