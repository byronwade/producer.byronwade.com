"""Preregistered Producer plan-verification experiment. All inputs are local or generated."""
import hashlib
import json
import os
import platform
import re
import sqlite3
import subprocess
import time
import tomllib
import urllib.request
from fractions import Fraction
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
PROTOCOL = json.loads((HERE / "protocol.json").read_text(encoding="utf-8"))
PROBE = ROOT / "target/debug/examples" / ("research_probe.exe" if os.name == "nt" else "research_probe")
FIXTURE = ROOT / "crates/studio-app/src/seed.json"
GOLDEN = ROOT / "crates/producer-mcp/tests/golden.rs"
SOURCE = ROOT / "docs/research/technical-foundations.md"
URL = "https://arxiv.org/abs/2210.03629"
PAPER = ""
CITATION = {
    "title": "ReAct: Synergizing Reasoning and Acting in Language Models",
    "author": "Shunyu Yao",
    "publication_date": "2023",
    "pdf_url": "https://arxiv.org/pdf/2210.03629.pdf",
}
ENV = {k: v for k, v in os.environ.items() if k.upper() in
       ("PATH", "SYSTEMROOT", "WINDIR", "TEMP", "TMP", "HOME", "USERPROFILE",
        "CARGO_HOME", "RUSTUP_HOME", "PATHEXT", "LOCALAPPDATA")}

SOURCE_KINDS = (
    "camera_dshow",
    "display_capture",
    "color",
    "text",
    "audio_input",
    "media",
)
FILTER_KINDS = (
    "color_correction",
    "lut",
    "chroma_key",
    "noise_suppress",
    "compressor",
)
FILTER_MAP = {
    "chroma key": "chroma_key",
    "chromakey": "chroma_key",
    "lut": "lut",
    "color grade": "color_correction",
    "color correction": "color_correction",
    "noise suppress": "noise_suppress",
    "compressor": "compressor",
    "crop pad": "crop_pad",
}


class Invalid(ValueError):
    pass


def require(condition, reason):
    if not condition:
        raise Invalid(reason)


def digest(data):
    return hashlib.sha256(data).hexdigest()


def encode(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":"), allow_nan=False)


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args):
        raise Invalid("source redirected")


def verify_source(raw):
    require(len(raw) <= 250000, "oversize source")
    page = raw.decode("utf-8")
    for key, value in CITATION.items():
        require(f'<meta name="citation_{key}" content="{value}"' in page, "citation mismatch")
    require("2210.03629" in SOURCE.read_text(encoding="utf-8"), "missing local citation")
    return dict(CITATION, url=URL, sha256=digest(raw), paper_sha256=PAPER,
                supports="ReAct tool-use method provenance only",
                discovery=str(SOURCE.relative_to(ROOT).as_posix()))


def retrieve():
    require(bool(re.fullmatch("[a-f0-9]{64}", PAPER)), "paper requires manual review")
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}), NoRedirect())
    with opener.open(URL, timeout=10) as response:
        require(response.geturl() == URL and response.status == 200, "source unavailable")
        raw = response.read(250001)
    metadata = verify_source(raw)
    with opener.open(CITATION["pdf_url"], timeout=10) as response:
        require(response.geturl() == CITATION["pdf_url"] and response.status == 200, "paper unavailable")
        pdf = response.read(2000001)
    verify_paper(pdf)
    return metadata, raw, pdf


def verify_paper(pdf):
    require(bool(re.fullmatch("[a-f0-9]{64}", PAPER)) and pdf.startswith(b"%PDF-") and digest(pdf) == PAPER,
            "paper requires manual review")


def command(*args):
    return subprocess.check_output(args, cwd=ROOT, env=ENV, timeout=10,
                                   stderr=subprocess.DEVNULL, text=True).strip()


def environment():
    require(platform.python_version() == (HERE / ".python-version").read_text(encoding="utf-8").strip(),
            "use pinned interpreter")
    require(FIXTURE.stat().st_size <= 2097152 and 0 < PROTOCOL["min_steps"] <= PROTOCOL["max_steps"] <= 256,
            "oversize dataset")
    require(len(set(PROTOCOL["seeds"])) == len(PROTOCOL["seeds"]) == 8
            and all(type(v) is int and 0 <= v < 2**32 for v in PROTOCOL["seeds"])
            and PROTOCOL["seeds"][0] == 0x12345678
            and PROTOCOL["fault_tool"] == "obs_set_audio_tracks"
            and PROTOCOL["fault_arguments"] == {"source_id": "source-invalid", "config": {"tracks": [7]}}
            and PROTOCOL["timeout_seconds"] == 10
            and PROTOCOL["max_attempts_per_step"] == 2, "unsupported protocol")
    files = [
        HERE / "protocol.json",
        HERE / ".python-version",
        *sorted(p for p in HERE.glob("*.py") if not p.name.startswith("test_")),
        FIXTURE,
        GOLDEN,
        SOURCE,
        ROOT / "Cargo.lock",
        ROOT / "Cargo.toml",
        ROOT / "crates/producer-mcp/Cargo.toml",
        ROOT / "crates/producer-mcp/examples/research_probe.rs",
        *sorted((ROOT / "crates/producer-mcp/src").glob("*.rs")),
        ROOT / "crates/obs-bridge/Cargo.toml",
        *sorted((ROOT / "crates/obs-bridge/src").glob("*.rs")),
    ]
    sums = {p.relative_to(ROOT).as_posix(): digest(
        p.read_bytes().replace(b"\r\n", b"\n")
    ) for p in files}
    return {
        "commit": command("git", "rev-parse", "HEAD"),
        "sources_sha256": sums,
        "probe_sha256": digest(PROBE.read_bytes()),
        "python": platform.python_version(),
        "sqlite": sqlite3.sqlite_version,
        "rustc": command("rustc", "--version"),
        "cargo": command("cargo", "--version"),
        "text_checksum_normalization": "CRLF to LF",
        "hardware": [platform.system(), platform.release(), platform.machine(),
                     platform.processor(), os.cpu_count()],
        "solver": "producer-mcp McpServer<MockBackend> via research_probe, Cargo.lock",
        "versions": {pkg["name"]: pkg["version"] for pkg in
                     tomllib.loads((ROOT / "Cargo.lock").read_text(encoding="utf-8"))["package"]
                     if pkg["name"] in ("producer-mcp", "obs-bridge", "jsonschema", "serde_json")},
        "commands": ["cargo build --frozen -p producer-mcp --example research_probe",
                     "python -E research/engine.py worker --once",
                     "target/debug/examples/research_probe < generated-plan.json"],
    }


def lcg_plan(seed):
    state = seed & 0xffffffff

    def next_u8():
        nonlocal state
        state = (1664525 * state + 1013904223) & 0xffffffff
        return state >> 24

    num_scenes = 2 + (next_u8() % 2)
    next_id = 1
    steps = []
    for s in range(num_scenes):
        scene_id = f"scene-{next_id}"
        next_id += 1
        steps.append({"name": "obs_create_scene", "arguments": {"name": f"Scene {s + 1}"}})
        num_sources = 2 if s < 2 else 1 + (next_u8() % 2)
        for k in range(num_sources):
            kind = SOURCE_KINDS[next_u8() % len(SOURCE_KINDS)]
            item_id = f"item-{next_id}"
            source_id = f"source-{next_id + 1}"
            next_id += 2
            steps.append({
                "name": "obs_add_source",
                "arguments": {
                    "scene_id": scene_id,
                    "name": f"Source {s + 1}-{k + 1}",
                    "kind": kind,
                    "settings": {},
                },
            })
            x = next_u8() * 4
            y = next_u8() * 2
            w = 320 + next_u8() * 4
            h = 180 + next_u8() * 2
            steps.append({
                "name": "obs_set_transform",
                "arguments": {
                    "item_id": item_id,
                    "transform": {
                        "pos": [x, y],
                        "bounds": [w, h],
                        "bounds_type": "scale_inner",
                        "visible": True,
                        "order": k,
                    },
                },
            })
            if next_u8() % 2 == 0:
                fk = FILTER_KINDS[next_u8() % len(FILTER_KINDS)]
                steps.append({
                    "name": "obs_add_filter",
                    "arguments": {
                        "source_id": source_id,
                        "name": f"Filter {s + 1}-{k + 1}",
                        "kind": fk,
                        "settings": {},
                    },
                })
            track_a = 1 + (next_u8() % 3)
            track_b = 4 + (next_u8() % 3)
            vol = -6 + (next_u8() % 13)
            steps.append({
                "name": "obs_set_audio_tracks",
                "arguments": {
                    "source_id": source_id,
                    "config": {
                        "tracks": [track_a, track_b],
                        "volume_db": vol,
                        "muted": False,
                        "sync_offset_ms": 0,
                    },
                },
            })
    return {"steps": steps}


def seed_fixture_plan():
    scenes = json.loads(FIXTURE.read_text(encoding="utf-8"))
    next_id = 1
    steps = []
    for scene in scenes:
        scene_id = f"scene-{next_id}"
        next_id += 1
        steps.append({"name": "obs_create_scene", "arguments": {"name": scene["name"]}})
        ordered = list(enumerate(scene["sources"]))
        ordered.sort(key=lambda pair: pair[1]["kind"] != "color")
        for ui_index, src in ordered:
            item_id = f"item-{next_id}"
            source_id = f"source-{next_id + 1}"
            next_id += 2
            kind = src["kind"]
            if kind == "droid_cam":
                kind = "droid_cam"
            steps.append({
                "name": "obs_add_source",
                "arguments": {
                    "scene_id": scene_id,
                    "name": src["name"],
                    "kind": kind,
                    "settings": {
                        "studio_ui_id": src["id"],
                        "studio_label": src["label"],
                        "studio_index": ui_index,
                        "studio_box": src["box"],
                        "color": 4280032592,
                        "width": 1920,
                        "height": 1080,
                        "text": "LEAKS & LOGIC",
                    },
                },
            })
            box = src["box"]
            steps.append({
                "name": "obs_set_transform",
                "arguments": {
                    "item_id": item_id,
                    "transform": {
                        "pos": [float(box[0]), float(box[1])],
                        "bounds": [float(box[2]), float(box[3])],
                        "bounds_type": "scale_inner",
                        "visible": bool(src["visible"]),
                        "order": ui_index,
                    },
                },
            })
            for name in src["filters"]:
                if name == "RVM":
                    continue
                fk = FILTER_MAP[name.lower()]
                settings = {"key_color_type": "green", "similarity": 400} if name == "Chroma Key" else {}
                steps.append({
                    "name": "obs_add_filter",
                    "arguments": {
                        "source_id": source_id,
                        "name": name,
                        "kind": fk,
                        "settings": settings,
                    },
                })
            steps.append({
                "name": "obs_set_audio_tracks",
                "arguments": {
                    "source_id": source_id,
                    "config": {
                        "tracks": [1, 2, 3],
                        "volume_db": 0.0,
                        "muted": False,
                        "sync_offset_ms": 0,
                    },
                },
            })
    return {"steps": steps}


def golden():
    rows = re.findall(r'\((\d+),\s*(\d+),\s*(\d+),\s*"([a-f0-9]{64})"\)', GOLDEN.read_text(encoding="utf-8"))
    require(len(rows) == 24, "unrecognized golden vector")
    return [[int(a), int(b), int(c), d] for a, b, c, d in rows]


def probe(plan_dict):
    payload = encode(plan_dict).encode("utf-8")
    result = subprocess.run([PROBE], input=payload, capture_output=True, cwd=ROOT,
                            env=ENV, timeout=PROTOCOL["timeout_seconds"], check=True)
    traces = {"init": None, "direct": [], "replay": [], "guarded": None}
    for row in result.stdout.decode("ascii").splitlines():
        parts = row.split()
        kind = parts[0]
        if kind == "init":
            require(len(parts) == 2 and traces["init"] is None, "boundary error")
            traces["init"] = parts[1]
        elif kind in ("direct", "replay"):
            require(len(parts) == 5, "boundary error")
            traces[kind].append([int(parts[1]), int(parts[2]), int(parts[3]), parts[4]])
        elif kind == "guarded":
            require(len(parts) == 4 and traces["guarded"] is None, "boundary error")
            traces["guarded"] = [int(parts[1]), int(parts[2]), parts[3]]
        else:
            raise Invalid("boundary error")
    return traces


def verify_traces(plan_dict, traces):
    require(isinstance(traces, dict) and set(traces) == {"init", "direct", "replay", "guarded"},
            "boundary error")
    init_sha = traces["init"]
    require(isinstance(init_sha, str) and re.fullmatch("[a-f0-9]{64}", init_sha), "state conservation")
    rows = traces["direct"]
    require(rows == traces["replay"], "replay divergence")
    total_steps = len(plan_dict["steps"])
    prev = init_sha
    failed = False
    for i, entry in enumerate(rows):
        require(isinstance(entry, list) and len(entry) == 4, "boundary error")
        idx, ok, mutated, sha_val = entry
        require(idx == i and ok in (0, 1) and mutated in (0, 1), "boundary error")
        require(isinstance(sha_val, str) and re.fullmatch("[a-f0-9]{64}", sha_val), "state conservation")
        require(int(sha_val != prev) == mutated, "state conservation")
        prev = sha_val
        if ok == 0:
            failed = True
            require(i == len(rows) - 1, "boundary error")
            break
    if not failed:
        require(len(rows) == total_steps, "state conservation")
    guarded = traces["guarded"]
    require(isinstance(guarded, list) and len(guarded) == 3, "guarded invariant")
    committed, leaked, guarded_sha = guarded
    require(all(type(v) is int and v >= 0 for v in (committed, leaked)), "guarded invariant")
    require(isinstance(guarded_sha, str) and re.fullmatch("[a-f0-9]{64}", guarded_sha), "guarded invariant")
    if failed:
        require(committed == 0 and leaked == 0 and guarded_sha == init_sha, "guarded invariant")
    else:
        require(committed == total_steps and leaked == 0 and guarded_sha == prev, "guarded invariant")
    return rows


def inputs(index, location):
    seeds = PROTOCOL["seeds"]
    base = lcg_plan(seeds[index]) if index < len(seeds) else seed_fixture_plan()
    steps = list(base["steps"])
    position = {"prefix": 0, "middle": len(steps) // 2, "suffix": len(steps)}[location]
    fault = {"name": PROTOCOL["fault_tool"], "arguments": PROTOCOL["fault_arguments"]}
    edited = {"steps": steps[:position] + [fault] + steps[position:]}
    return base, edited


def measure(index, location):
    start = time.monotonic()
    base, edit = inputs(index, location)
    return {
        "index": index,
        "sha256": [digest(encode(base).encode()), digest(encode(edit).encode())],
        "original": probe(base),
        "edited": probe(edit),
        "elapsed_ns": int((time.monotonic() - start) * 1e9),
    }


def validate(raw, index, location):
    base, edit = inputs(index, location)
    require(raw["index"] == index and
            raw["sha256"] == [digest(encode(base).encode()), digest(encode(edit).encode())],
            "dataset mismatch")
    left, right = raw["original"], raw["edited"]
    old_rows = verify_traces(base, left)
    new_rows = verify_traces(edit, right)
    require(all(ok == 1 for _, ok, _, _ in old_rows), "baseline plan failed")
    if index == 0:
        require(old_rows == golden(), "golden mismatch")
    seq_leaked = sum(mut for _, ok, mut, _ in new_rows if ok == 1)
    guarded_leaked = right["guarded"][1]
    edited_steps = len(edit["steps"])
    require(0 <= seq_leaked <= edited_steps and guarded_leaked == 0, "invalid units")
    guarded_preserved = edited_steps - guarded_leaked
    seq_preserved = edited_steps - seq_leaked
    return {
        "guarded_preserved": guarded_preserved,
        "sequential_preserved": seq_preserved,
        "sequential_leaked": seq_leaked,
        "edited_steps": edited_steps,
        "delta": str(Fraction(guarded_preserved - seq_preserved, edited_steps)),
    }


def analyze(records):
    count = len(PROTOCOL["seeds"])
    require(len(records) == count + 1 and count >= 2, "incomplete panel")
    values = [Fraction(row["delta"]) for row in records[:count]]
    total = sum(values)
    means = [sum(values[:n]) / n for n in (2, count // 2, count)]
    omissions = [(total - v) / (count - 1) for v in values]
    verdict = ("accepted" if min(omissions) > 0 else
               "rejected" if max(omissions) <= 0 else "inconclusive")
    holdout = Fraction(records[-1]["delta"])
    return {
        "verdict": verdict,
        "mean_delta": str(total / count),
        "range": [str(min(values)), str(max(values))],
        "leave_one_out_range": [str(min(omissions)), str(max(omissions))],
        "prefix_means": list(map(str, means)),
        "fixture_delta": str(holdout),
        "counterexamples_to_strict_dominance": [i for i, x in enumerate(values + [holdout]) if x <= 0],
        "review": "Check prefix symmetry and fault placement. The seed fixture is outside the synthetic estimand.",
        "next": "Test a different fault location with identical seeds.",
    }
