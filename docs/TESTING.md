# Verification

## Verified on development Linux host

- Installed official Rust toolchain, generated Cargo.lock, ran `cargo check --locked`, `cargo fmt`, `cargo test --locked --all-targets` (4 tests with multiple assertions), and `cargo build --locked`.
- Router tests: local accounts and password handling, admin-only scan, unauthenticated/invalid login rejection, complete and single-range bytes (206/416/HEAD), path traversal rejection, per-user progress, missing files, session logout/expiry, browser cookie controls, origin/host guard.
- Actual compiled binary/socket smoke: `python tests/http_smoke.py` passed. Created a test-only account via interactive password prompt, launched on a random loopback port, checked embedded admin page, login rejection and success, origin restriction, cookie auth, scanned a temporary synthetic video, verified partial bytes and full VP8 media returned exactly (FFprobe validation), saved/read progress and revoked session on logout. No personal media or credentials used.
- Browser playback smoke script is included but could not run because Chromium executable was absent and the official browser download was unavailable (HTTP 403). Do not claim visual browser playback or native device playback verified.
- Windows CI configured for locked tests and release build/artifact. Actual run outcome, PC and iPhone acceptance still pending.

## Repeat locally

```sh
cargo fmt --check
cargo test --locked --all-targets
cargo build --locked
```

Optional Linux live HTTP fixture test: install FFmpeg/FFprobe and Python
`pexpect`; run `python tests/http_smoke.py`. Optional browser fixture smoke also
requires Python Playwright and a Chromium binary (`CHROMIUM_BIN`); run
`python tests/browser_smoke.py`. Both generate disposable test video and random
test credentials locally. They do not touch user media.
