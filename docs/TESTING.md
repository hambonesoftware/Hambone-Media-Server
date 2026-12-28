# Test evidence and release gate

## Flagship workflow

The source of truth is the machine-readable `tests/flagship_features.json`.
A feature is covered only when the corresponding real tests execute and
pass; incomplete required features remain explicit gaps. Device-dependent
acceptance is distinguished from automated evidence.

`.github/workflows/flagship.yml` executes:

- Linux: locked Rust all-target tests with **real** FFmpeg and FFprobe fixtures,
  actual binary HTTP/HTTPS, media decoding, full HD and adaptive preparation, explicit CPU PQ/HLG SDR conversion with decoded luma and verified output color tags,
  selectable tracks, fast-stream initial decoded segment before final encoding,
  current media/account permissions and cancellation, explicit download policy
  and active interruption, metadata provider simulation and chapters,
  grouped library queries, catalogue mutation and measured timings,
  actual separately built pinned 0.7 executable upgrade/restore.
- Windows: locked Rust build, actual Explorer and native HWND setup with
  default choices, folder dialog, one executable/owned child, startup
  opt-in (in disposable runner only), stop/restart, backup and restore
  with retained snapshot, and native setup screenshots. A skipped native GUI
  is a **failure**, not visual acceptance.
- Browser: actual loopback server, generated video/audio/PNG files, desktop,
  tablet-sized layout and touch-capable 390px viewport. Real login, library
  scan, posters/backdrops/details, search, groups, duplicate candidate review,
  queue/shuffle/repeat/photo slideshow, source playback/seek/resume, conversion,
  adaptive and fast playback, chapters and error/recovery, rating/library
  permissions, sessions, metadata edit, opt-in original download and shell
  cache privacy. The GUI metadata-provider flow uses an isolated simulated
  provider; credentials from a real owner aren't used. Actual browser timing
  and inspected screenshots have their own proof. The app does not cache
  private media, tokens or library metadata in its service worker.

Candidate results are not release artifacts. Final release mode requires
all required product gaps closed as well as exact same-commit/same-attempt
passing reports. The package includes the coverage report. The gate's own
unit tests validate missing/skip/stale/mismatched failures. Review the
screen captures separately; PNG integrity is not aesthetic acceptance.
See [FLAGSHIP-ACCEPTANCE.md](FLAGSHIP-ACCEPTANCE.md).

## Repeat on test equipment

Required prerequisites: official Rust toolchain, trusted FFmpeg/FFprobe,
OpenSSL, Python pexpect, Playwright Chromium, native Windows Explorer
and Pillow for native screenshot capture. Only use generated disposable
test data and a new profile.

```sh
cargo fmt --all --check
cargo build --locked
python tests/test_flagship_gate.py
python tests/flagship_gate.py run linux --report evidence/linux/report.json
python tests/flagship_gate.py run browser --report evidence/browser/report.json
```

For upgrade tests, separately compile the pinned 0.7 source checkout
and set HAMBONE_PREVIOUS_SOURCE/HAMBONE_PREVIOUS_BIN as in the workflow.
On the disposable Windows runner set the release HMS_BIN and run the
Windows group; never run the actual startup registry toggle against a
personal Windows profile. Screenshots use HMS_VISUAL_DIR and
HMS_WINDOWS_VISUAL_DIR. The workflow sets required group, incremental HLS,
and duplicate feature flags.

Actual user PC installation, iOS Safari Home Screen behavior, Wi-Fi/private
VPN routing, AirPlay receivers, real GPU drivers and the user's live TMDB
account are not simulated into a pass. Test the appropriate capabilities
on the actual user's equipment after approval; document any failure and
do not claim unsupported capabilities.
