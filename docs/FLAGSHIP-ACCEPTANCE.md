# Flagship acceptance and release contract

The next end-user release is **one integrated product build**, not a series of
minor packages. Preserve the last known-good release until the candidate is
ready. The goal is a polished native Rust product, not a claim of parity
without evidence. Live TV/DVR and native iOS IPA are explicitly excluded.

## Features and the release gate

The machine-readable [feature registry](../tests/flagship_features.json) lists
actual coverage and unfinished required features. Each covered feature names
the automated suites that exercise it. Partial evidence is a **gap**, not a
green checkbox; hardware/browser/provider capabilities needing real equipment
are separately **conditional**. New features must be added to the registry
and exercised with tests. Never change a gap to covered only to make CI green.

The gate independently executes each case, checks its exit status **and**
explicit PASS (or actual named Rust tests), rejects an unexpected skip, and
records the exact Git SHA, manifest digest, platform and Actions attempt.
Three evidence groups are required: Linux real FFmpeg/FFprobe and HTTP/TLS
suite, native Windows GUI, and actual desktop/mobile Chromium. The final
gate rejects missing, incomplete, failed, skipped, mismatched or stale reports.
The gate's self-tests exercise these failure cases. On Linux, the actual
FFmpeg and HLS Rust tests must execute with the encoder configured; Windows
Rust results alone do not imply a Windows GPU encode passed.

Use the candidate branch `feature/flagship...` for private development and
`release/flagship...` only for final acceptance; branch names are for workflow
selection, not visibility (the repository is public). A workflow-dispatch
with `release=true` also invokes the strict gate. All intermediate candidate
tests run, but **only** strict acceptance with zero required feature gaps
creates the final `HMS-flagship-windows-x64` artifact. Older baseline workflow
artifacts are not flagship releases. The package contains one GUI HMS.exe,
documentation, licenses and the coverage report. Do not distribute a staging
artifact. Verify the actual ZIP digest, CRC and executable format and the
exact tested commit before promoting the final release.

## Product quality and visual evidence

The registry is a minimum acceptance floor, not a checklist of mock UI.
Use the actual GUI entry points with generated, rights-cleared fixture files
and isolated accounts/data. Exercise Windows setup, tray, admin, desktop
library/player, mobile PWA, playback, metadata, scanning, ratings and retirement
of sessions/jobs. Include error, permission, empty and recovery states.
Review real browser captures at phone, tablet, desktop and wide desktop
dimensions. No public screenshots or logs may contain personal files, tokens,
passwords, private paths or private URLs. Inspect actual image loading, typography,
spacing, detail hierarchy, focus, contrast, keyboard and touch interaction.
Add timing evidence with exact fixture/capability context; do not infer physical
GPU throughput from software encodes.

## Manual acceptance, explicitly not simulated

- On the user's Windows PC, clean setup, upgrade existing 0.7 and retain
  accounts/settings/media catalog, test real tray behavior, restart and stop.
- On the user's iPhone/iPad, trust only the generated private CA after comparing
  its fingerprint; install actual same-origin HTTPS PWA, test playback and
  network loss. Chromium emulation is not physical iOS Safari.
- If using a real supported GPU or HDR profile, verify its actual encode and
  playback on that GPU and driver. No unverified hardware capability claims.
- TMDB account owner must opt in and enter their own token locally, then test
  a few known movie/single-episode filenames. Synthetic API tests cover matching,
  safety and caching but not live credentials or provider availability.
- No UPnP, automatic firewall/router or trust-store changes; no user media or
  secrets in tests. Do not present unsupported casting, offline download,
  remote access, HDR or bitmap captions as delivered.

## Repeat and audit

Run tests on their respective OS with the normal fixture prerequisites
(FFmpeg/FFprobe, pexpect, Playwright Chromium and native Windows Explorer).
Run `python tests/test_flagship_gate.py` to validate fail-closed behavior.
Use `python tests/flagship_gate.py run <linux|windows|browser> --report evidence/<group>/report.json`
to record results. Run the combined verifier at the same checkout:
`python tests/flagship_gate.py verify --reports evidence --output acceptance/coverage.json --release`.
Release mode explicitly fails when required feature gaps remain.

The initial 0.7 audit deliberately records known gaps. Only close each after
code, test evidence and product quality review. Update this document and
registry with concrete evidence before shipping.

## Release-candidate evidence checkpoint

The integrated 1.0 candidate at `c2bc5dde696a30a4bfce60ab0b43bfafe415e819`
ran the full Linux engine and actual desktop/touch Chromium suites successfully
([run 52214716827](https://github.com/hambonesoftware/Hambone-Media-Server/actions/runs/52214716827)).
The native Windows GUI also reached the explicit workflow PASS after initial
setup, native folder selection, launch-at-sign-in toggle, real local accounts
and playback, owned child stop/restart, private backup, validated restore and
preserved recovery snapshot, old-session denial and graceful exit. The
native suite's process afterward exited nonzero during Python temporary
directory cleanup because SQLite connection context managers don't close
the file on Windows. The acceptance test now explicitly closes both test
inspection connections before cleanup. This correction changes test teardown
only; it does not remove or skip any test or product assertion.

The 30+ browser captures and native first-run, advanced, backup and successful
restore captures were inspected for layout and readable controls; synthetic
cinematic fixture art is original and not user's media. Final strict release
mode re-runs every required suite on the exact candidate with the corrected
teardown, checks same-commit evidence and only packages when all gates pass.
The final coverage report is produced by that run, not copied from this note.
