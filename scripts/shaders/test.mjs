import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { prepareShader } from "@vgpu/wgsl/prepare";
import { resolveShader } from "@vgpu/wgsl/runtime";
import {
  compute,
  effect,
  frame,
  init,
  sampler,
  storage,
  target,
  texture,
} from "vgpu/mock";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const WGSL_ROOT = path.join(HERE, "wgsl");
const UI_ROOT = path.resolve(HERE, "../../studio-ui");

async function loadShader(rel) {
  const resolved = await resolveShader({
    entry: path.join(WGSL_ROOT, rel),
    rootDir: WGSL_ROOT,
    validate: "off",
  });
  return prepareShader(
    { wgsl: resolved.wgsl, functionExports: resolved.functionExports },
    rel,
  );
}

test("scopes compute and render pipelines compile and execute on vgpu/mock", async () => {
  const gpu = await init();
  try {
    const clearSrc = await loadShader("scopes/clear.wgsl");
    const analyseSrc = await loadShader("scopes/analyse.wgsl");
    const clipSrc = await loadShader("scopes/clip.wgsl");
    const histSrc = await loadShader("scopes/histogram.wgsl");
    const traceSrc = await loadShader("scopes/trace.wgsl");
    const dotsSrc = await loadShader("scopes/dots.wgsl");

    const levels = storage(gpu, 512 * 256 * 4 * 4, "read-write");
    const chroma = storage(gpu, 256 * 256 * 4, "read-write");
    const histogram = storage(gpu, 4 * 256 * 4, "read-write");
    const clips = storage(gpu, 8 * 4, "read-write");
    const pic = texture(gpu, {
      kind: "2d",
      size: [64, 36],
      format: "rgba8unorm",
      usage: ["copy_dst", "render_attachment", "texture_binding"],
    });
    const out = target(gpu, { size: [256, 128], format: "rgba8unorm" });

    const clearPipe = compute(gpu, clearSrc, {
      set: {
        params: { lengths: [512 * 256 * 4, 256 * 256, 1024, 8] },
        levels,
        chroma,
        histogram,
        clips,
      },
    });
    const analysePipe = compute(gpu, analyseSrc, {
      set: {
        params: {
          size_grid: [64, 36, 64, 36],
          config: [64, 15, 1, 0],
          flags: [0, 0, 0, 0],
          to0: [1, 0, 0, 0],
          to1: [0, 1, 0, 0],
          to2: [0, 0, 1, 0],
          g0: [1, 0, 0, 0],
          g1: [0, 1, 0, 0],
          g2: [0, 0, 1, 0],
        },
        picture: pic,
        levels,
        chroma,
      },
    });
    const clipPipe = compute(gpu, clipSrc, {
      set: {
        params: {
          size_limits: [64, 36, 0, 255],
          flags: [0, 0, 0, 0],
          to0: [1, 0, 0, 0],
          to1: [0, 1, 0, 0],
          to2: [0, 0, 1, 0],
          g0: [1, 0, 0, 0],
          g1: [0, 1, 0, 0],
          g2: [0, 0, 1, 0],
        },
        picture: pic,
        clips,
      },
    });
    const histPipe = compute(gpu, histSrc, {
      set: {
        params: { config: [64, 0, 0, 0] },
        levels: { buffer: levels.gpu },
        histogram,
      },
    });
    const tracePipe = effect(gpu, traceSrc, {
      blend: "additive",
      set: {
        u: {
          origin_area: [0, 0, 256, 128],
          grid_meta: [64, 36, 0, 64],
          params: [1, 0, 0, 0],
          ink: [1, 1, 1, 1],
        },
        levels: { buffer: levels.gpu },
      },
    });
    const dotsPipe = effect(gpu, dotsSrc, {
      blend: "additive",
      set: {
        u: {
          origin_area: [0, 0, 128, 128],
          params: [64 * 36, 1, 2.1, 1],
          ink: [1, 1, 1, 1],
        },
        chroma: { buffer: chroma.gpu },
      },
    });

    await Promise.all([
      clearPipe.compile(),
      analysePipe.compile(),
      clipPipe.compile(),
      histPipe.compile(),
      tracePipe.compile(out),
      dotsPipe.compile(out),
    ]);

    const errors = [];
    gpu.onError((e) => errors.push(e));
    frame(gpu, (f) => {
      f.computePass((p) => {
        p.dispatch(clearPipe, Math.ceil((512 * 256 * 4) / 256));
        p.dispatch(analysePipe, Math.ceil(64 / 16), Math.ceil(36 / 16));
        p.dispatch(clipPipe, Math.ceil(64 / 16), Math.ceil(36 / 16));
        p.dispatch(histPipe, 16);
      });
      f.pass({ target: out, clear: [0, 0, 0, 0] }, (p) => {
        p.draw(tracePipe);
        p.draw(dotsPipe);
      });
    });
    await gpu.settled();
    assert.deepEqual(errors, []);
  } finally {
    gpu.dispose();
  }
});

test("color grading 3D LUT pipeline compiles and runs on vgpu/mock", async () => {
  const gpu = await init();
  try {
    const gradeSrc = await loadShader("color/grade.wgsl");
    const srcTex = texture(gpu, {
      kind: "2d",
      size: [32, 32],
      format: "rgba8unorm",
      usage: ["copy_dst", "render_attachment", "texture_binding"],
    });
    const lutTex = texture(gpu, {
      kind: "3d",
      size: [17, 17, 17],
      format: "rgba8unorm",
      usage: ["copy_dst", "texture_binding"],
    });
    const smp = sampler(gpu, { minFilter: "linear", magFilter: "linear" });
    const out = target(gpu, { size: [32, 32], format: "rgba8unorm" });
    const pipe = effect(gpu, gradeSrc, {
      set: {
        u: {
          row0: [1, 0, 0, 0],
          row1: [0, 1, 0, 0],
          row2: [0, 0, 1, 0],
          params: [1, 1, 17, 0],
        },
        source_tex: srcTex,
        source_sampler: smp,
        lut_tex: lutTex,
        lut_sampler: smp,
      },
    });
    await pipe.compile(out);
    const errors = [];
    gpu.onError((e) => errors.push(e));
    frame(gpu, (f) => {
      f.pass({ target: out, clear: [0, 0, 0, 1] }, (p) => p.draw(pipe));
    });
    await gpu.settled();
    assert.deepEqual(errors, []);
  } finally {
    gpu.dispose();
  }
});

test("codefilm shader and finish pipelines compile and run on vgpu/mock", async () => {
  const gpu = await init();
  try {
    const shaderSrc = await loadShader("codefilm/shader.wgsl");
    const finishSrc = await loadShader("codefilm/finish.wgsl");
    const tex = texture(gpu, {
      kind: "2d",
      size: [64, 36],
      format: "rgba8unorm",
      usage: ["copy_dst", "render_attachment", "texture_binding"],
    });
    const smp = sampler(gpu, { minFilter: "linear", magFilter: "linear" });
    const out = target(gpu, { size: [64, 36], format: "rgba8unorm" });
    const shaderPipe = effect(gpu, shaderSrc, {
      set: {
        u: {
          res_time_seed: [64, 36, 1.25, 7],
          style_params: [0, 1, 1, 0],
          cam: [0, 0, 1, 0],
          ground: [0.93, 0.94, 0.92, 1],
          ink: [0.08, 0.13, 0.11, 1],
          accent: [0.93, 0.34, 0.19, 1],
          second: [0.92, 0.70, 0.18, 1],
          third: [0.55, 0.70, 0.65, 1],
        },
      },
    });
    const finishPipe = effect(gpu, finishSrc, {
      set: {
        u: {
          res_mode_seed: [64, 36, 1, 7],
          params: [0.22, 0.02, 0.7, 0],
        },
        frame_tex: tex,
        frame_sampler: smp,
      },
    });
    await Promise.all([shaderPipe.compile(out), finishPipe.compile(out)]);
    const errors = [];
    gpu.onError((e) => errors.push(e));
    frame(gpu, (f) => {
      f.pass({ target: out, clear: [0, 0, 0, 1] }, (p) => p.draw(shaderPipe));
      f.pass({ target: out, clear: [0, 0, 0, 1] }, (p) => p.draw(finishPipe));
    });
    await gpu.settled();
    assert.deepEqual(errors, []);
  } finally {
    gpu.dispose();
  }
});

test("built bundles exist and contain no local paths", () => {
  for (const rel of [
    "scopes/vgpu-scopes.min.js",
    "vgpu-grade.min.js",
    "codefilm/vgpu-codefilm.min.js",
  ]) {
    const file = path.join(UI_ROOT, rel);
    assert.equal(existsSync(file), true, `missing ${rel}`);
    const text = readFileSync(file, "utf8");
    assert.equal(/[A-Za-z]:\\/.test(text), false, `drive path in ${rel}`);
    assert.equal(/\/Users\//.test(text), false, `/Users/ in ${rel}`);
    assert.equal(/\/home\//.test(text), false, `/home/ in ${rel}`);
  }
});
