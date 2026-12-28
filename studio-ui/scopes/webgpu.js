import {
  SHADERS,
  compute,
  effect,
  frame,
  init,
  storage,
  surface,
  texture,
} from './vgpu-scopes.min.js';
import { CHROMA_BINS, CODES, TO_709, sampling } from './maths.js';

const MAX_COLS = 512;
const LEVELS_CAP = MAX_COLS * CODES * 4;
const CHROMA_CAP = CHROMA_BINS * CHROMA_BINS;
const HIST_CAP = CODES * 4;
const CLIPS_CAP = 8;
const IDENTITY_MAT = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0];

function labelOf(info) {
  if (!info) return 'WebGPU (vgpu)';
  const parts = [info.description, info.vendor, info.architecture].filter(Boolean);
  return parts.length ? `WebGPU (vgpu) · ${[...new Set(parts)].join(' ')}` : 'WebGPU (vgpu)';
}

function matRows(m) {
  return m
    ? [
        [m[0][0], m[0][1], m[0][2], 0],
        [m[1][0], m[1][1], m[1][2], 0],
        [m[2][0], m[2][1], m[2][2], 0],
      ]
    : [
        [IDENTITY_MAT[0], IDENTITY_MAT[1], IDENTITY_MAT[2], 0],
        [IDENTITY_MAT[4], IDENTITY_MAT[5], IDENTITY_MAT[6], 0],
        [IDENTITY_MAT[8], IDENTITY_MAT[9], IDENTITY_MAT[10], 0],
      ];
}

function gradeRows(grade) {
  if (!grade) {
    return [
      [1, 0, 0, 0],
      [0, 1, 0, 0],
      [0, 0, 1, 0],
    ];
  }
  const { rows, add } = grade;
  return [
    [rows[0], rows[1], rows[2], add[0]],
    [rows[3], rows[4], rows[5], add[1]],
    [rows[6], rows[7], rows[8], add[2]],
  ];
}

export async function createWebGpu(canvas, timing, onLost, isCancelled) {
  if (!navigator.gpu || isCancelled?.()) {
    canvas = null;
    onLost = null;
    isCancelled = null;
    return null;
  }

  let gpu;
  try {
    gpu = await init();
  } catch {
    canvas = null;
    onLost = null;
    isCancelled = null;
    return null;
  }
  if (isCancelled?.()) {
    gpu.dispose();
    canvas = null;
    onLost = null;
    isCancelled = null;
    return null;
  }

  let disposed = false;
  let lost = false;
  const maxTex = gpu.gpu.limits?.maxTextureDimension2D || 8192;
  const renderer = labelOf(gpu.device.adapterInfo);
  const canvasSurface = surface(gpu, canvas, {
    dpr: 1,
    autoResize: false,
    alphaMode: 'premultiplied',
  });

  const levelsBuf = storage(gpu, LEVELS_CAP * 4, 'read-write');
  const chromaBuf = storage(gpu, CHROMA_CAP * 4, 'read-write');
  const histBuf = storage(gpu, HIST_CAP * 4, 'read-write');
  const clipsBuf = storage(gpu, CLIPS_CAP * 4, 'read-write');

  // Holds pictures that only a 2D canvas converts to screen color, such as HDR and wide-gamut video.
  const stage = document.createElement('canvas');
  const stageCtx = stage.getContext('2d', { alpha: false });
  let pictureTex = null;
  let picW = 0;
  let picH = 0;
  let picFormat = '';
  let grid = null;
  let has = { channels: [], vector: false };
  let generation = 0;
  const pending = new Set();
  const completed = [];

  const placeholderTex = texture(gpu, {
    kind: '2d',
    size: [1, 1],
    format: 'rgba8unorm',
    usage: ['copy_dst', 'render_attachment', 'texture_binding'],
  });
  const clearPipe = compute(gpu, SHADERS.clear, {
    label: 'scopes-clear',
    set: {
      params: { lengths: [LEVELS_CAP, CHROMA_CAP, HIST_CAP, CLIPS_CAP] },
      levels: levelsBuf,
      chroma: chromaBuf,
      histogram: histBuf,
      clips: clipsBuf,
    },
  });
  const analysePipe = compute(gpu, SHADERS.analyse, {
    label: 'scopes-analyse',
    set: {
      params: {
        size_grid: [1, 1, 1, 1],
        config: [1, 0, 0, 0],
        flags: [0, 0, 0, 0],
        to0: [1, 0, 0, 0],
        to1: [0, 1, 0, 0],
        to2: [0, 0, 1, 0],
        g0: [1, 0, 0, 0],
        g1: [0, 1, 0, 0],
        g2: [0, 0, 1, 0],
      },
      picture: placeholderTex,
      levels: levelsBuf,
      chroma: chromaBuf,
    },
  });
  const clipPipe = compute(gpu, SHADERS.clip, {
    label: 'scopes-clip',
    set: {
      params: {
        size_limits: [1, 1, 0, 255],
        flags: [0, 0, 0, 0],
        to0: [1, 0, 0, 0],
        to1: [0, 1, 0, 0],
        to2: [0, 0, 1, 0],
        g0: [1, 0, 0, 0],
        g1: [0, 1, 0, 0],
        g2: [0, 0, 1, 0],
      },
      picture: placeholderTex,
      clips: clipsBuf,
    },
  });
  const histPipe = compute(gpu, SHADERS.histogram, {
    label: 'scopes-histogram',
    set: {
      params: { config: [1, 0, 0, 0] },
      levels: { buffer: levelsBuf.gpu },
      histogram: histBuf,
    },
  });
  const tracePipes = [0, 1, 2, 3].map((ch) =>
    effect(gpu, SHADERS.trace, {
      label: `scopes-trace-${ch}`,
      blend: 'additive',
      set: {
        u: {
          origin_area: [0, 0, 1, 1],
          grid_meta: [1, 1, ch, 1],
          params: [1, 0, 0, 0],
          ink: [1, 1, 1, 1],
        },
        levels: { buffer: levelsBuf.gpu },
      },
    }),
  );
  const dotsPipe = effect(gpu, SHADERS.dots, {
    label: 'scopes-dots',
    blend: 'additive',
    set: {
      u: {
        origin_area: [0, 0, 1, 1],
        params: [1, 1, 2, 1],
        ink: [1, 1, 1, 1],
      },
      chroma: { buffer: chromaBuf.gpu },
    },
  });

  try {
    await Promise.all([
      clearPipe.compile(),
      analysePipe.compile(),
      clipPipe.compile(),
      histPipe.compile(),
      ...tracePipes.map((p) => p.compile(canvasSurface)),
      dotsPipe.compile(canvasSurface),
    ]);
  } catch (err) {
    console.warn('WebGPU scopes failed to compile pipelines.', err);
    gpu.dispose();
    canvas = null;
    onLost = null;
    isCancelled = null;
    return null;
  }

  if (isCancelled?.()) {
    stage.width = 0;
    placeholderTex.destroy();
    clearPipe.dispose();
    analysePipe.dispose();
    clipPipe.dispose();
    histPipe.dispose();
    for (const p of tracePipes) p.dispose();
    dotsPipe.dispose();
    levelsBuf.destroy();
    chromaBuf.destroy();
    histBuf.destroy();
    clipsBuf.destroy();
    canvasSurface.dispose();
    gpu.dispose();
    canvas = null;
    onLost = null;
    isCancelled = null;
    return null;
  }

  gpu.lost.then((info) => {
    if (disposed) return;
    lost = true;
    generation++;
    pending.clear();
    completed.length = 0;
    onLost?.(info);
  });

  function ensurePicture(width, height, format) {
    if (pictureTex && picW === width && picH === height && picFormat === format) return;
    pictureTex?.destroy();
    pictureTex = texture(gpu, {
      kind: '2d',
      size: [width, height],
      format,
      usage: ['copy_dst', 'render_attachment', 'texture_binding'],
    });
    picW = width;
    picH = height;
    picFormat = format;
    analysePipe.set({ picture: pictureTex });
    clipPipe.set({ picture: pictureTex });
  }

  function readMany(items, done, transform) {
    if (disposed || lost) return;
    const gen = generation;
    const device = gpu.gpu;
    const enc = device.createCommandEncoder();
    const stagings = items.map(([buf, byteLen]) => {
      const size = Math.max(4, Math.min(buf.size, byteLen));
      const staging = device.createBuffer({
        size,
        usage: GPUBufferUsage.COPY_DST | GPUBufferUsage.MAP_READ,
      });
      enc.copyBufferToBuffer(buf.gpu, 0, staging, 0, size);
      return staging;
    });
    device.queue.submit([enc.finish()]);
    const token = { stagings };
    pending.add(token);
    Promise.all(
      stagings.map((staging) =>
        staging.mapAsync(GPUMapMode.READ).then(() => {
          const out = new Uint32Array(staging.getMappedRange()).slice();
          staging.unmap();
          staging.destroy();
          return out;
        }),
      ),
    ).then(
      (arrays) => {
        pending.delete(token);
        if (disposed || lost || gen !== generation) return;
        completed.push(() => done(transform(arrays)));
      },
      () => {
        pending.delete(token);
        for (const s of stagings) {
          try {
            s.destroy();
          } catch {}
        }
      },
    );
  }

  return {
    kind: 'gpu',
    api: 'webgpu',
    clipEveryPixel: true,
    renderer,
    fits: (w, h) => w <= maxTex && h <= maxTex,
    get waiting() {
      return pending.size + completed.length;
    },
    get busy() {
      return false;
    },

    analyse(source, width, height, { channels, vector, everyPixel, range, color, grade }) {
      const staged = color === 'other';
      if (staged) {
        if (stage.width !== width || stage.height !== height) {
          stage.width = width;
          stage.height = height;
        }
        stageCtx.drawImage(source, 0, 0, width, height);
      } else if (stage.width) {
        stage.width = 0;
      }

      const format = Object.hasOwn(TO_709, color) ? 'rgba16float' : 'rgba8unorm';
      ensurePicture(width, height, format);
      try {
        gpu.gpu.queue.copyExternalImageToTexture(
          { source: staged ? stage : source },
          { texture: pictureTex.gpu, premultipliedAlpha: true },
          [width, height],
        );
      } catch (e) {
        if (e?.name === 'OperationError' && !staged && source instanceof HTMLCanvasElement) {
          if (stage.width !== width || stage.height !== height) {
            stage.width = width;
            stage.height = height;
          }
          stageCtx.fillStyle = '#000';
          stageCtx.fillRect(0, 0, width, height);
          stageCtx.drawImage(source, 0, 0, width, height);
          try {
            gpu.gpu.queue.copyExternalImageToTexture(
              { source: stage },
              { texture: pictureTex.gpu, premultipliedAlpha: true },
              [width, height],
            );
          } catch (retryErr) {
            stage.width = 0;
            throw retryErr;
          }
        } else {
          stage.width = 0;
          throw e;
        }
      }

      const nextGrid = sampling(width, height, everyPixel);
      const levelsCount = nextGrid.columns * CODES * 4;
      const mask = channels.reduce((m, c) => m | (1 << c), 0);
      // copyExternalImageToTexture already converts tagged video frames (e.g. BT.601) into
      // the destination sRGB/BT.709 texture space; re-applying TO_709 double-converts (20-code error).
      const convert = 0;
      const [to0, to1, to2] = matRows(null);
      const [g0, g1, g2] = gradeRows(grade);
      const hasGrade = grade ? 1 : 0;

      clearPipe.set({
        params: { lengths: [levelsCount, CHROMA_CAP, HIST_CAP, CLIPS_CAP] },
      });
      analysePipe.set({
        params: {
          size_grid: [width, height, nextGrid.across, nextGrid.down],
          config: [nextGrid.columns, mask, vector ? 1 : 0, convert],
          flags: [hasGrade, 0, 0, 0],
          to0,
          to1,
          to2,
          g0,
          g1,
          g2,
        },
      });
      clipPipe.set({
        params: {
          size_limits: [width, height, range.black, range.white],
          flags: [convert, hasGrade, 0, 0],
          to0,
          to1,
          to2,
          g0,
          g1,
          g2,
        },
      });
      histPipe.set({ params: { config: [nextGrid.columns, 0, 0, 0] } });

      frame(gpu, (f) => {
        f.computePass((p) => {
          p.dispatch(clearPipe, Math.ceil(Math.max(levelsCount, CHROMA_CAP) / 256));
          if (mask || vector) {
            p.dispatch(
              analysePipe,
              Math.ceil(nextGrid.across / 16),
              Math.ceil(nextGrid.down / 16),
            );
          }
          p.dispatch(clipPipe, Math.ceil(width / 16), Math.ceil(height / 16));
          if (mask) {
            p.dispatch(histPipe, 16);
          }
        });
      });

      grid = nextGrid;
      has = { channels, vector };
      return {
        ...grid,
        samples: grid.across * grid.down,
        estimated: !!grade && staged,
      };
    },

    stats(done) {
      if (!grid) return;
      readMany(
        [
          [histBuf, HIST_CAP * 4],
          [clipsBuf, CLIPS_CAP * 4],
        ],
        done,
        ([bins, clips]) => ({
          histogram: [0, 1, 2, 3].map((c) =>
            Float32Array.from(bins.subarray(c * CODES, (c + 1) * CODES)),
          ),
          low: [clips[0], clips[1], clips[2], clips[3]],
          high: [clips[4], clips[5], clips[6], clips[7]],
        }),
      );
    },

    column(x, done) {
      if (!grid) return;
      const cols = grid.columns;
      readMany(
        [[levelsBuf, cols * CODES * 4 * 4]],
        done,
        ([raw]) => {
          const out = new Float32Array(CODES * 4);
          for (let y = 0; y < CODES * 4; y++) {
            out[y] = raw[y * cols + x];
          }
          return out;
        },
      );
    },

    around(x, y, r, done) {
      if (!grid) return;
      readMany(
        [[chromaBuf, CHROMA_CAP * 4]],
        done,
        ([raw]) => {
          let total = 0;
          const y0 = Math.max(0, y - r);
          const y1 = Math.min(CHROMA_BINS - 1, y + r);
          const x0 = Math.max(0, x - r);
          const x1 = Math.min(CHROMA_BINS - 1, x + r);
          for (let b = y0; b <= y1; b++) {
            const row = b * CHROMA_BINS;
            for (let a = x0; a <= x1; a++) {
              total += raw[row + a];
            }
          }
          return total;
        },
      );
    },

    grids(done) {
      if (!grid) return;
      const cols = grid.columns;
      readMany(
        [
          [levelsBuf, cols * CODES * 4 * 4],
          [chromaBuf, CHROMA_CAP * 4],
        ],
        done,
        ([levels, chroma]) => ({
          levels: Float32Array.from(levels),
          chroma: Float32Array.from(chroma),
        }),
      );
    },

    collect() {
      while (completed.length) {
        const job = completed.shift();
        job();
      }
    },

    draw(views, inks, dotScale, ratio, brightness) {
      if (disposed || lost || !canvas.width || !canvas.height) return;
      if (
        canvasSurface.size[0] !== canvas.width ||
        canvasSurface.size[1] !== canvas.height
      ) {
        canvasSurface.resize([canvas.width, canvas.height]);
      }

      const ops = [];
      if (grid) {
        for (const v of views) {
          if (v.w < 1 || v.h < 1) continue;
          const x0 = Math.max(0, Math.min(canvas.width, Math.floor(v.x)));
          const y0 = Math.max(0, Math.min(canvas.height, Math.floor(v.y)));
          const x1 = Math.max(x0, Math.min(canvas.width, Math.ceil(v.x + v.w)));
          const y1 = Math.max(y0, Math.min(canvas.height, Math.ceil(v.y + v.h)));
          if (x1 <= x0 || y1 <= y0) continue;

          if (v.channel === undefined) {
            if (!has.vector) continue;
            dotsPipe.set({
              u: {
                origin_area: [v.x, v.y, v.w, v.h],
                params: [grid.across * grid.down, dotScale, 2.1 * ratio, brightness],
                ink: inks[0],
              },
            });
            ops.push({ pipe: dotsPipe, x: x0, y: y0, w: x1 - x0, h: y1 - y0 });
          } else {
            if (!has.channels.includes(v.channel)) continue;
            const pipe = tracePipes[v.channel];
            pipe.set({
              u: {
                origin_area: [v.x, v.y, v.w, v.h],
                grid_meta: [grid.across, grid.down, v.channel, grid.columns],
                params: [brightness, 0, 0, 0],
                ink: inks[v.channel],
              },
            });
            ops.push({ pipe, x: x0, y: y0, w: x1 - x0, h: y1 - y0 });
          }
        }
      }

      frame(gpu, (f) => {
        f.pass({ target: canvasSurface, clear: [0, 0, 0, 0] }, () => {});
        for (const op of ops) {
          f.pass(
            {
              target: canvasSurface,
              clear: false,
              viewport: { x: op.x, y: op.y, width: op.w, height: op.h },
              scissor: [op.x, op.y, op.w, op.h],
            },
            (p) => p.draw(op.pipe),
          );
        }
      });
    },

    clear() {
      grid = null;
      generation++;
      pending.clear();
      completed.length = 0;
    },

    timed(work, done) {
      if (!timing || disposed || lost) return work();
      const t0 = performance.now();
      work();
      gpu.gpu.queue.onSubmittedWorkDone().then(
        () => {
          if (!disposed && !lost) done(performance.now() - t0);
        },
        () => {},
      );
    },

    loseDevice() {
      if (disposed) return;
      try {
        gpu.gpu.destroy();
      } catch {}
    },

    destroy() {
      if (disposed) return;
      disposed = true;
      generation++;
      pending.clear();
      completed.length = 0;
      stage.width = 0;
      pictureTex?.destroy();
      placeholderTex.destroy();
      clearPipe.dispose();
      analysePipe.dispose();
      clipPipe.dispose();
      histPipe.dispose();
      for (const p of tracePipes) p.dispose();
      dotsPipe.dispose();
      levelsBuf.destroy();
      chromaBuf.destroy();
      histBuf.destroy();
      clipsBuf.destroy();
      canvasSurface.dispose();
      gpu.dispose();
      canvas = null;
      onLost = null;
      isCancelled = null;
    },
  };
}
