"""Real opt-in OBS 33.0.3 live D3D11 capture & H.264/AAC recording verifier for Producer Blood.

Runs `blood/producer-blood.exe --obs-live-smoke <temp>/live_smoke.mkv`:
- Skips honestly with exit 0 if `obs64.exe` is currently running (never interferes with open OBS desktop).
- Verifies live raw RGBA preview frames (>= 10 frames, non-black pixel count, measured FPS).
- Verifies real `ffmpeg_muxer` H.264 + AAC `.mkv` output using `ffprobe`.
- Verifies temporary `obs-ffmpeg-mux.exe` helper was cleaned up from `blood/`.
"""
from __future__ import annotations

import json
import os
import subprocess
import sys
import tempfile
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
APP_EXE = HERE / "producer-blood.exe"
MCP_EXE = HERE / "producer-mcp-blood.exe"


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


def ffprobe_mkv(mkv_path: Path) -> dict:
    probe = subprocess.run(
        ["ffprobe", "-v", "error", "-print_format", "json", "-show_format", "-show_streams", str(mkv_path)],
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
    assert v_streams, f"No video stream in {mkv_path}: {meta}"
    assert a_streams, f"No audio stream in {mkv_path}: {meta}"
    v0 = v_streams[0]
    a0 = a_streams[0]
    duration_s = float(meta.get("format", {}).get("duration", 0.0))
    assert v0.get("codec_name") == "h264", v0
    assert int(v0.get("width", 0)) == 1280 and int(v0.get("height", 0)) == 720, v0
    assert a0.get("codec_name") == "aac", a0
    assert str(a0.get("sample_rate")) == "48000", a0
    assert duration_s >= 0.5, duration_s
    return {
        "mkv_bytes": meta["format"].get("size"),
        "duration_s": round(duration_s, 3),
        "video_codec": v0.get("codec_name"),
        "resolution": f"{v0.get('width')}x{v0.get('height')}",
        "audio_codec": a0.get("codec_name"),
        "sample_rate": a0.get("sample_rate"),
    }


def mcp_rpc(proc: subprocess.Popen, seq: int, method: str, params: dict | None = None) -> dict:
    req: dict = {"jsonrpc": "2.0", "id": seq, "method": method}
    if params is not None:
        req["params"] = params
    assert proc.stdin is not None and proc.stdout is not None
    proc.stdin.write((json.dumps(req) + "\n").encode("utf-8"))
    proc.stdin.flush()
    line = proc.stdout.readline()
    assert line, f"EOF waiting for MCP response to {method}"
    return json.loads(line.decode("utf-8"))


def run_mcp_live_test(state_dir: Path) -> dict:
    if not MCP_EXE.is_file():
        raise FileNotFoundError(f"Missing binary: {MCP_EXE}")
    env = os.environ.copy()
    env["PRODUCER_BLOOD_STATE_DIR"] = str(state_dir)
    proc = subprocess.Popen(
        [str(MCP_EXE), "--live-obs"],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        env=env,
        creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
    )
    try:
        init = mcp_rpc(proc, 1, "initialize", {"protocolVersion": "2026-07-28"})
        assert init["result"]["serverInfo"]["name"] == "producer-mcp-blood", init

        status_res = mcp_rpc(proc, 2, "tools/call", {"name": "obs_get_status", "arguments": {}})
        assert status_res["result"]["isError"] is False, status_res
        status = status_res["result"]["structuredContent"]
        assert status["session_mode"] == "live", status
        assert isinstance(status["devices"]["encoders"], list) and len(status["devices"]["encoders"]) >= 1, status

        sel_res = mcp_rpc(proc, 3, "tools/call", {"name": "obs_select_scene", "arguments": {"name": "Camera A"}})
        assert sel_res["result"]["isError"] is False, sel_res
        assert sel_res["result"]["structuredContent"]["session_mode"] == "live", sel_res

        start_res = mcp_rpc(proc, 4, "tools/call", {"name": "obs_start_recording", "arguments": {}})
        assert start_res["result"]["isError"] is False, start_res
        started = start_res["result"]["structuredContent"]
        assert started["session_mode"] == "live" and started["recording"] is True, started

        time.sleep(1.1)

        stop_res = mcp_rpc(proc, 5, "tools/call", {"name": "obs_stop_recording", "arguments": {}})
        assert stop_res["result"]["isError"] is False, stop_res
        stopped = stop_res["result"]["structuredContent"]
        assert stopped["session_mode"] == "live" and stopped["recording"] is False, stopped

        assert proc.stdin is not None
        proc.stdin.close()
        rc = proc.wait(timeout=10)
        assert rc == 0, f"producer-mcp-blood.exe --live-obs exited with {rc}"

        mkv_path = Path(started["output_path"])
        assert mkv_path.is_file() and mkv_path.stat().st_size > 4096, mkv_path
        return {
            "session_mode": "live",
            "encoder_used": started["encoder_used"],
            "devices": status["devices"],
            "ffprobe": ffprobe_mkv(mkv_path),
        }
    finally:
        if proc.poll() is None:
            proc.terminate()
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait(timeout=5)


def main() -> int:
    if not APP_EXE.is_file():
        raise FileNotFoundError(f"Missing binary: {APP_EXE}")
    if obs64_running():
        print(json.dumps({"passed": True, "skipped": True, "reason": "obs64.exe is currently running"}))
        return 0

    with tempfile.TemporaryDirectory(prefix="producer-obs-live-") as raw_td:
        root = Path(raw_td)
        out_mkv = root / "live_smoke.mkv"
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
        assert isinstance(report.get("encoders"), list) and len(report["encoders"]) >= 1, report
        assert report.get("mic_count", -1) >= 0 and report.get("camera_count", -1) >= 0 and report.get("output_count", -1) >= 0, report
        assert out_mkv.is_file() and out_mkv.stat().st_size > 4096, (out_mkv, out_mkv.exists())
        app_ffprobe = ffprobe_mkv(out_mkv)

        mcp_result = run_mcp_live_test(root / "mcp_state")

    exes = sorted(p.name for p in HERE.glob("*.exe"))
    assert exes == ["producer-blood.exe", "producer-mcp-blood.exe"], f"Unexpected exe files in blood/: {exes}"

    print(json.dumps({
        "passed": True,
        "skipped": False,
        "smoke": report,
        "ffprobe": app_ffprobe,
        "mcp_live": mcp_result,
        "blood_exes": exes,
    }, indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main())
