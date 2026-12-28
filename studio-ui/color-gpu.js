'use strict';
// WebGPU (vgpu) 3D LUT + filmic tone-curve preview for HTMLVideoElement grading.
// Falls back cleanly to the caller's SVG feColorMatrix filter when WebGPU is unavailable or lost.
const colorGpu = (() => {
  const DEFAULTS = {
    exposure: 0,
    contrast: 0,
    saturation: 0,
    temperature: 0,
    tint: 0,
    look: 'neutral',
  };
  const FILMIC_MODES = { off: 0, hable: 1, 'pbr-neutral': 2 };
  const LUT_SIZE = 17;
  const LOOK_GAINS = {
    neutral: [1, 1, 1],
    warm: [1, 0.97, 0.88],
    cool: [0.9, 0.98, 1],
    kodak_5219: [1.015, 1.003, 0.98],
    kodak_5247: [1.028, 1.006, 0.962],
    kodak_2383_warm: [1.038, 1.008, 0.948],
    kodak_2383_cool: [0.958, 1.006, 1.034],
    super16: [1.012, 1.002, 0.984],
    agx_digital: [1, 1, 1],
  };

  let gpu = null;
  let initPromise = null;
  let failed = false;
  let filmicMode = 'off';
  let linearSampler = null;
  let lutTextures = {};
  const entries = new Map();

  function hasValues(v) {
    return !!v && Object.keys(DEFAULTS).some((k) => v[k] !== DEFAULTS[k]);
  }

  function needsGpu(v) {
    return hasValues(v) || filmicMode !== 'off';
  }

  function primariesRows(v) {
    const src = v || DEFAULTS;
    const sat = 1 + (src.saturation || 0);
    const c = 1 + (src.contrast || 0);
    const ex = 0.15 * (src.exposure || 0) + 0.5 * (1 - c);
    const warm = src.temperature || 0;
    const tint = src.tint || 0;
    const mult = [
      1 + Math.min(0, warm) * 0.3 - Math.max(0, tint) * 0.1,
      1 - Math.abs(tint) * 0.25,
      1 - Math.max(0, warm) * 0.3 + Math.min(0, tint) * 0.1,
    ];
    const rows = [];
    for (let j = 0; j < 3; j++) {
      const gain = mult[j];
      const w = [0.2126, 0.7152, 0.0722].map(
        (y, i) => gain * c * (y * (1 - sat) + (i === j ? sat : 0)),
      );
      rows.push([w[0], w[1], w[2], ex * gain]);
    }
    return rows;
  }

  function makeLookData(gain, size = LUT_SIZE) {
    const data = new Uint8Array(size * size * size * 4);
    const denom = size - 1;
    let p = 0;
    for (let b = 0; b < size; b++) {
      for (let g = 0; g < size; g++) {
        for (let r = 0; r < size; r++) {
          data[p++] = Math.round(Math.min(1, (r / denom) * gain[0]) * 255);
          data[p++] = Math.round(Math.min(1, (g / denom) * gain[1]) * 255);
          data[p++] = Math.round(Math.min(1, (b / denom) * gain[2]) * 255);
          data[p++] = 255;
        }
      }
    }
    return data;
  }

  function uploadLut(name, data, size) {
    if (!gpu) return null;
    const tex = gpuGradeTexture(size);
    gpu.gpu.queue.writeTexture(
      { texture: tex.gpu },
      data,
      { bytesPerRow: size * 4, rowsPerImage: size },
      [size, size, size],
    );
    lutTextures[name]?.tex?.destroy();
    lutTextures[name] = { tex, size };
    return lutTextures[name];
  }

  function gpuGradeTexture(size) {
    return vgpuGradeKit.texture(gpu, {
      kind: '3d',
      size: [size, size, size],
      format: 'rgba8unorm',
      usage: ['copy_dst', 'texture_binding'],
    });
  }

  function parseCubeLut(text) {
    let size = 0;
    const triplets = [];
    for (const rawLine of String(text).split(/\r?\n/)) {
      const line = rawLine.trim();
      if (!line || line.startsWith('#')) continue;
      if (line.startsWith('LUT_3D_SIZE')) {
        size = Number(line.split(/\s+/)[1]);
        if (!Number.isInteger(size) || size < 2 || size > 65) {
          throw Error('LUT_3D_SIZE must be an integer between 2 and 65.');
        }
        continue;
      }
      if (/^[A-Za-z_]/.test(line)) continue;
      const parts = line.split(/\s+/).map(Number);
      if (parts.length !== 3 || !parts.every(Number.isFinite)) {
        throw Error('Invalid .cube LUT row.');
      }
      triplets.push(parts);
    }
    if (!size || triplets.length !== size * size * size) {
      throw Error('Incomplete .cube 3D LUT data.');
    }
    const data = new Uint8Array(triplets.length * 4);
    for (let i = 0; i < triplets.length; i++) {
      const [r, g, b] = triplets[i];
      data[i * 4] = Math.round(Math.max(0, Math.min(1, r)) * 255);
      data[i * 4 + 1] = Math.round(Math.max(0, Math.min(1, g)) * 255);
      data[i * 4 + 2] = Math.round(Math.max(0, Math.min(1, b)) * 255);
      data[i * 4 + 3] = 255;
    }
    return { size, data };
  }

  function hideEntry(entry) {
    stopPump(entry);
    entry.canvas.hidden = true;
    entry.active = false;
  }

  function stopPump(entry) {
    if (entry.vfc && entry.video.cancelVideoFrameCallback) {
      entry.video.cancelVideoFrameCallback(entry.vfc);
    }
    entry.vfc = 0;
  }

  function handleLoss() {
    gpu = null;
    initPromise = null;
    linearSampler = null;
    lutTextures = {};
    for (const entry of entries.values()) {
      stopPump(entry);
      entry.surface = null;
      entry.pipe = null;
      entry.frameTex = null;
      entry.frameW = 0;
      entry.frameH = 0;
      entry.active = false;
      if (entry.onEvent) {
        for (const type of ['play', 'pause', 'ended', 'seeked', 'loadeddata', 'resize']) {
          entry.video.removeEventListener(type, entry.onEvent);
        }
        entry.onEvent = null;
      }
      entry.canvas.remove();
      entry.fallback?.();
    }
    entries.clear();
  }

  function ensureInit() {
    if (gpu) return Promise.resolve(true);
    if (failed) return Promise.resolve(false);
    if (!navigator.gpu || typeof vgpuGradeKit === 'undefined') {
      failed = true;
      return Promise.resolve(false);
    }
    if (initPromise) return initPromise;
    initPromise = (async () => {
      try {
        const adapter = await navigator.gpu.requestAdapter({
          powerPreference: 'high-performance',
        });
        if (!adapter) {
          failed = true;
          return false;
        }
        gpu = await vgpuGradeKit.init({ powerPreference: 'high-performance' });
        linearSampler = vgpuGradeKit.sampler(gpu, {
          minFilter: 'linear',
          magFilter: 'linear',
          addressModeU: 'clamp-to-edge',
          addressModeV: 'clamp-to-edge',
          addressModeW: 'clamp-to-edge',
        });
        for (const [name, gain] of Object.entries(LOOK_GAINS)) {
          uploadLut(name, makeLookData(gain, LUT_SIZE), LUT_SIZE);
        }
        gpu.lost.then(() => handleLoss());
        return true;
      } catch {
        gpu = null;
        failed = true;
        return false;
      }
    })();
    return initPromise;
  }

  function getEntry(video) {
    let entry = entries.get(video);
    if (entry) return entry;
    const canvas = document.createElement('canvas');
    canvas.className = 'grade-gpu-canvas';
    canvas.setAttribute('aria-hidden', 'true');
    canvas.hidden = true;
    canvas.style.cssText =
      'position:absolute;inset:0;width:100%;height:100%;object-fit:contain;pointer-events:none;background:transparent';
    video.after(canvas);
    entry = {
      video,
      canvas,
      surface: null,
      pipe: null,
      frameTex: null,
      frameW: 0,
      frameH: 0,
      values: null,
      fallback: null,
      active: false,
      vfc: 0,
      onEvent: null,
    };
    entry.onEvent = () => {
      if (!entry.active && !needsGpu(entry.values)) return;
      render(entry);
      arm(entry);
    };
    for (const type of ['play', 'pause', 'ended', 'seeked', 'loadeddata', 'resize']) {
      video.addEventListener(type, entry.onEvent);
    }
    entries.set(video, entry);
    return entry;
  }

  function arm(entry) {
    if (
      !entry.active ||
      entry.vfc ||
      entry.video.paused ||
      entry.video.ended ||
      document.hidden ||
      !entry.video.requestVideoFrameCallback
    ) {
      return;
    }
    entry.vfc = entry.video.requestVideoFrameCallback(() => {
      entry.vfc = 0;
      if (!entry.active) return;
      render(entry);
      arm(entry);
    });
  }

  function render(entry) {
    if (!gpu || !needsGpu(entry.values)) {
      hideEntry(entry);
      return false;
    }
    const { video } = entry;
    if (!video.videoWidth || !video.videoHeight || video.readyState < 2) {
      entry.canvas.hidden = true;
      return false;
    }
    const w = video.videoWidth;
    const h = video.videoHeight;
    if (!entry.surface) {
      entry.surface = vgpuGradeKit.surface(gpu, entry.canvas, {
        dpr: 1,
        autoResize: false,
        alphaMode: 'premultiplied',
      });
    }
    if (entry.surface.size[0] !== w || entry.surface.size[1] !== h) {
      entry.surface.resize([w, h]);
    }
    if (entry.canvas.width !== w || entry.canvas.height !== h) {
      entry.canvas.width = w;
      entry.canvas.height = h;
    }
    if (!entry.frameTex || entry.frameW !== w || entry.frameH !== h) {
      entry.frameTex?.destroy();
      entry.frameTex = vgpuGradeKit.texture(gpu, {
        kind: '2d',
        size: [w, h],
        format: 'rgba8unorm',
        usage: ['copy_dst', 'render_attachment', 'texture_binding'],
      });
      entry.frameW = w;
      entry.frameH = h;
      if (entry.pipe) {
        entry.pipe.set({ source_tex: entry.frameTex });
      }
    }

    const lookName = (entry.values && entry.values.look) || 'neutral';
    const lut = lutTextures[lookName] || lutTextures.neutral;
    if (!entry.pipe) {
      entry.pipe = vgpuGradeKit.effect(gpu, vgpuGradeKit.SHADERS.grade, {
        label: 'color-grade-gpu',
        set: {
          u: {
            row0: [1, 0, 0, 0],
            row1: [0, 1, 0, 0],
            row2: [0, 0, 1, 0],
            params: [1, 0, lut.size, 0],
          },
          source_tex: entry.frameTex,
          source_sampler: linearSampler,
          lut_tex: lut.tex,
          lut_sampler: linearSampler,
        },
      });
    }

    try {
      gpu.gpu.queue.copyExternalImageToTexture(
        { source: video },
        { texture: entry.frameTex.gpu, premultipliedAlpha: true },
        [w, h],
      );
    } catch {
      hideEntry(entry);
      entry.fallback?.();
      return false;
    }

    const [row0, row1, row2] = primariesRows(entry.values);
    const mode = FILMIC_MODES[filmicMode] ?? 0;
    entry.pipe.set({
      u: {
        row0,
        row1,
        row2,
        params: [lookName === 'neutral' ? 0 : 1, mode, lut.size, 0],
      },
      lut_tex: lut.tex,
    });
    vgpuGradeKit.frame(gpu, (f) => {
      f.pass({ target: entry.surface, clear: [0, 0, 0, 0] }, (p) =>
        p.draw(entry.pipe),
      );
    });
    video.style.filter = '';
    entry.canvas.hidden = false;
    entry.active = true;
    arm(entry);
    return true;
  }

  function apply(video, values, fallbackFn) {
    if (!(video instanceof HTMLVideoElement)) {
      fallbackFn?.();
      return false;
    }
    const entry = getEntry(video);
    entry.values = values ? { ...DEFAULTS, ...values } : null;
    entry.fallback = fallbackFn || null;
    if (!needsGpu(entry.values)) {
      hideEntry(entry);
      fallbackFn?.();
      return false;
    }
    if (gpu) {
      if (!render(entry)) {
        fallbackFn?.();
        return false;
      }
      return true;
    }
    fallbackFn?.();
    if (!failed) {
      ensureInit().then((ok) => {
        if (ok && entries.get(video) === entry && needsGpu(entry.values)) {
          render(entry);
        }
      });
    }
    return false;
  }

  function setFilmic(mode) {
    if (!Object.hasOwn(FILMIC_MODES, mode)) {
      throw Error('Choose off, hable, or pbr-neutral.');
    }
    filmicMode = mode;
    for (const entry of entries.values()) {
      if (!needsGpu(entry.values)) {
        hideEntry(entry);
        entry.fallback?.();
      } else if (gpu) {
        render(entry);
      } else {
        entry.fallback?.();
        ensureInit().then((ok) => {
          if (ok && entries.has(entry.video) && needsGpu(entry.values)) {
            render(entry);
          }
        });
      }
    }
    return filmicMode;
  }

  async function setCustomLut(name, cubeText) {
    const parsed = parseCubeLut(cubeText);
    const ok = await ensureInit();
    if (!ok) return false;
    uploadLut(name, parsed.data, parsed.size);
    for (const entry of entries.values()) {
      if (entry.active && entry.values?.look === name) render(entry);
    }
    return true;
  }

  function registerLookGain(name, gain) {
    if (!name || !Array.isArray(gain) || gain.length !== 3) return;
    const clamped = gain.map((v) => (Number.isFinite(Number(v)) ? Math.max(0.25, Math.min(2, Number(v))) : 1));
    LOOK_GAINS[name] = clamped;
    if (gpu) {
      uploadLut(name, makeLookData(clamped, LUT_SIZE), LUT_SIZE);
      for (const entry of entries.values()) {
        if (entry.active && entry.values?.look === name) render(entry);
      }
    }
  }

  function status() {
    return {
      backend: gpu ? 'webgpu' : failed ? 'svg-fallback' : 'initializing',
      filmic: filmicMode,
      luts: Object.keys(lutTextures),
      activeCount: [...entries.values()].filter((e) => e.active).length,
    };
  }

  function dispose() {
    if (gpu) {
      const old = gpu;
      handleLoss();
      old.dispose();
    } else {
      handleLoss();
    }
  }

  return {
    apply,
    setFilmic,
    filmic: () => filmicMode,
    setCustomLut,
    registerLookGain,
    active: (video) => !!entries.get(video)?.active,
    status,
    ensureInit,
    dispose,
    parseCubeLut,
  };
})();
