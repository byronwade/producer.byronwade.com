"""Fetch on demand and optionally build the external Bloodshot CLI on Windows.

Clones anomalyco/bloodshot at pinned commit e914365c7c15bedd3f9b03055cba5e965ccdf1c1
into gitignored .cache/bloodshot/, runs windows-setup.ps1, and builds
.cache/bloodshot/target/bloodshot.exe via Git Bash + package-cli.sh.
Never modifies global PATH, registry, or tracked repo files.

Usage:
    python scripts/setup_bloodshot.py [--lgpl] [--force] [--skip-verify] [--stage-only]
"""

from __future__ import annotations

import argparse
from pathlib import Path
import shutil
import subprocess
import sys
import zipfile

ROOT = Path(__file__).resolve().parents[1]
UPSTREAM_URL = "https://github.com/anomalyco/bloodshot.git"
UPSTREAM_SHA = "e914365c7c15bedd3f9b03055cba5e965ccdf1c1"
CACHE = ROOT / ".cache" / "bloodshot"
WIN_SETUP = CACHE / "scripts" / "windows-setup.ps1"
PACKAGE_SH = CACHE / "scripts" / "package-cli.sh"


def find_pwsh() -> str | None:
    return shutil.which("pwsh") or shutil.which("powershell")


def find_bash() -> str | None:
    for cand in [
        r"C:\Program Files\Git\bin\bash.exe",
        shutil.which("bash"),
    ]:
        if cand and Path(cand).is_file():
            return cand
    return None


def ensure_checkout() -> int:
    if WIN_SETUP.is_file():
        return 0
    git = shutil.which("git")
    if not git:
        print("Git is required to fetch anomalyco/bloodshot into .cache/bloodshot/.", file=sys.stderr)
        return 1
    CACHE.parent.mkdir(parents=True, exist_ok=True)
    print(f"==> Fetching {UPSTREAM_URL} into {CACHE} ...", flush=True)
    if not (CACHE / ".git").is_dir():
        res = subprocess.run([git, "clone", "--no-checkout", UPSTREAM_URL, str(CACHE)])
        if res.returncode != 0:
            return res.returncode
    res = subprocess.run([git, "-C", str(CACHE), "fetch", "--depth", "1", "origin", UPSTREAM_SHA])
    if res.returncode != 0:
        res = subprocess.run([git, "-C", str(CACHE), "checkout", "--detach", UPSTREAM_SHA])
        if res.returncode != 0:
            return res.returncode
        return 0
    res = subprocess.run([git, "-C", str(CACHE), "checkout", "--detach", UPSTREAM_SHA])
    return res.returncode


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--lgpl", action="store_true", help="Stage LGPL FFmpeg build")
    parser.add_argument("--force", action="store_true", help="Re-extract staged toolchain archives")
    parser.add_argument("--skip-verify", action="store_true", help="Skip deps_check verification")
    parser.add_argument("--stage-only", action="store_true", help="Only run windows-setup.ps1")
    args = parser.parse_args()

    rc = ensure_checkout()
    if rc != 0:
        return rc

    if not WIN_SETUP.is_file():
        print(f"Missing Bloodshot setup script: {WIN_SETUP}", file=sys.stderr)
        return 1

    pwsh = find_pwsh()
    if not pwsh:
        print("PowerShell (pwsh or powershell) is required.", file=sys.stderr)
        return 1

    setup_cmd = [
        pwsh,
        "-NoProfile",
        "-ExecutionPolicy",
        "Bypass",
        "-File",
        str(WIN_SETUP),
        "-FfmpegLicense",
        "lgpl" if args.lgpl else "gpl",
    ]
    if args.force:
        setup_cmd.append("-Force")
    if args.skip_verify:
        setup_cmd.append("-SkipVerify")

    print("==> Running Bloodshot windows-setup.ps1 ...", flush=True)
    res = subprocess.run(setup_cmd, cwd=CACHE)
    if res.returncode != 0:
        if not (CACHE / "target" / "win" / "env.sh").is_file():
            print(f"windows-setup.ps1 failed with exit code {res.returncode}", file=sys.stderr)
            return res.returncode
        print("windows-setup.ps1 exited non-zero after staging env.sh; continuing (pass --skip-verify to skip deps_check.exe).", file=sys.stderr)

    if args.stage_only:
        return 0

    bash = find_bash()
    if not bash:
        print("Git Bash not found; staging succeeded but native CLI build was skipped.", file=sys.stderr)
        return 2

    target_dir = CACHE / "target"
    target_dir.mkdir(parents=True, exist_ok=True)
    out_zip = target_dir / "bloodshot-0.0.0-local-windows-x64.zip"
    if PACKAGE_SH.is_file():
        print("==> Building native bloodshot.exe via package-cli.sh ...", flush=True)
        cmd = [
            bash,
            str(PACKAGE_SH),
            "--target",
            "windows-x64",
            "--version",
            "0.0.0-local",
            "--channel",
            "dev",
            "--out",
            str(out_zip),
        ]
        res = subprocess.run(cmd, cwd=CACHE)
        if res.returncode != 0:
            print(f"package-cli.sh failed with exit code {res.returncode}", file=sys.stderr)
            return res.returncode
        with zipfile.ZipFile(out_zip) as zf:
            zf.extractall(target_dir)
        print(f"==> Extracted external Bloodshot CLI into {target_dir}", flush=True)
        return 0

    print(f"package-cli.sh not found at {PACKAGE_SH}", file=sys.stderr)
    return 1


if __name__ == "__main__":
    raise SystemExit(main())
