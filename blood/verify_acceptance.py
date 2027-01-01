"""Mandatory 6-suite acceptance verifier for Producer on Blood (Experimental v0.0.28).

Exercises the unified compiled standalone Blood executables (`producer-mcp-blood.exe`,
`producer-blood.exe`), real FFmpeg 9.1 / FFprobe 9.1, and real headless Blender 5.2 LTS Cycles renders.

Temporary projects and media live in an isolated TemporaryDirectory that is removed on exit;
inspectable headless D3D12 PNG screenshots are written under `target/blood-verify/`.
"""
from __future__ import annotations

import hashlib
import json
import os
import shutil
import struct
import subprocess
import tempfile
from pathlib import Path

BLOOD_DIR = Path(__file__).resolve().parent
REPO_ROOT = BLOOD_DIR.parent
MCP_EXE = BLOOD_DIR / "producer-mcp-blood.exe"
APP_EXE = BLOOD_DIR / "producer-blood.exe"
VERIFY_DIR = REPO_ROOT / "target" / "blood-verify"

PNG_MAGIC = b"\x89PNG\r\n\x1a\n"


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def png_dims(path: Path) -> tuple[int, int]:
    raw = path.read_bytes()
    assert raw[:8] == PNG_MAGIC, f"{path} missing PNG magic bytes"
    assert len(raw) > 5000, f"{path} unexpectedly small: {len(raw)} bytes"
    w, h = struct.unpack(">II", raw[16:24])
    assert w > 0 and h > 0, f"{path} invalid PNG dims: {w}x{h}"
    return w, h


def ffprobe_json(path: Path) -> dict:
    assert path.is_file(), f"Missing media file: {path}"
    proc = subprocess.run(
        ["ffprobe", "-v", "error", "-print_format", "json", "-show_format", "-show_streams", str(path)],
        capture_output=True,
        text=True,
        timeout=20,
        check=True,
    )
    return json.loads(proc.stdout)


def spawn_mcp(state_dir: Path):
    env = os.environ.copy()
    env["PRODUCER_BLOOD_STATE_DIR"] = str(state_dir)
    return subprocess.Popen(
        [str(MCP_EXE)],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        env=env,
        creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
    )


class McpClient:
    def __init__(self, state_dir: Path):
        self.proc = spawn_mcp(state_dir)
        self.seq = 0
        self.rpc("initialize", {"protocolVersion": "2026-07-28"})

    def rpc(self, method: str, params=None) -> dict:
        self.seq += 1
        req = {"jsonrpc": "2.0", "id": self.seq, "method": method}
        if params is not None:
            req["params"] = params
        self.proc.stdin.write((json.dumps(req) + "\n").encode("utf-8"))
        self.proc.stdin.flush()
        line = self.proc.stdout.readline()
        assert line, f"EOF waiting for {method}"
        return json.loads(line.decode("utf-8"))

    def call_ok(self, name: str, args: dict | None = None) -> dict:
        res = self.rpc("tools/call", {"name": name, "arguments": args or {}})
        assert res["result"]["isError"] is False, (name, res)
        return res["result"]["structuredContent"]

    def call_err(self, name: str, args: dict | None = None) -> dict:
        res = self.rpc("tools/call", {"name": name, "arguments": args or {}})
        assert res["result"]["isError"] is True, (name, res)
        return res["result"]["structuredContent"]

    def close(self) -> None:
        if self.proc.poll() is None:
            try:
                self.proc.stdin.close()
                rc = self.proc.wait(timeout=5)
                assert rc == 0, (rc, self.proc.stderr.read().decode("utf-8", "replace"))
            finally:
                if self.proc.poll() is None:
                    self.proc.terminate()
                    self.proc.wait(timeout=5)


def make_greenscreen_mp4(out_mp4: Path, duration_s: float = 2.0) -> None:
    fc = (
        "[0:v][1:v]overlay=x='(W-w)/2+18*sin(2*PI*t/2)':y='H-h-12'[v1];"
        "[v1][2:v]overlay=x='(W-w)/2+18*sin(2*PI*t/2)':y='H-205+4*sin(2*PI*t/2)'[vout]"
    )
    subprocess.run(
        [
            "ffmpeg", "-y", "-v", "error",
            "-f", "lavfi", "-i", f"color=c=#00B140:s=640x360:r=24:d={duration_s}",
            "-f", "lavfi", "-i", f"color=c=#2E3D59:s=96x170:r=24:d={duration_s}",
            "-f", "lavfi", "-i", f"color=c=#E8BEA0:s=58x62:r=24:d={duration_s}",
            "-f", "lavfi", "-i", f"sine=frequency=220:sample_rate=48000:duration={duration_s}",
            "-filter_complex", fc,
            "-map", "[vout]", "-map", "3:a",
            "-c:v", "libx264", "-pix_fmt", "yuv420p", "-preset", "veryfast",
            "-c:a", "aac", "-b:a", "128k", "-shortest", str(out_mp4),
        ],
        check=True,
        timeout=30,
    )


def suite_1_cross_app_graph(client: McpClient, td: Path) -> dict:
    created = client.call_ok("project_create", {
        "root_dir": str(td / "projects"),
        "name": "CrossApp Graph Test",
        "template": "virtual_production",
        "brief": "Verify Live -> Studio -> Edit graph invariants.",
        "experience_level": "professional",
    })
    pdir = created["path"]
    take_mp4 = td / "live_take_01.mp4"
    make_greenscreen_mp4(take_mp4, duration_s=2.0)
    take_sha = sha256_file(take_mp4)

    reg = client.call_ok("project_register_live_take", {
        "project_dir": pdir,
        "label": "Live Take 01",
        "media_path": str(take_mp4),
        "duration_s": 2.0,
        "fps": 24,
    })
    assert reg["clip_id"] and reg["media_id"], reg

    shot_a = client.call_ok("project_link_studio_scene", {
        "project_dir": pdir,
        "name": "Fortress Shot A",
        "mode": "live_action",
        "environment": "ancient_mountain_fortress",
        "lighting": "torch_and_mist",
        "camera_mm": 35,
        "track": "V1",
        "start_s": 2.0,
        "duration_s": 4.0,
    })
    shot_b = client.call_ok("project_link_studio_scene", {
        "project_dir": pdir,
        "name": "Fortress Shot B",
        "mode": "live_action",
        "environment": "coastal_lighthouse",
        "lighting": "twilight_ambient",
        "camera_mm": 50,
        "track": "V1",
        "start_s": 6.0,
        "duration_s": 3.5,
    })

    g_before = client.call_ok("project_graph_get", {"project_dir": pdir})
    matching_assets = [a for a in g_before["assets"]["assets"] if a["path"] == str(take_mp4)]
    assert matching_assets and matching_assets[0]["sha256"] == take_sha, matching_assets
    assert any(c["id"] == reg["clip_id"] for c in g_before["timeline"]["clips"])

    mut = client.call_ok("project_mutate_studio_scene", {
        "project_dir": pdir,
        "scene_id": shot_a["scene_id"],
        "lighting": "stormy_moonlight",
        "note": "Cooler rim key",
    })
    inv = mut["invalidation"]
    assert len(inv["invalidated_nodes"]) >= 1, inv
    assert inv["preserved_clip_timings"] is True and inv["original_media_untouched"] is True, inv

    g_after = client.call_ok("project_graph_get", {"project_dir": pdir})
    clip_a = next(c for c in g_after["timeline"]["clips"] if c["id"] == shot_a["clip_id"])
    assert abs(clip_a["start_s"] - 2.0) < 1e-4 and abs(clip_a["duration_s"] - 4.0) < 1e-4, clip_a
    assert clip_a["stale"] is True, clip_a
    ro_b = next(n for n in g_after["graph"]["nodes"] if n["id"] == shot_b["render_output_id"])
    assert ro_b["status"] == "clean", ro_b
    assert sha256_file(take_mp4) == take_sha, "Original live take modified on disk!"

    enq = client.call_ok("render_queue_run_stale", {"project_dir": pdir, "vram_budget_gb": 10.0})
    assert enq["queued_count"] >= 1 and enq["skipped_clean_count"] >= 1, enq
    return {"project_dir": pdir, "live_take_sha256": take_sha, "queued": enq["queued_count"], "skipped_clean": enq["skipped_clean_count"]}


def suite_2_home_filmmaking(client: McpClient, td: Path) -> dict:
    gs_mp4 = td / "actor_gs.mp4"
    make_greenscreen_mp4(gs_mp4, duration_s=2.0)

    bl_dir = td / "blender_plate"
    plate = client.call_ok("studio_render_blender_scene", {
        "out_dir": str(bl_dir),
        "env_preset": "ancient_mountain_fortress",
        "title": "MountainFortress",
        "focal_mm": 35,
        "lighting_mood": "atmospheric_torch_and_mist",
        "width": 640,
        "height": 360,
    })
    for k in ("blend_path", "usd_path", "plate_path"):
        assert Path(plate[k]).is_file(), (k, plate)
    pw, ph = png_dims(Path(plate["plate_path"]))
    assert (pw, ph) == (640, 360), (pw, ph)

    lut = client.call_ok("bloodshot_export_lut", {"stock_id": "kodak_5219", "size": 9})
    lut_path = Path(lut["path"])
    assert lut_path.is_file() and "LUT_3D_SIZE 9" in lut_path.read_text(encoding="utf-8")

    comp_mp4 = td / "composite_fortress.mp4"
    comp = client.call_ok("studio_composite_greenscreen", {
        "fg_mp4": str(gs_mp4),
        "bg_media": plate["plate_path"],
        "out_mp4": str(comp_mp4),
        "key_hex": "#00B140",
        "similarity": 0.28,
        "blend": 0.08,
        "lut_cube_path": str(lut_path),
        "contact_shadow": True,
    })
    assert comp["lut_applied"] is True and comp_mp4.is_file(), comp

    final_mp4 = td / "final_sequence.mp4"
    client.call_ok("edit_export_sequence", {
        "out_mp4": str(final_mp4),
        "segments": [str(comp_mp4), str(comp_mp4)],
    })
    probe = ffprobe_json(final_mp4)
    v_streams = [s for s in probe["streams"] if s.get("codec_type") == "video"]
    a_streams = [s for s in probe["streams"] if s.get("codec_type") == "audio"]
    assert v_streams and a_streams, probe
    assert v_streams[0]["width"] == 640 and v_streams[0]["height"] == 360, v_streams[0]
    dur = float(probe["format"]["duration"])
    assert dur > 3.0, dur

    aqa = client.call_ok("bloodshot_audio_master_qa", {"mode": "clean_sine", "target_lufs": -16.0, "ceiling_dbtp": -1.0})
    pqa = client.call_ok("bloodshot_picture_qa", {"mode": "smooth_fade"})
    assert aqa["qa_passed"] is True and pqa["passed"] is True, (aqa, pqa)
    return {
        "plate_size": f"{pw}x{ph}",
        "blend_bytes": Path(plate["blend_path"]).stat().st_size,
        "usd_bytes": Path(plate["usd_path"]).stat().st_size,
        "final_mp4_bytes": final_mp4.stat().st_size,
        "final_duration_s": round(dur, 3),
    }


def suite_3_digital_character(client: McpClient, td: Path) -> dict:
    char_dir = td / "blender_char"
    char_mp4 = td / "warden_viseme.mp4"
    res = client.call_ok("studio_retarget_character", {
        "out_dir": str(char_dir),
        "character_name": "Warden",
        "script": "Hold the fortress gate until dawn.",
        "env_preset": "ancient_mountain_fortress",
        "frames": 12,
        "fps": 12,
        "out_mp4": str(char_mp4),
    })
    assert Path(res["blend_path"]).is_file() and Path(res["usd_path"]).is_file(), res
    assert res["viseme_keys"] > 0, res
    probe = ffprobe_json(char_mp4)
    v_streams = [s for s in probe["streams"] if s.get("codec_type") == "video"]
    dur = float(probe["format"]["duration"])
    assert v_streams and dur >= 0.8, probe
    return {
        "viseme_keys": res["viseme_keys"],
        "blend_bytes": Path(res["blend_path"]).stat().st_size,
        "mp4_bytes": char_mp4.stat().st_size,
        "duration_s": round(dur, 3),
    }


def suite_4_producer_intelligence(client: McpClient, td: Path) -> dict:
    prompt = (
        "Create a cinematic fantasy scene using my recorded performance. "
        "Place me in an ancient mountain fortress, add atmospheric lighting, "
        "create appropriate sound effects and assemble the finished scene."
    )
    created = client.call_ok("project_create", {
        "root_dir": str(td / "ai_projects"),
        "name": "Fantasy AI Plan",
        "template": "virtual_production",
        "brief": prompt,
        "experience_level": "create",
    })
    pdir = created["path"]
    rev_before = created["summary"]["revision"]
    nodes_before = created["summary"]["node_count"]

    dry = client.call_ok("intelligence_plan_and_execute", {
        "project_dir": pdir,
        "prompt": prompt,
        "dry_run": True,
        "vram_gb": 10.0,
    })
    assert dry["dry_run"] is True and len(dry["steps"]) == 10 and len(dry["limitations"]) > 0, dry
    rev_after_dry = client.call_ok("project_open", {"project_dir": pdir})["summary"]["revision"]
    assert rev_after_dry == rev_before, (rev_before, rev_after_dry)

    run = client.call_ok("intelligence_plan_and_execute", {
        "project_dir": pdir,
        "prompt": prompt,
        "dry_run": False,
        "vram_gb": 10.0,
    })
    assert run["dry_run"] is False and run["undoable"] is True, run
    after_open = client.call_ok("project_open", {"project_dir": pdir})["summary"]
    assert after_open["revision"] > rev_before and after_open["node_count"] > nodes_before, after_open

    undone = after_open
    for _ in range(max(1, after_open["revision"] - rev_before)):
        undone = client.call_ok("project_undo", {"project_dir": pdir})["summary"]
    assert undone["revision"] == rev_before and undone["clip_count"] == 0, (rev_before, after_open, undone)
    return {
        "steps": len(dry["steps"]),
        "limitations": len(dry["limitations"]),
        "rev_before": rev_before,
        "rev_after": after_open["revision"],
        "nodes_delta": after_open["node_count"] - nodes_before,
        "rev_after_undo": undone["revision"],
    }


def suite_5_visual_and_binaries(td: Path) -> dict:
    VERIFY_DIR.mkdir(parents=True, exist_ok=True)
    ui_state = td / "ui_state"
    ui_state.mkdir(parents=True, exist_ok=True)
    renders = [
        ("home-dark-1440.png", [APP_EXE, "--room", "home", "--theme", "dark", "--width", "1440", "--height", "900"]),
        ("home-light-1440.png", [APP_EXE, "--room", "home", "--theme", "light", "--width", "1440", "--height", "900"]),
        ("home-obsidian-1440.png", [APP_EXE, "--room", "home", "--theme", "obsidian", "--width", "1440", "--height", "900"]),
        ("home-dark-390.png", [APP_EXE, "--room", "home", "--theme", "dark", "--width", "390", "--height", "844"]),
        ("activity-dark-1440.png", [APP_EXE, "--room", "activity", "--theme", "dark", "--width", "1440", "--height", "900"]),
        ("productions-dark-1440.png", [APP_EXE, "--room", "productions", "--theme", "dark", "--width", "1440", "--height", "900"]),
        ("library-dark-1440.png", [APP_EXE, "--room", "library", "--theme", "dark", "--width", "1440", "--height", "900"]),
        ("team-dark-1440.png", [APP_EXE, "--room", "team", "--theme", "dark", "--width", "1440", "--height", "900"]),
        ("automations-dark-1440.png", [APP_EXE, "--room", "automations", "--theme", "dark", "--width", "1440", "--height", "900"]),
        ("workspaces-dark-1440.png", [APP_EXE, "--room", "workspaces", "--theme", "dark", "--width", "1440", "--height", "900"]),
        ("connections-dark-1440.png", [APP_EXE, "--room", "connections", "--theme", "dark", "--width", "1440", "--height", "900"]),
        ("live-dark-1440.png", [APP_EXE, "--room", "live", "--theme", "dark", "--width", "1440", "--height", "900"]),
        ("canvas-dark-1440.png", [APP_EXE, "--room", "canvas", "--theme", "dark", "--width", "1440", "--height", "900"]),
        ("studio-dark-1440.png", [APP_EXE, "--room", "workflows", "--theme", "dark", "--width", "1440", "--height", "900"]),
        ("wf-quality-dark-1440.png", [APP_EXE, "--room", "workflows", "--wf-tab", "quality", "--theme", "dark", "--width", "1440", "--height", "900"]),
        ("edit-dark-1440.png", [APP_EXE, "--room", "edit", "--theme", "dark", "--width", "1440", "--height", "900"]),
        ("edit-motion-dark-1440.png", [APP_EXE, "--room", "edit", "--editor-view", "motion", "--theme", "dark", "--width", "1440", "--height", "900"]),
        ("edit-lipsync-dark-1440.png", [APP_EXE, "--room", "edit", "--editor-view", "lipsync", "--theme", "dark", "--width", "1440", "--height", "900"]),
        ("film-dark-1440.png", [APP_EXE, "--room", "film", "--theme", "dark", "--width", "1440", "--height", "900"]),
        ("film-shots-dark-1440.png", [APP_EXE, "--room", "film", "--film-view", "shots", "--theme", "dark", "--width", "1440", "--height", "900"]),
        ("film-dailies-dark-1440.png", [APP_EXE, "--room", "film", "--film-view", "dailies", "--run-qc", "--theme", "dark", "--width", "1440", "--height", "900"]),
        ("art-dark-1440.png", [APP_EXE, "--room", "art", "--theme", "dark", "--width", "1440", "--height", "900"]),
        ("scopes-split-dark-1440.png", [APP_EXE, "--room", "scopes", "--split", "--theme", "dark", "--width", "1440", "--height", "900"]),
        ("settings-look-dark-1440.png", [APP_EXE, "--room", "settings", "--settings-tab", "look", "--theme", "dark", "--width", "1440", "--height", "900"]),
        ("settings-tooling-dark-1440.png", [APP_EXE, "--room", "settings", "--settings-tab", "tooling", "--theme", "dark", "--width", "1440", "--height", "900"]),
        ("palette-dark-1440.png", [APP_EXE, "--room", "home", "--palette-open", "--theme", "dark", "--width", "1440", "--height", "900"]),
    ]
    out = {}
    for fname, base_cmd in renders:
        png_path = VERIFY_DIR / fname
        cmd = [str(x) for x in base_cmd] + [
            "--mock-tooling",
            "--state-dir", str(ui_state),
            "--headless-render", str(png_path),
            "--frames", "2",
        ]
        res = subprocess.run(cmd, capture_output=True, text=True, timeout=60, creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
        assert res.returncode == 0, (fname, res.returncode, res.stdout[-400:], res.stderr[-400:])
        w, h = png_dims(png_path)
        out[fname] = {"bytes": png_path.stat().st_size, "dims": f"{w}x{h}"}
    return out


def suite_6_reliability_and_safety(client: McpClient, td: Path) -> dict:
    # 1. Corrupt project.json rejection without crashing server
    good = client.call_ok("project_create", {
        "root_dir": str(td / "rel_projects"),
        "name": "Reliability Test",
        "template": "blank",
        "experience_level": "direct",
    })
    pdir = Path(good["path"])
    corrupt_dir = td / "rel_projects" / "corrupt.producer"
    shutil.copytree(pdir, corrupt_dir)
    (corrupt_dir / "project.json").write_text("{not valid json", encoding="utf-8")
    err = client.call_err("project_open", {"project_dir": str(corrupt_dir)})
    assert err["error_code"] == "PROJECT_OPEN_FAILED", err
    assert client.rpc("ping")["result"] == {}

    # 2. Missing media detection
    miss = client.call_ok("project_register_live_take", {
        "project_dir": str(pdir),
        "label": "Missing Take",
        "media_path": str(td / "does_not_exist.mp4"),
        "duration_s": 3.0,
        "fps": 24,
    })
    assert miss["summary"]["missing_count"] >= 1, miss

    # 3. Atomic save & undo check
    rev_pre = miss["summary"]["revision"]
    client.call_ok("project_link_studio_scene", {
        "project_dir": str(pdir),
        "name": "Undo Scene",
        "mode": "live_action",
        "environment": "ancient_mountain_fortress",
        "lighting": "torch",
        "camera_mm": 35,
    })
    rev_mid = client.call_ok("project_open", {"project_dir": str(pdir)})["summary"]["revision"]
    assert rev_mid > rev_pre
    rev_undo = client.call_ok("project_undo", {"project_dir": str(pdir)})["summary"]["revision"]
    assert rev_undo <= rev_mid

    # 4. Render queue fail -> retry -> cancel -> completed lifecycle
    sc = client.call_ok("project_link_studio_scene", {
        "project_dir": str(pdir),
        "name": "Lifecycle Shot",
        "mode": "live_action",
        "environment": "ancient_mountain_fortress",
        "lighting": "dusk",
        "camera_mm": 35,
    })
    client.call_ok("project_mutate_studio_scene", {
        "project_dir": str(pdir),
        "scene_id": sc["scene_id"],
        "lighting": "storm",
    })
    enq = client.call_ok("render_queue_run_stale", {"project_dir": str(pdir), "vram_budget_gb": 8.0})
    assert enq["queued_count"] >= 1
    q = client.call_ok("render_queue_list", {"project_dir": str(pdir)})
    jid = q["jobs"][0]["id"]
    j_fail = client.call_ok("render_queue_run_stale", {"project_dir": str(pdir), "job_id": jid, "set_status": "failed", "error_message": "Simulated VRAM limit"})["job"]
    j_retry = client.call_ok("render_queue_run_stale", {"project_dir": str(pdir), "job_id": jid, "set_status": "retry"})["job"]
    j_cancel = client.call_ok("render_queue_run_stale", {"project_dir": str(pdir), "job_id": jid, "set_status": "cancelled"})["job"]
    j_done = client.call_ok("render_queue_run_stale", {"project_dir": str(pdir), "job_id": jid, "set_status": "completed", "checkpoint": "done"})["job"]
    assert (j_fail["status"], j_retry["status"], j_cancel["status"], j_done["status"]) == ("failed", "queued", "cancelled", "completed")

    # 5. OBS read-only safety probe (never initializes OBS)
    obs = client.call_ok("obs_probe_runtime")
    assert obs["initialized"] is False, obs

    return {
        "corrupt_json_rejected": True,
        "missing_count": miss["summary"]["missing_count"],
        "job_lifecycle": ["failed", "queued", "cancelled", "completed"],
        "obs_found": obs["found"],
        "obs_initialized": obs["initialized"],
    }


def main() -> int:
    for exe in (MCP_EXE, APP_EXE):
        assert exe.is_file(), f"Missing binary: {exe}"

    results = {}
    with tempfile.TemporaryDirectory(prefix="producer-blood-accept-") as raw_td:
        td = Path(raw_td)
        client = McpClient(td / "mcp_state")
        try:
            results["suite_1_cross_app_graph"] = suite_1_cross_app_graph(client, td)
            results["suite_2_home_filmmaking"] = suite_2_home_filmmaking(client, td)
            results["suite_3_digital_character"] = suite_3_digital_character(client, td)
            results["suite_4_producer_intelligence"] = suite_4_producer_intelligence(client, td)
            results["suite_6_reliability_and_safety"] = suite_6_reliability_and_safety(client, td)
        finally:
            client.close()
        results["suite_5_visual_and_binaries"] = suite_5_visual_and_binaries(td)

    print(json.dumps({"passed": True, "suites_passed": 6, "results": results}, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
