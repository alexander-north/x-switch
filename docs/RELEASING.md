# Releases and updates

Every push to main runs CI and, when all checks pass, publishes a Windows release on GitHub Releases. The app's update feed is that release's `latest.json`.

## What CI does

The workflow is `.github/workflows/ci.yml`.

1. **prepare** (push to main only): stamps `Cargo.toml` and `Cargo.lock` with `<major>.<minor>.<workflow run number>`, makes a version-only commit as github-actions[bot], and pushes only the tag `v<version>` for it. Main is not changed. A rerun reuses an existing tag only if its commit has the expected main parent and exactly the stamped file tree. The run number must stay within 1–65535; before it reaches 65535, change the stamping scheme and start a new release series.
2. **windows**: runs the release script tests, checks the versions, runs `cargo fmt`, `clippy` and `cargo test`, builds the release exe and the NSIS installer, then installs it silently, starts the app, upgrades it while running, and uninstalls it. It uploads the unsigned installer as the `installer` artifact.
3. **sign** (releases only, in the `release` environment): builds the signing tool without the key, signs the installer in a step that runs nothing else, verifies the signature against the committed public key and version, and assembles the installer, `.sig`, `latest.json` and `SHA256SUMS.txt` with `scripts/release.py --assemble`.
4. **release** (push to main only): checks the checksums and versions, checks that the source commit is still at the tip of main and that the tag still points at the built commit, and creates the release. It never overwrites an existing release.

Pull requests and manual runs build and smoke-test an unsigned installer; they never sign or publish. A failed check means no release. Failed or superseded runs can leave a tag without a release and consume a patch number; gaps are normal.

## Development versus shipped versions

Main keeps a development version such as `0.1.0` while run 7 ships `0.1.7`. The two version files are `Cargo.toml` and the `x-switch` entry in `Cargo.lock`. Do not copy the shipped patch number back to main; use the release tag to reproduce a shipped build. Change the major or minor version in both files together to start a new release series.

`python scripts/release.py` checks the two files agree; `python -m unittest discover -s tests/release -v` tests stamping and asset assembly. `scripts/prepare-release.py` commits and pushes a tag: it is CI orchestration, not a local check.

## Routine workflow

1. Work on a branch. Update `docs/RELEASE_NOTES.md` when behaviour changes; it becomes both the GitHub release notes and the in-app notes.
2. Merge to main. **Pushing main is a deployment action**: it authorizes publication once the checks pass. Watch the workflow; a push alone does not mean a release exists yet.
3. Confirm the release has the installer, `.sig`, `latest.json` and `SHA256SUMS.txt`.

Fix a bad release with a new main commit, never by moving a tag or replacing an asset. Clients only install newer versions.

## Signing key and recovery

Updates are signed with minisign. The public key is committed in `src/verify.rs`. The private key is the unencrypted minisign key in the secret `XSWITCH_SIGNING_KEY` of the GitHub environment `release`, whose deployment branches are limited to `main`. Only the signing step receives it. Keep a protected backup outside Git, and never log or commit it.

Losing the private key means existing installs cannot trust new updates: they need one manual reinstall of a build with a new public key. Rotate keys deliberately.

Update signing is not Windows Authenticode. Windows sees an unknown publisher and SmartScreen may warn. Do not advise disabling security protections.

The repository must be public so the app can download the feed and installers anonymously. No token is ever embedded in the app.

## How the client updates

The app checks `https://github.com/alexander-north/x-switch/releases/latest/download/latest.json` about a minute after start and every 12 hours, unless `check_for_updates = false` is set in the config. "Check for updates" in the tray menu checks immediately. Choosing "Install update" in the tray menu downloads the installer and verifies its signature for that version before installation. The installer runs silently, replaces the running app, and starts the new version. `x-switch.exe --update` checks and installs from the command line.

## Main-branch protection

The ruleset in [main.ruleset.json](../.github/rulesets/main.ruleset.json) is active on GitHub. It targets `main`, blocks deletion and force-pushes, and requires a pull request with resolved review conversations and an up-to-date branch with passing `prepare` and `windows` checks. `sign` and `release` are not required because they only run after a push to main. There are no bypass actors and no required approvals, so a solo maintainer can merge their own pull requests.

The committed file is a record: changing it does not change the live ruleset. Edit the ruleset under **Settings → Rules → Rulesets** (or through the API) and keep the file and the required check names in step with the workflow's job names. Do not use `[skip ci]`; it leaves the required checks pending. Release tags are not covered, so CI can keep creating them.
