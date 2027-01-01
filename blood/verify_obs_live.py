"""Real opt-in OBS 33.0.3 live D3D11 capture & H.264/AAC recording verifier for Producer Blood.

Runs `blood/producer-blood.exe --obs-live-smoke <temp>/live_smoke.mkv`:
- Skips honestly with exit 0 if `obs64.exe` is currently running (never interferes with open OBS desktop).
- Verifies live raw RGBA preview frames (>= 10 frames, non-black pixel count, measured FPS).
- Verifies real `ffmpeg_muxer` H.264 + AAC `.mkv` output using `ffprobe`.
- Verifies temporary `obs-ffmpeg-mux.exe` helper was cleaned up from `blood/`.
"""
from __future__ import annotations

import json
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
APP_EXE = HERE / "producer-blood.exe"


def obs64_running() -> bool:
    try:
        proc = subprocess.run(
            ["tasklist", "/FI", "IMAGENAME eq obs64.exe", "/NH"],
            capture_output=True,
            text=True,
            timeout=10,
            creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
        )
        return "obs64.exe" in proc.stdout.lower()
    except OSError:
        return False


def main() -> int:
    if not APP_EXE.is_file():
        raise FileNotFoundError(f"Missing binary: {APP_EXE}")
    if obs64_running():
        print(json.dumps({"passed": True, "skipped": True, "reason": "obs64.exe is currently running"}))
        return 0

    with tempfile.TemporaryDirectory(prefix="producer-obs-live-") as raw_td:
        out_mkv = Path(raw_td) / "live_smoke.mkv"
        proc = subprocess.run(
            [str(APP_EXE), "--obs-live-smoke", str(out_mkv)],
            capture_output=True,
            text=True,
            timeout=45,
            creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
        )
        stdout_lines = [ln.strip() for ln in proc.stdout.splitlines() if ln.strip().startswith("{")]
        if not stdout_lines:
            raise RuntimeError(
                f"Expected JSON from --obs-live-smoke (rc={proc.returncode}): "
                f"stdout={proc.stdout!r} stderr={proc.stderr!r}"
            )
        report = json.loads(stdout_lines[-1])
        if proc.returncode != 0 or not report.get("passed"):
            raise RuntimeError(f"OBS live smoke failed (rc={proc.returncode}): {report}")

        assert report["frames_received"] >= 10, report
        assert report["non_black_pixels"] > 10000, report
        assert report["measured_fps"] > 10.0, report
        assert out_mkv.is_file() and out_mkv.stat().st_size > 4096, (out_mkv, out_mkv.exists())

        probe = subprocess.run(
            ["ffprobe", "-v", "error", "-print_format", "json", "-show_format", "-show_streams", str(out_mkv)],
            capture_output=True,
            text=True,
            timeout=20,
            check=True,
            creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
        )
        meta = json.loads(probe.stdout)
        streams = meta.get("streams", [])
        v_streams = [s for s in streams if s.get("codec_type") == "video"]
        a_streams = [s for s in streams if s.get("codec_type") == "audio"]
        assert v_streams, f"No video stream in {out_mkv}: {meta}"
        assert a_streams, f"No audio stream in {out_mkv}: {meta}"

        v0 = v_streams[0]
        a0 = a_streams[0]
        duration_s = float(meta.get("format", {}).get("duration", 0.0))
        assert v0.get("codec_name") == "h264", v0
        assert int(v0.get("width", 0)) == 1280 and int(v0.get("height", 0)) == 720, v0
        assert a0.get("codec_name") == "aac", a0
        assert str(a0.get("sample_rate")) == "48000", a0
        assert duration_s >= 0.5, duration_s

    exes = sorted(p.name for p in HERE.glob("*.exe"))
    assert exes == ["producer-blood.exe", "producer-mcp-blood.exe"], f"Unexpected exe files in blood/: {exes}"

    print(json.dumps({
        "passed": True,
        "skipped": False,
        "smoke": report,
        "ffprobe": {
            "mkv_bytes": meta["format"].get("size"),
            "duration_s": round(duration_s, 3),
            "video_codec": v0.get("codec_name"),
            "resolution": f"{v0.get('width')}x{v0.get('height')}",
            "audio_codec": a0.get("codec_name"),
            "sample_rate": a0.get("sample_rate"),
        },
        "blood_exes": exes,
    }, indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main())
