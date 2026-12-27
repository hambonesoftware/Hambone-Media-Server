# Verification

## Native 0.2 development build

Verified on a Linux development host using original synthetic media and
disposable accounts, not the owner's PC or media:

- Ten Rust tests passed with actual FFmpeg enabled, including authentication,
  direct ranges, path traversal, origin/cookie policy, rate limiting, library
  isolation (catalog, direct stream, progress, probe and transcode), local
  metadata overrides, private favorites/collections, password changes,
  backups/restores, and FFmpeg process/stream cleanup.
- Actual compiled binary through HTTP: login and logout, byte-range response
  and returned VP8 video verified with FFprobe; GET and HEAD on transcode,
  converted fragmented MP4 verified to contain H.264, source probe, personal
  favorites and collections, saved progress. No user content.
- Actual executable HTTPS smoke: ephemeral trusted certificate authority,
  hostname/port and origin validation, Secure cookie, plaintext/unsafe binding
  rejection, logout revocation, and forged-forwarded-IP rate limiting.
- JavaScript source syntax check passed. Real browser visual playback and
  keyboard/accessibility review are separate; the earlier browser test could
  not start Chromium on the development host.
- Windows/Linux locked release-build workflow is configured; check Actions
  for the actual new run result. Real Windows install/launcher, LAN client
  and iOS acceptance are not verified. iOS PWA deferred.

## Repeat locally

```sh
cargo fmt --check
HAMBONE_TEST_FFMPEG=/usr/bin/ffmpeg cargo test --locked --all-targets
cargo build --locked
python tests/http_smoke.py
python tests/tls_smoke.py
node --check web/app.js
```

Linux smoke scripts need FFmpeg, FFprobe, OpenSSL and Python pexpect. The
test-only encoder environment variable activates the real FFmpeg unit test.
Optional browser fixture test needs Python Playwright and a Chromium binary
(`CHROMIUM_BIN`), then `python tests/browser_smoke.py`. Tests create temporary
fixtures, never read user media, and never change firewall settings.
