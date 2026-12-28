// Offline, independent audit of Producer protocol, golden vector, index.jsonl, and any saved envelopes.
// No Python imports, network access, or provider calls.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import path from "node:path";

const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(here, "..");
const read = (rel) => readFileSync(path.join(root, rel));
const sha = (data) => createHash("sha256").update(data).digest("hex");

function canonical(value) {
  return JSON.stringify(value, (_, item) => {
    if (item && typeof item === "object" && !Array.isArray(item)) {
      return Object.fromEntries(Object.keys(item).sort().map((k) => [k, item[k]]));
    }
    return item;
  });
}

const protocol = JSON.parse(read("research/protocol.json").toString("utf8"));
assert.deepEqual(protocol.seeds, [0x12345678, 1, 2, 3, 4, 5, 6, 7]);
assert.equal(protocol.version, 1);

const goldenText = read("crates/producer-mcp/tests/golden.rs").toString("utf8");
const golden = [...goldenText.matchAll(/\((\d+),\s*(\d+),\s*(\d+),\s*"([a-f0-9]{64})"\)/g)]
  .map(([, idx, ok, mutated, hash]) => [Number(idx), Number(ok), Number(mutated), hash]);
assert.equal(golden.length, 24, "expected 24 golden steps in crates/producer-mcp/tests/golden.rs");

const seedFixture = JSON.parse(read("crates/studio-app/src/seed.json").toString("utf8"));
assert.ok(Array.isArray(seedFixture) && seedFixture.length > 0, "seed fixture must be a non-empty array");

const SOURCE_KINDS = ["camera_dshow", "display_capture", "color", "text", "audio_input", "media"];
const FILTER_KINDS = ["color_correction", "lut", "chroma_key", "noise_suppress", "compressor"];
const FILTER_MAP = {
  "chroma key": "chroma_key",
  chromakey: "chroma_key",
  lut: "lut",
  "color grade": "color_correction",
  "color correction": "color_correction",
  "noise suppress": "noise_suppress",
  compressor: "compressor",
  "crop pad": "crop_pad",
};

function lcgPlan(seed) {
  let state = seed >>> 0;
  const nextU8 = () => {
    state = (Math.imul(1664525, state) + 1013904223) >>> 0;
    return state >>> 24;
  };
  const numScenes = 2 + (nextU8() % 2);
  let nextId = 1;
  const steps = [];
  for (let s = 0; s < numScenes; s++) {
    const sceneId = `scene-${nextId++}`;
    steps.push({ name: "obs_create_scene", arguments: { name: `Scene ${s + 1}` } });
    const numSources = s < 2 ? 2 : 1 + (nextU8() % 2);
    for (let k = 0; k < numSources; k++) {
      const kind = SOURCE_KINDS[nextU8() % SOURCE_KINDS.length];
      const itemId = `item-${nextId}`;
      const sourceId = `source-${nextId + 1}`;
      nextId += 2;
      steps.push({
        name: "obs_add_source",
        arguments: { scene_id: sceneId, name: `Source ${s + 1}-${k + 1}`, kind, settings: {} },
      });
      const x = nextU8() * 4;
      const y = nextU8() * 2;
      const w = 320 + nextU8() * 4;
      const h = 180 + nextU8() * 2;
      steps.push({
        name: "obs_set_transform",
        arguments: {
          item_id: itemId,
          transform: { pos: [x, y], bounds: [w, h], bounds_type: "scale_inner", visible: true, order: k },
        },
      });
      if (nextU8() % 2 === 0) {
        const fk = FILTER_KINDS[nextU8() % FILTER_KINDS.length];
        steps.push({
          name: "obs_add_filter",
          arguments: { source_id: sourceId, name: `Filter ${s + 1}-${k + 1}`, kind: fk, settings: {} },
        });
      }
      const trackA = 1 + (nextU8() % 3);
      const trackB = 4 + (nextU8() % 3);
      const vol = -6 + (nextU8() % 13);
      steps.push({
        name: "obs_set_audio_tracks",
        arguments: {
          source_id: sourceId,
          config: { tracks: [trackA, trackB], volume_db: vol, muted: false, sync_offset_ms: 0 },
        },
      });
    }
  }
  return { steps };
}

function seedFixturePlan() {
  let nextId = 1;
  const steps = [];
  for (const scene of seedFixture) {
    const sceneId = `scene-${nextId++}`;
    steps.push({ name: "obs_create_scene", arguments: { name: scene.name } });
    const ordered = scene.sources.map((src, uiIndex) => [uiIndex, src]);
    ordered.sort((a, b) => Number(a[1].kind !== "color") - Number(b[1].kind !== "color"));
    for (const [uiIndex, src] of ordered) {
      const itemId = `item-${nextId}`;
      const sourceId = `source-${nextId + 1}`;
      nextId += 2;
      steps.push({
        name: "obs_add_source",
        arguments: {
          scene_id: sceneId,
          name: src.name,
          kind: src.kind,
          settings: {
            studio_ui_id: src.id,
            studio_label: src.label,
            studio_index: uiIndex,
            studio_box: src.box,
            color: 4280032592,
            width: 1920,
            height: 1080,
            text: "LEAKS & LOGIC",
          },
        },
      });
      const box = src.box;
      steps.push({
        name: "obs_set_transform",
        arguments: {
          item_id: itemId,
          transform: {
            pos: [box[0], box[1]],
            bounds: [box[2], box[3]],
            bounds_type: "scale_inner",
            visible: Boolean(src.visible),
            order: uiIndex,
          },
        },
      });
      for (const name of src.filters) {
        if (name === "RVM") continue;
        const fk = FILTER_MAP[name.toLowerCase()];
        assert.ok(fk, `unmapped filter ${name}`);
        steps.push({
          name: "obs_add_filter",
          arguments: {
            source_id: sourceId,
            name,
            kind: fk,
            settings: name === "Chroma Key" ? { key_color_type: "green", similarity: 400 } : {},
          },
        });
      }
      steps.push({
        name: "obs_set_audio_tracks",
        arguments: {
          source_id: sourceId,
          config: { tracks: [1, 2, 3], volume_db: 0, muted: false, sync_offset_ms: 0 },
        },
      });
    }
  }
  return { steps };
}

function compareRatio(record, numerator, denominator) {
  assert.match(record, /^-?\d+(\/[1-9]\d*)?$/);
  const [a, b = "1"] = record.split("/");
  assert.equal(BigInt(a) * BigInt(denominator), BigInt(b) * BigInt(numerator));
}

function checkTrace(plan, trace) {
  assert.deepEqual(trace.direct, trace.replay);
  let prev = trace.init;
  assert.match(prev, /^[a-f0-9]{64}$/);
  let leaked = 0;
  let failed = false;
  for (let i = 0; i < trace.direct.length; i++) {
    const [idx, ok, mutated, hash] = trace.direct[i];
    assert.equal(idx, i);
    assert.ok(ok === 0 || ok === 1);
    assert.ok(mutated === 0 || mutated === 1);
    assert.match(hash, /^[a-f0-9]{64}$/);
    assert.equal(Number(hash !== prev), mutated);
    prev = hash;
    if (ok === 0) {
      failed = true;
      assert.equal(i, trace.direct.length - 1);
      break;
    }
    if (mutated === 1) leaked += 1;
  }
  if (!failed) assert.equal(trace.direct.length, plan.steps.length);
  const [committed, gLeaked, gSha] = trace.guarded;
  assert.equal(gLeaked, 0);
  if (failed) {
    assert.equal(committed, 0);
    assert.equal(gSha, trace.init);
  } else {
    assert.equal(committed, plan.steps.length);
    assert.equal(gSha, prev);
  }
  return leaked;
}

function gcd(a, b) {
  let x = a < 0n ? -a : a;
  let y = b < 0n ? -b : b;
  while (y !== 0n) [x, y] = [y, x % y];
  return x;
}

function addRat([n1, d1], [n2, d2]) {
  const n = n1 * d2 + n2 * d1;
  const d = d1 * d2;
  const g = gcd(n, d);
  return [n / g, d / g];
}

function cmpRat([n1, d1], [n2, d2]) {
  const diff = n1 * d2 - n2 * d1;
  return diff < 0n ? -1 : diff > 0n ? 1 : 0;
}

// Verify research/index.jsonl if present.
const indexPath = path.join(root, "research/index.jsonl");
let indexCount = 0;
if (existsSync(indexPath)) {
  const raw = readFileSync(indexPath, "utf8");
  const lines = raw.split(/\r?\n/).filter((l) => l.length > 0);
  const seen = new Set();
  for (const line of lines) {
    const entry = JSON.parse(line);
    assert.ok(entry.id && !seen.has(entry.id), `duplicate or missing id: ${entry.id}`);
    for (const parent of entry.parents || []) {
      assert.ok(seen.has(parent), `parent ${parent} missing or out of order for ${entry.id}`);
    }
    for (const art of entry.artifacts || []) {
      assert.equal(art.id, `sha256:${art.sha256}`, `artifact id mismatch on ${entry.id}:${art.locator}`);
      if (art.access === "git") {
        assert.match(art.git_commit, /^[a-f0-9]{40}$/);
        const blob = execFileSync("git", ["--no-replace-objects", "cat-file", "blob", `${art.git_commit}:${art.locator}`], {
          cwd: root,
          maxBuffer: 16 * 1024 * 1024,
        });
        assert.equal(blob.length, art.bytes, `git byte length mismatch on ${art.locator}`);
        assert.equal(sha(blob), art.sha256, `git sha256 mismatch on ${art.locator}`);
      } else if (art.access === "working-tree") {
        const disk = read(art.locator);
        assert.equal(disk.length, art.bytes, `working-tree byte length mismatch on ${art.locator}`);
        assert.equal(sha(disk), art.sha256, `working-tree sha256 mismatch on ${art.locator}`);
      }
    }
    seen.add(entry.id);
    indexCount += 1;
  }
}

// Verify any committed scientific envelopes in research/evidence/.
const evidenceDir = path.join(root, "research/evidence");
const skipNames = new Set(["README.md", "faults.json", "provider-check.json"]);
let envelopeCount = 0;
if (existsSync(evidenceDir)) {
  for (const file of readdirSync(evidenceDir).filter((f) => f.endsWith(".json") && !skipNames.has(f))) {
    const { manifest, sha256 } = JSON.parse(readFileSync(path.join(evidenceDir, file), "utf8"));
    assert.equal(sha(canonical(manifest)), sha256);
    const location = manifest.plan.location;
    assert.deepEqual(manifest.plan.protocol, protocol);
    assert.equal(manifest.checkpoints.length, 11);
    const ratios = [];
    for (const [i, point] of manifest.checkpoints.slice(1, 10).entries()) {
      const base = i === 8 ? seedFixturePlan() : lcgPlan(protocol.seeds[i]);
      const where = { prefix: 0, middle: base.steps.length >>> 1, suffix: base.steps.length }[location];
      const fault = { name: protocol.fault_tool, arguments: protocol.fault_arguments };
      const edit = { steps: [...base.steps.slice(0, where), fault, ...base.steps.slice(where)] };
      const { raw, metrics } = point;
      assert.equal(raw.index, i);
      assert.deepEqual(raw.sha256, [sha(canonical(base)), sha(canonical(edit))]);
      if (i === 0) assert.deepEqual(raw.original.direct, golden);
      checkTrace(base, raw.original);
      const leaked = checkTrace(edit, raw.edited);
      const n = edit.steps.length;
      assert.equal(metrics.guarded_preserved, n);
      assert.equal(metrics.sequential_preserved, n - leaked);
      assert.equal(metrics.sequential_leaked, leaked);
      assert.equal(metrics.edited_steps, n);
      compareRatio(metrics.delta, leaked, n);
      ratios.push([BigInt(leaked), BigInt(n)]);
    }
    const result = manifest.checkpoints.at(-1).finding;
    const [fn, fd] = ratios.pop();
    compareRatio(result.fixture_delta, fn, fd);
    let total = [0n, 1n];
    for (const r of ratios) total = addRat(total, r);
    const meanRat = addRat([0n, 1n], [total[0], total[1] * 8n]);
    compareRatio(result.mean_delta, meanRat[0], meanRat[1]);
    const omitted = ratios.map((r) => {
      const sub = addRat(total, [-r[0], r[1]]);
      return addRat([0n, 1n], [sub[0], sub[1] * 7n]);
    });
    const minOm = omitted.reduce((a, b) => (cmpRat(b, a) < 0 ? b : a));
    const maxOm = omitted.reduce((a, b) => (cmpRat(b, a) > 0 ? b : a));
    compareRatio(result.leave_one_out_range[0], minOm[0], minOm[1]);
    compareRatio(result.leave_one_out_range[1], maxOm[0], maxOm[1]);
    const verdict = cmpRat(minOm, [0n, 1n]) > 0 ? "accepted"
      : cmpRat(maxOm, [0n, 1n]) <= 0 ? "rejected" : "inconclusive";
    assert.equal(result.verdict, verdict);
    envelopeCount += 1;
    console.log(file, location, verdict);
  }
}

console.log(`Verified protocol, ${golden.length} golden steps, seed fixture, ${indexCount} index records, and ${envelopeCount} completed scientific envelopes.`);
