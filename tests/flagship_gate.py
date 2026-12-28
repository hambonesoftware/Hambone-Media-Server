"""Fail-closed product acceptance runner. Only generated test fixtures may be used.

A normal candidate verifies execution evidence, even when planned requirements
are still gaps. A release candidate must additionally have no unresolved required
feature gaps. Conditional/manual hardware acceptance remains explicit in the report.
"""
from __future__ import annotations
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import sys
import time

ROOT = Path(__file__).resolve().parents[1]
MANIFEST = ROOT / "tests/flagship_features.json"
STATES = {"covered", "gap", "conditional", "excluded"}
EXPECTED = {"linux", "windows", "browser"}
TIMEOUT = 900

def git_commit() -> str:
    return subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()

def read_manifest():
    raw = MANIFEST.read_bytes()
    obj = json.loads(raw)
    if obj.get("schema") != 1 or set(obj["groups"]) != EXPECTED:
        raise ValueError("Unsupported acceptance manifest")
    cases = {}
    for group, specs in obj["groups"].items():
        if not specs:
            raise ValueError(f"Empty group: {group}")
        for spec in specs:
            case = spec["id"]
            if case in cases or not re.fullmatch(r"[a-z][a-z0-9_]*", case):
                raise ValueError(f"Invalid/duplicate case: {case}")
            cases[case] = group
            if spec["kind"] == "python":
                path = ROOT / spec["path"]
                if path.parent != ROOT / "tests" or not path.is_file() or path.suffix != ".py":
                    raise ValueError(f"Unknown test file: {path}")
            elif spec["kind"] == "cargo":
                if spec.get("args") != ["test", "--locked", "--all-targets"] or not spec.get("required_tests"):
                    raise ValueError(f"Invalid Cargo case: {case}")
            else:
                raise ValueError(f"Unknown case kind: {spec['kind']}")
    registered_paths = {spec["path"] for specs in obj["groups"].values()
                        for spec in specs if spec["kind"] == "python"}
    unregistered_smoke = {p.relative_to(ROOT).as_posix() for p in (ROOT / "tests").glob("*_smoke.py")} - registered_paths
    if unregistered_smoke:
        raise ValueError(f"Unregistered smoke suites: {sorted(unregistered_smoke)}")
    ids = set()
    for feature in obj["features"]:
        fid, state, evidence = feature["id"], feature["state"], feature["evidence"]
        if fid in ids or state not in STATES or len(evidence) != len(set(evidence)):
            raise ValueError(f"Invalid feature: {fid}")
        ids.add(fid)
        if any(e not in cases for e in evidence):
            raise ValueError(f"Unknown evidence in {fid}")
        if state == "covered" and not evidence:
            raise ValueError(f"Covered feature {fid} lacks evidence")
        if state != "covered" and not feature.get("remaining"):
            raise ValueError(f"Missing explanation for {fid}")
    # Windows Git can normalize LF to CRLF. Hash the validated semantic JSON
    # rather than checkout line endings, while still checking the exact commit.
    canonical=json.dumps(obj,sort_keys=True,separators=(",",":"),ensure_ascii=False).encode("utf-8")
    return obj, hashlib.sha256(canonical).hexdigest()

def classify(spec: dict, status: int, output: str) -> tuple[bool, str]:
    if status:
        return False, f"exit status {status}"
    if spec["kind"] == "python":
        if re.search(r"(?im)^\s*SKIP\b", output):
            return False, "required test skipped"
        passes = re.findall(r"(?m)^PASS: (.+)$", output)
        prefixes = spec.get("pass_prefixes")
        if prefixes:
            if len(passes)!=len(prefixes) or any(not text.startswith(prefix) for text,prefix in zip(passes,prefixes)):
                return False, "required PASS checkpoints missing or reordered"
            return True, "; ".join(passes)
        if len(passes) != 1:
            return False, "expected a concrete PASS result"
        return True, passes[0]
    # Cargo's default harness reports each successful case separately. Do not
    # count an empty filter or a result where a required named test never ran.
    if "test result: FAILED" in output or not re.search(r"test result: ok\. [1-9]\d* passed", output):
        return False, "no successful Cargo test suite"
    for name in spec["required_tests"]:
        if not re.search(r"(?m)^test [\w:]*" + re.escape(name) + r" \.\.\. ok\s*$", output):
            return False, f"required named test missing: {name}"
    return True, f"{len(spec['required_tests'])} named tests executed; all Cargo suites successful"

def execute(group: str, report_path: Path) -> int:
    obj, digest = read_manifest()
    commit = git_commit()
    sha = os.environ.get("GITHUB_SHA")
    if sha and sha != commit:
        raise RuntimeError("Checkout does not match GITHUB_SHA")
    env = os.environ.copy()
    if group == "linux":
        ffmpeg = shutil.which("ffmpeg")
        ffprobe = shutil.which("ffprobe")
        if not ffmpeg or not ffprobe:
            raise RuntimeError("Actual FFmpeg and FFprobe are required on Linux")
        subprocess.run([ffmpeg, "-version"], check=True, stdout=subprocess.DEVNULL)
        env["HAMBONE_TEST_FFMPEG"] = ffmpeg
    elif group == "windows":
        if platform.system() != "Windows":
            raise RuntimeError("Windows tests must run on Windows")
        # Actual encoder claims are independently gated on Linux. Windows cargo
        # tests validate non-encoder paths; the required GUI smoke is never optional.
        env.pop("HAMBONE_TEST_FFMPEG", None)
    elif group == "browser" and not shutil.which("ffmpeg"):
        raise RuntimeError("Browser fixtures require actual FFmpeg")
    results = {}
    for spec in obj["groups"][group]:
        print(f"\n=== {spec['id']} ===", flush=True)
        cmd = ["cargo", *spec["args"]] if spec["kind"] == "cargo" else [sys.executable, spec["path"]]
        start = time.monotonic()
        try:
            done = subprocess.run(cmd, cwd=ROOT, env=env, capture_output=True, text=True,
                                  errors="replace", timeout=TIMEOUT)
            output = done.stdout + "\n" + done.stderr
            print(output, flush=True)
            passed, detail = classify(spec, done.returncode, output)
        except (OSError, subprocess.TimeoutExpired) as e:
            passed, detail = False, type(e).__name__
        results[spec["id"]] = {"state":"pass" if passed else "fail", "detail":detail,
                              "duration_seconds":round(time.monotonic()-start, 3)}
        print(f"{'PASS' if passed else 'FAIL'} {spec['id']}: {detail}", flush=True)
    report_path.parent.mkdir(parents=True, exist_ok=True)
    report_path.write_text(json.dumps({"schema":1,"group":group,"commit":commit,
        "manifest_sha256":digest,"platform":platform.system(),
        "run_id":os.environ.get("GITHUB_RUN_ID"),"run_attempt":os.environ.get("GITHUB_RUN_ATTEMPT"),
        "results":results}, indent=2, sort_keys=True)+"\n", encoding="utf-8")
    return 0 if all(v["state"] == "pass" for v in results.values()) else 1

def evaluate(obj, digest, commit, reports, strict=False, run_id=None, run_attempt=None):
    errors = []
    seen = set()
    passed = set()
    for report in reports:
        group = report.get("group")
        if group not in EXPECTED or group in seen:
            errors.append(f"Unknown or duplicate report {group}")
            continue
        seen.add(group)
        if report.get("schema") != 1 or report.get("commit") != commit or report.get("manifest_sha256") != digest:
            errors.append(f"{group}: stale or mismatched evidence")
            continue
        if run_id and (report.get("run_id") != run_id or report.get("run_attempt") != run_attempt):
            errors.append(f"{group}: evidence from another CI attempt")
            continue
        expected = {s["id"] for s in obj["groups"][group]}
        actual = report.get("results", {})
        if set(actual) != expected:
            errors.append(f"{group}: missing or unexpected case(s): {sorted(expected ^ set(actual))}")
            continue
        if group == "windows" and report.get("platform") != "Windows":
            errors.append("Windows evidence not from Windows")
            continue
        if group != "windows" and report.get("platform") != "Linux":
            errors.append(f"{group}: evidence not from Linux")
            continue
        for test, result in actual.items():
            if result.get("state") != "pass" or not result.get("detail"):
                errors.append(f"{group}/{test}: required case did not pass")
            else:
                passed.add(test)
    if seen != EXPECTED:
        errors.append(f"Missing reports: {sorted(EXPECTED - seen)}")
    gaps = []
    conditional = []
    for feature in obj["features"]:
        state = feature["state"]
        if state == "covered" and not set(feature["evidence"]).issubset(passed):
            errors.append(f"Missing executed evidence: {feature['id']}")
        elif state == "gap":
            gaps.append(feature)
        elif state == "conditional":
            conditional.append(feature)
    if strict and gaps:
        errors.append(f"{len(gaps)} required feature gaps remain; flagship release blocked")
    return errors, gaps, conditional

def verify(report_directory: Path, strict: bool, output: Path) -> int:
    obj, digest = read_manifest()
    reports = [json.loads(p.read_text(encoding="utf-8")) for p in sorted(report_directory.rglob("report.json"))]
    commit = git_commit()
    errors, gaps, conditional = evaluate(obj, digest, commit, reports, strict,
        os.environ.get("GITHUB_RUN_ID"), os.environ.get("GITHUB_RUN_ATTEMPT"))
    coverage = {
      "commit":commit, "manifest_sha256":digest, "required_gate":strict,
      "status":"failed" if errors else "candidate_verified" if gaps else "release_ready",
      "errors":errors, "gaps":[{"id":f["id"],"remaining":f["remaining"]} for f in gaps],
      "conditional":[{"id":f["id"],"remaining":f["remaining"]} for f in conditional],
      "coverage":obj["features"],"reports":reports
    }
    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_text(json.dumps(coverage, indent=2, sort_keys=True)+"\n",encoding="utf-8")
    print(f"{coverage['status']}: {len(gaps)} required gaps, {len(conditional)} conditional checks")
    for err in errors: print("FAIL:", err)
    for gap in gaps: print("GAP:", gap["id"], gap["remaining"])
    for f in conditional: print("CONDITIONAL:", f["id"], f["remaining"])
    return int(bool(errors))

def main():
    p=argparse.ArgumentParser(description=__doc__)
    commands=p.add_subparsers(dest="mode", required=True)
    run=commands.add_parser("run");run.add_argument("group",choices=sorted(EXPECTED));run.add_argument("--report",type=Path,required=True)
    check=commands.add_parser("verify");check.add_argument("--reports",type=Path,required=True);check.add_argument("--output",type=Path,required=True);check.add_argument("--release",action="store_true")
    args=p.parse_args()
    return execute(args.group,args.report) if args.mode=="run" else verify(args.reports,args.release,args.output)

if __name__=="__main__":
    raise SystemExit(main())
