# Verification

## Native 0.4 baseline verification

Verified on Linux using synthetic media and disposable accounts, not the
owner's PC or media:

- Twenty-one Rust tests with real FFmpeg enabled: authentication, direct byte
  ranges, path traversal, host/origin and cookie policy, login rate limiting,
  library isolation, session-specific revocation, favorites and collections,
  metadata precedence (local JSON/NFO/manual), safe sidecar caption/artwork
  retrieval, password changes, backup/restore, fixed hardware profile
  arguments, actual progressive FFmpeg conversion and cancellation, HLS job
  ownership, safe manifest/filename parsing, aligned multi-segment 360p/720p/1080p
  encodes and decoding of all three variants.
- Real binary HTTP smoke covers login/logout and range bytes, FFprobe
  technical inspection, actual H.264 fragmented MP4, real HLS master,
  all three variants verified by FFprobe as H.264 at their advertised heights,
  unauthenticated and cross-account job denial, cancellation, local
  subtitle/artwork and embedded text track delivery with shifted cue timing,
  favorites/collections and saved progress.
- Real binary HTTPS smoke checks trusted ephemeral CA, private HTTPS
  transport, hostname/port/origin checks, Secure cookies, logout, unsafe
  binding rejection and rate limit spoof protection.
- JavaScript source syntax checked. Bundled hls.js is the unmodified
  integrity-verified npm 1.7.5 light distribution.
- 0.2 Windows and Linux build/actual HTTP/HTTPS CI passed. Initial Chromium
  test hit Playwright string-eval incompatibility with the server's
  deliberate unsafe-eval prohibition; the test now polls from Python without
  relaxing script CSP. The new browser job exercises seek/resume and HLS.
  Check Actions for the actual 0.3 outcome; browser UI or ABR switching should
  only be marked verified when that corresponding test passes.
- GPU profile arguments are tested, but actual GPU acceleration requires a
  supported local GPU, installed driver and FFmpeg build. Startup runs a
  real synthetic GPU encode before enabling the chosen profile. Physical
  Windows install/launcher, LAN client and iOS acceptance are not verified.
  TV/DVR and iOS PWA excluded.

- Native first-run setup smoke creates an administrator via hidden password
  prompt, saves private launcher settings and preserves them on repeat.
- Tray's native Windows crate cross-target type-check and config parser test
  are part of verification; the actual local marker shutdown smoke checks
  normal server termination. Real Windows desktop icon/menu is not visually
  tested on the operator's PC. Windows Actions must build both executables.

## 0.5 regression checks

The new milestone checks explicit audio stream selection with generated diagnostic tones, independently decoded progressive and HLS output, local metadata and rating filters, and denial of cached HLS and other media endpoints after tightening a restricted account’s rating. Run the full suite before treating a new package as validated.

## 0.6 PWA regression checks

The independently pinned client snapshot is embedded in the executable; explicit reviewed overrides must pass the allowlisted loader. New tests check correct static types, service worker scope, generated private CA/leaf certificate validation and trusted HTTPS without modifying trust stores. Mobile viewport browser tests cover local login, direct and adaptive playback, selected audio, favorites/search, offline shell-only behavior, and cache exclusion for protected data; physical Safari and Windows LAN operation still require acceptance on the actual devices.

The single-HMS regression tests the same binary's hidden engine mode, local account, ownership nonce and graceful stop. Windows CI builds one GUI executable and runs a native setup/child/login/exit smoke if an Explorer notification area is available; a skip does not establish UI acceptance.

## Repeat locally

```sh
cargo fmt --check
HAMBONE_TEST_FFMPEG=/usr/bin/ffmpeg cargo test --locked --all-targets
cargo build --locked
python tests/http_smoke.py
python tests/tls_smoke.py
python tests/client_smoke.py
python tests/lan_cert_smoke.py
python tests/setup_smoke.py
python tests/tray_stop_smoke.py
python tests/ratings_smoke.py
python tests/milestone_smoke.py
node --check web/app.js
```

Linux smoke scripts need FFmpeg, FFprobe, OpenSSL and Python pexpect. The
test-only encoder environment variable activates real FFmpeg fixture tests.
Optional browser fixture needs Python Playwright and installed Chromium
(`CHROMIUM_BIN` or Playwright's browser); run `python tests/browser_smoke.py` and `python tests/pwa_browser_smoke.py`.
All fixtures are temporary, use no user media, and never change firewall
settings.
