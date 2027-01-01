"""Real opt-in OBS 33.0.3 live D3D11 capture & H.264/AAC recording verifier for Producer Blood.

Runs `blood/producer-blood.exe --obs-live-smoke <temp>/live_smoke.mkv`:
- Skips honestly with exit 0 if `obs64.exe` is currently running (never interferes with open OBS desktop).
- Verifies live raw RGBA preview frames (>= 10 frames, non-black pixel count, measured FPS).
- Verifies real `ffmpeg_muxer` H.264 + AAC `.mkv` output using `ffprobe`.
- Verifies temporary `obs-ffmpeg-mux.exe` helper was cleaned up from `blood/`.
"""
from __future__ import annotations

import hashlib
import json
import os
import socket
import struct
import subprocess
import sys
import tempfile
import threading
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


def ffprobe_media(media_path: Path, min_duration_s: float = 0.5) -> dict:
    probe = subprocess.run(
        ["ffprobe", "-v", "error", "-print_format", "json", "-show_format", "-show_streams", str(media_path)],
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
    assert v_streams, f"No video stream in {media_path}: {meta}"
    assert a_streams, f"No audio stream in {media_path}: {meta}"
    v0 = v_streams[0]
    a0 = a_streams[0]
    duration_s = float(meta.get("format", {}).get("duration", 0.0))
    assert v0.get("codec_name") == "h264", v0
    assert int(v0.get("width", 0)) == 1280 and int(v0.get("height", 0)) == 720, v0
    assert a0.get("codec_name") == "aac", a0
    assert str(a0.get("sample_rate")) == "48000", a0
    assert duration_s >= min_duration_s, (media_path, duration_s, min_duration_s)
    return {
        "bytes": meta["format"].get("size"),
        "duration_s": round(duration_s, 3),
        "video_codec": v0.get("codec_name"),
        "resolution": f"{v0.get('width')}x{v0.get('height')}",
        "audio_codec": a0.get("codec_name"),
        "sample_rate": a0.get("sample_rate"),
    }


def free_loopback_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
        s.bind(("127.0.0.1", 0))
        return int(s.getsockname()[1])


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


def sha256_file(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def run_mcp_live_session(state_dir: Path, verify_manifest: bool = False) -> dict:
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
        instr = init["result"]["instructions"]
        assert "89 AI-first" in instr and "session_mode: live" in instr, instr

        if verify_manifest:
            listed = mcp_rpc(proc, 10, "tools/list", {})
            tools = listed["result"]["tools"]
            assert len(tools) == 89, len(tools)
            by_name = {t["name"]: t for t in tools}
            for nm in ("obs_list_scenes", "obs_create_scene", "obs_select_scene", "obs_get_status", "obs_start_recording", "obs_stop_recording"):
                t = by_name[nm]
                assert "mock" not in t["title"].lower() and "mock" not in t["description"].lower(), t
                assert "live" in t["description"].lower(), t
            assert "real media" in by_name["obs_start_recording"]["description"].lower(), by_name["obs_start_recording"]
            assert "deferred" not in by_name["obs_create_scene"]["description"].lower() or "obs_select_scene" in by_name["obs_create_scene"]["description"]
            search_res = mcp_rpc(proc, 11, "tools/call", {"name": "studio_search_tools", "arguments": {"domain": "obs"}})
            assert search_res["result"]["isError"] is False, search_res
            search_map = {it["name"]: it["summary"] for it in search_res["result"]["structuredContent"]["tools"]}
            for nm in ("obs_list_scenes", "obs_create_scene", "obs_select_scene", "obs_start_recording", "obs_stop_recording"):
                assert "live" in search_map[nm].lower() and "mock" not in search_map[nm].lower(), (nm, search_map[nm])

        status_res = mcp_rpc(proc, 2, "tools/call", {"name": "obs_get_status", "arguments": {}})
        assert status_res["result"]["isError"] is False, status_res
        status = status_res["result"]["structuredContent"]
        assert status["session_mode"] == "live", status
        assert isinstance(status["devices"]["encoders"], list) and len(status["devices"]["encoders"]) >= 1, status
        cfg_dir = status.get("obs_config_dir", "")
        assert cfg_dir and "producer-blood-obs-" in cfg_dir, status

        bad_sc = mcp_rpc(proc, 14, "tools/call", {"name": "obs_create_scene", "arguments": {"name": "x" * 128}})
        assert bad_sc["result"]["isError"] is True, bad_sc
        scenes_after = mcp_rpc(proc, 15, "tools/call", {"name": "obs_list_scenes", "arguments": {}})
        assert "x" * 128 not in scenes_after["result"]["structuredContent"]["scenes"], scenes_after

        sel_res = mcp_rpc(proc, 3, "tools/call", {"name": "obs_select_scene", "arguments": {"name": "Camera A"}})
        assert sel_res["result"]["isError"] is False, sel_res
        assert sel_res["result"]["structuredContent"]["session_mode"] == "live", sel_res

        start_res = mcp_rpc(proc, 4, "tools/call", {"name": "obs_start_recording", "arguments": {}})
        assert start_res["result"]["isError"] is False, start_res
        started = start_res["result"]["structuredContent"]
        assert started["session_mode"] == "live" and started["recording"] is True, started

        time.sleep(1.1)

        mid_stats = mcp_rpc(proc, 12, "tools/call", {"name": "obs_get_stats", "arguments": {}})
        assert mid_stats["result"]["isError"] is False, mid_stats
        mid_sc = mid_stats["result"]["structuredContent"]
        assert mid_sc["session_mode"] == "live" and mid_sc["recording"] is True, mid_sc

        stop_res = mcp_rpc(proc, 5, "tools/call", {"name": "obs_stop_recording", "arguments": {}})
        assert stop_res["result"]["isError"] is False, stop_res
        stopped = stop_res["result"]["structuredContent"]
        assert stopped["session_mode"] == "live" and stopped["recording"] is False, stopped

        end_stats = mcp_rpc(proc, 13, "tools/call", {"name": "obs_get_stats", "arguments": {}})
        assert end_stats["result"]["isError"] is False, end_stats
        end_sc = end_stats["result"]["structuredContent"]
        assert end_sc["session_mode"] == "live" and end_sc["recording"] is False, end_sc

        assert proc.stdin is not None
        proc.stdin.close()
        rc = proc.wait(timeout=10)
        assert rc == 0, f"producer-mcp-blood.exe --live-obs exited with {rc}"
        assert not Path(cfg_dir).exists(), f"Per-process OBS config dir leaked: {cfg_dir}"

        mkv_path = Path(started["output_path"])
        assert mkv_path.is_file() and mkv_path.stat().st_size > 4096, mkv_path
        return {
            "session_mode": "live",
            "encoder_used": started["encoder_used"],
            "devices": status["devices"],
            "output_path": str(mkv_path),
            "sha256": sha256_file(mkv_path),
            "size": mkv_path.stat().st_size,
            "obs_config_dir_cleaned": True,
            "ffprobe": ffprobe_media(mkv_path, 0.5),
        }
    finally:
        if proc.poll() is None:
            proc.terminate()
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait(timeout=5)


def run_mcp_live_test(state_dir: Path) -> dict:
    if not MCP_EXE.is_file():
        raise FileNotFoundError(f"Missing binary: {MCP_EXE}")
    s1 = run_mcp_live_session(state_dir, verify_manifest=True)
    take1 = Path(s1["output_path"])
    s2 = run_mcp_live_session(state_dir, verify_manifest=False)
    take2 = Path(s2["output_path"])
    assert take1 != take2, f"Second MCP session reused recording path: {take1}"
    assert sha256_file(take1) == s1["sha256"] and take1.stat().st_size == s1["size"], (
        "First MCP recording was modified after restart!"
    )
    return {
        "session_mode": "live",
        "encoder_used": s1["encoder_used"],
        "devices": s1["devices"],
        "ffprobe": s1["ffprobe"],
        "session2_ffprobe": s2["ffprobe"],
        "manifest_verified": True,
        "two_session_non_overwrite": True,
        "temp_obs_config_dirs_cleaned": s1["obs_config_dir_cleaned"] and s2["obs_config_dir_cleaned"],
    }


def main() -> int:
    if not APP_EXE.is_file():
        raise FileNotFoundError(f"Missing binary: {APP_EXE}")
    if obs64_running():
        print(json.dumps({"passed": True, "skipped": True, "reason": "obs64.exe is currently running"}))
        return 0

    with tempfile.TemporaryDirectory(prefix="producer-obs-live-") as raw_td:
        root = Path(raw_td)
        # C1: Verify existing media files are never overwritten by --obs-live-smoke
        sentinel_mkv = root / "existing_sentinel.mkv"
        sentinel_bytes = b"PRODUCER_SENTINEL_DO_NOT_OVERWRITE_998877"
        sentinel_mkv.write_bytes(sentinel_bytes)
        ow_proc = subprocess.run(
            [str(APP_EXE), "--obs-live-smoke", str(sentinel_mkv)],
            capture_output=True,
            text=True,
            timeout=30,
            creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
        )
        assert ow_proc.returncode != 0, f"Expected overwrite refusal, got rc=0: {ow_proc.stdout}"
        assert sentinel_mkv.read_bytes() == sentinel_bytes, "Existing sentinel recording was modified!"

        out_mkv = root / "live_smoke.mkv"
        out_flv_a = root / "stream_loopback_a.flv"
        out_flv_b = root / "stream_loopback_b.flv"
        port_a = free_loopback_port()
        port_b = free_loopback_port()
        while port_b == port_a:
            port_b = free_loopback_port()
        canary_a = "PRODUCER_SECRET_CANARY_KEY_A_987654"
        canary_b = "PRODUCER_SECRET_CANARY_KEY_B_123456"
        rtmp_url_a = f"rtmp://127.0.0.1:{port_a}/live"
        rtmp_url_b = f"rtmp://127.0.0.1:{port_b}/live"
        sink_a = subprocess.Popen(
            [
                "ffmpeg", "-y", "-v", "error",
                "-listen", "1", "-timeout", "20",
                "-f", "flv", "-i", f"{rtmp_url_a}/{canary_a}",
                "-c", "copy", str(out_flv_a),
            ],
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
        )
        sink_b = subprocess.Popen(
            [
                "ffmpeg", "-y", "-v", "error",
                "-listen", "1", "-timeout", "20",
                "-f", "flv", "-i", f"{rtmp_url_b}/{canary_b}",
                "-c", "copy", str(out_flv_b),
            ],
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
        )
        try:
            time.sleep(0.35)
            proc = subprocess.run(
                [
                    str(APP_EXE),
                    "--obs-live-smoke", str(out_mkv),
                    "--rtmp-url", rtmp_url_a,
                    "--rtmp-key", canary_a,
                    "--rtmp-url2", rtmp_url_b,
                    "--rtmp-key2", canary_b,
                ],
                capture_output=True,
                text=True,
                timeout=60,
                creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
            )
            assert canary_a not in proc.stdout and canary_a not in proc.stderr, "Canary key A leaked!"
            assert canary_b not in proc.stdout and canary_b not in proc.stderr, "Canary key B leaked!"
            stdout_lines = [ln.strip() for ln in proc.stdout.splitlines() if ln.strip().startswith("{")]
            if not stdout_lines:
                raise RuntimeError(
                    f"Expected JSON from --obs-live-smoke (rc={proc.returncode}): "
                    f"stdout={proc.stdout!r} stderr={proc.stderr!r}"
                )
            report = json.loads(stdout_lines[-1])
            if proc.returncode != 0 or not report.get("passed"):
                raise RuntimeError(f"OBS live smoke failed (rc={proc.returncode}): {report}")

            sa_out, sa_err = sink_a.communicate(timeout=15)
            sb_out, sb_err = sink_b.communicate(timeout=15)
            if sink_a.returncode != 0:
                raise RuntimeError(f"FFmpeg RTMP sink A failed (rc={sink_a.returncode}): {sa_out!r} {sa_err!r}")
            if sink_b.returncode != 0:
                raise RuntimeError(f"FFmpeg RTMP sink B failed (rc={sink_b.returncode}): {sb_out!r} {sb_err!r}")
        finally:
            for sink in (sink_a, sink_b):
                if sink.poll() is None:
                    sink.kill()
                    sink.wait(timeout=5)

        assert report["frames_received"] >= 10, report
        app_cfg_dir = report.get("obs_config_dir", "")
        assert app_cfg_dir and "producer-blood-obs-" in app_cfg_dir, report
        assert not Path(app_cfg_dir).exists(), f"Per-process OBS config dir leaked after app exit: {app_cfg_dir}"
        assert report["non_black_pixels"] > 10000, report
        assert report["measured_fps"] > 10.0, report
        assert isinstance(report.get("encoders"), list) and len(report["encoders"]) >= 1, report
        assert report.get("mic_count", -1) >= 0 and report.get("camera_count", -1) >= 0 and report.get("output_count", -1) >= 0, report
        assert report.get("display_count", -1) >= 1, report
        assert report.get("window_count", -1) >= 1, report
        assert report.get("desktop_audio_attached") is True, report
        assert report.get("transition_passed") is True, report
        assert report.get("audio_filters_passed") is True, report
        assert report.get("video_filters_passed") is True, report
        assert report.get("text_source_passed") is True, report
        assert report.get("video_reconfig_passed") is True, report
        assert report.get("whip_registered") is True, report
        assert int(report.get("registered_transitions", 0)) >= 5, report
        assert int(report.get("registered_filters", 0)) >= 10, report
        assert int(report.get("registered_outputs", 0)) >= 5, report
        assert float(report.get("active_fps", 0.0)) > 0.0, report
        assert out_mkv.is_file() and out_mkv.stat().st_size > 4096, (out_mkv, out_mkv.exists())
        app_ffprobe = ffprobe_media(out_mkv, 0.5)

        assert report.get("stream_passed") is True, report
        assert int(report.get("stream_bytes", 0)) > 10000, report
        assert out_flv_a.is_file() and out_flv_a.stat().st_size > 4096, out_flv_a
        stream_ffprobe_a = ffprobe_media(out_flv_a, 0.5)

        assert report.get("stream2_passed") is True, report
        assert int(report.get("stream2_bytes", 0)) > 10000, report
        assert out_flv_b.is_file() and out_flv_b.stat().st_size > 4096, out_flv_b
        stream_ffprobe_b = ffprobe_media(out_flv_b, 0.5)

        assert report.get("replay_passed") is True, report
        replay_dir = Path(report["replay_dir"])
        replay_files = sorted(replay_dir.glob("Replay *.mkv"))
        assert replay_files, f"No saved replay MKV in {replay_dir}"
        replay_ffprobe = ffprobe_media(replay_files[-1], 0.4)

        # H1: Real mid-stream RTMP disconnect (TCP RST via loopback proxy) must fail smoke and clean up temp config dir.
        drop_mkv = root / "drop_smoke.mkv"
        drop_flv = root / "drop_loopback.flv"
        drop_ff_port = free_loopback_port()
        drop_proxy_port = free_loopback_port()
        while drop_proxy_port == drop_ff_port:
            drop_proxy_port = free_loopback_port()
        drop_canary = "PRODUCER_SECRET_CANARY_DROP_554433"
        drop_ff_url = f"rtmp://127.0.0.1:{drop_ff_port}/live"
        drop_proxy_url = f"rtmp://127.0.0.1:{drop_proxy_port}/live"
        drop_sink = subprocess.Popen(
            [
                "ffmpeg", "-y", "-v", "error",
                "-listen", "1", "-timeout", "20",
                "-f", "flv", "-i", f"{drop_ff_url}/{drop_canary}",
                "-c", "copy", str(drop_flv),
            ],
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
        )
        proxy_stats = {"bytes": 0, "rst_sent": False}

        def rst_proxy() -> None:
            srv = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
            cli: socket.socket | None = None
            up: socket.socket | None = None
            try:
                srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
                srv.bind(("127.0.0.1", drop_proxy_port))
                srv.listen(1)
                srv.settimeout(25)
                cli, _ = srv.accept()
                up = socket.create_connection(("127.0.0.1", drop_ff_port), timeout=5)

                def upstream_to_client() -> None:
                    assert cli is not None and up is not None
                    try:
                        while True:
                            data = up.recv(4096)
                            if not data:
                                break
                            cli.sendall(data)
                    except OSError:
                        pass

                relay_t = threading.Thread(target=upstream_to_client, daemon=True)
                relay_t.start()
                while True:
                    data = cli.recv(4096)
                    if not data:
                        break
                    up.sendall(data)
                    proxy_stats["bytes"] += len(data)
                    if proxy_stats["bytes"] >= 131072:
                        cli.setsockopt(socket.SOL_SOCKET, socket.SO_LINGER, struct.pack("HH", 1, 0))
                        proxy_stats["rst_sent"] = True
                        break
            except OSError:
                pass
            finally:
                if cli is not None:
                    try:
                        cli.close()
                    except OSError:
                        pass
                if up is not None:
                    try:
                        up.close()
                    except OSError:
                        pass
                srv.close()

        proxy_thread = threading.Thread(target=rst_proxy, daemon=True)
        proxy_thread.start()
        try:
            time.sleep(0.35)
            drop_proc = subprocess.run(
                [
                    str(APP_EXE),
                    "--obs-live-smoke", str(drop_mkv),
                    "--rtmp-url", drop_proxy_url,
                    "--rtmp-key", drop_canary,
                ],
                capture_output=True,
                text=True,
                timeout=60,
                creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
            )
            proxy_thread.join(timeout=5)
            assert proxy_stats["rst_sent"] is True, f"TCP RST proxy did not trigger: {proxy_stats}"
            assert drop_canary not in drop_proc.stdout and drop_canary not in drop_proc.stderr, (
                "Canary drop key leaked!"
            )
            drop_lines = [ln.strip() for ln in drop_proc.stdout.splitlines() if ln.strip().startswith("{")]
            assert drop_lines, (
                f"Expected JSON from disconnect smoke (rc={drop_proc.returncode}): "
                f"stdout={drop_proc.stdout!r} stderr={drop_proc.stderr!r}"
            )
            drop_report = json.loads(drop_lines[-1])
            assert drop_proc.returncode != 0, f"Disconnect smoke unexpectedly exited 0: {drop_report}"
            assert drop_report.get("passed") is False, drop_report
            assert drop_report.get("stream_passed") is False, drop_report
            assert int(drop_report.get("stream_bytes", 0)) > 10000, drop_report
            drop_cfg_dir = drop_report.get("obs_config_dir", "")
            assert drop_cfg_dir and "producer-blood-obs-" in drop_cfg_dir, drop_report
            assert not Path(drop_cfg_dir).exists(), (
                f"Per-process OBS config dir leaked after disconnect smoke: {drop_cfg_dir}"
            )
            drop_err = drop_report.get("stream_error", "")
        finally:
            if drop_sink.poll() is None:
                drop_sink.kill()
                drop_sink.wait(timeout=5)

        mcp_result = run_mcp_live_test(root / "mcp_state")

    assert not (HERE.parent / "rtmp-services").exists(), "Unexpected rtmp-services dir created in repo root!"
    assert not (HERE / "rtmp-services").exists(), "Unexpected rtmp-services dir created in blood/!"
    assert not (HERE.parent / "win-capture").exists(), "Unexpected win-capture dir created in repo root!"
    assert not (HERE / "win-capture").exists(), "Unexpected win-capture dir created in blood/!"
    exes = sorted(p.name for p in HERE.glob("*.exe"))
    assert exes == ["producer-blood.exe", "producer-mcp-blood.exe"], f"Unexpected exe files in blood/: {exes}"

    print(json.dumps({
        "passed": True,
        "skipped": False,
        "smoke": report,
        "ffprobe": app_ffprobe,
        "stream_loopback_a_ffprobe": stream_ffprobe_a,
        "stream_loopback_b_ffprobe": stream_ffprobe_b,
        "replay_ffprobe": replay_ffprobe,
        "canary_keys_leaked": False,
        "overwrite_refused": True,
        "disconnect_failure_detected": True,
        "disconnect_stream_error": drop_err,
        "temp_obs_config_dirs_cleaned": True,
        "rtmp_services_dir_absent": True,
        "win_capture_dir_absent": True,
        "mcp_live": mcp_result,
        "blood_exes": exes,
    }, indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main())
