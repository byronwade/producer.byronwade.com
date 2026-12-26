#!/usr/bin/env python3
"""Validate and package Producer Studio's Windows ChatGPT plugin."""
from __future__ import annotations

import argparse
import shutil
import subprocess
import sys
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
PLUGIN = ROOT / "chatgpt-plugin"

def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binaries", type=Path, required=True,
                        help="Directory containing producer.exe and producer-mcp.exe built from the same checkout.")
    parser.add_argument("--output", type=Path, default=ROOT / "dist" / "producer-studio-chatgpt-plugin.zip")
    args = parser.parse_args()

    result = subprocess.run([sys.executable, str(ROOT / "scripts" / "validate_chatgpt_plugin.py")], cwd=ROOT)
    if result.returncode:
        raise SystemExit(result.returncode)

    binaries = args.binaries.resolve()
    required = [binaries / "producer.exe", binaries / "producer-mcp.exe"]
    missing = [str(p) for p in required if not p.is_file()]
    if missing:
        raise SystemExit("Missing matching Windows release executables: " + ", ".join(missing))

    output = args.output.resolve()
    output.parent.mkdir(parents=True, exist_ok=True)
    staging = ROOT / "dist" / "producer-studio-plugin-staging"
    if staging.exists():
        shutil.rmtree(staging)
    shutil.copytree(PLUGIN, staging)
    bin_dir = staging / "bin"
    bin_dir.mkdir()
    for binary in required:
        shutil.copy2(binary, bin_dir / binary.name)

    output.parent.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(output, "w", zipfile.ZIP_DEFLATED, compresslevel=6, allowZip64=True) as zf:
        for file in sorted(staging.rglob("*")):
            if file.is_file():
                zf.write(file, file.relative_to(staging).as_posix())

    with zipfile.ZipFile(output) as zf:
        names = set(zf.namelist())
        expected = {
            "plugin.json", "mcp.json", "skills/producer-studio/SKILL.md",
            "bin/producer.exe", "bin/producer-mcp.exe"
        }
        if not expected.issubset(names):
            raise SystemExit("ZIP verification failed; missing: " + ", ".join(sorted(expected - names)))
        if any(name.startswith("chatgpt-plugin/") for name in names):
            raise SystemExit("ZIP has an invalid nested plugin root")
        for name in expected:
            if name.startswith("bin/"):
                if zf.getinfo(name).file_size < 100_000:
                    raise SystemExit(f"Unexpectedly small executable in archive: {name}")
    print(f"PASS: created {output}")
    print(f"Verified {len(names)} package files, including both Windows executables.")
    print("Run a clean Windows desktop pairing test before upload.")

if __name__ == "__main__":
    main()
