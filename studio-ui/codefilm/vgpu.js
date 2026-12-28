// Optional WebGPU (vgpu) renderer for Codefilm shader shots and filmic finishing passes.
// Returns null cleanly when WebGPU is unavailable (such as SwiftShader processor mode).
import { SHADERS, effect, frame, init, sampler, surface, texture } from './vgpu-codefilm.min.js';

let lastDevice = null;
export function shaderDevice() {
  return lastDevice;
}

function labelOf(info) {
  if (!info) return 'WebGPU (vgpu)';
  const parts = [info.description, info.vendor, info.architecture].filter(Boolean);
  return parts.length ? `WebGPU (vgpu) · ${[...new Set(parts)].join(' ')}` : 'WebGPU (vgpu)';
}

export async function initCodefilmGpu(W, H) {
  if (!navigator.gpu) return null;
  let adapter;
  try {
    adapter = await navigator.gpu.requestAdapter({ powerPreference: 'high-performance' });
  } catch {
    return null;
  }
  if (!adapter) return null;

  let gpu;
  try {
    gpu = await init({ powerPreference: 'high-performance' });
  } catch {
    return null;
  }

  const label = labelOf(adapter.info);
  const canvas = new OffscreenCanvas(W, H);
  const canvasSurface = surface(gpu, canvas, {
    dpr: 1,
    autoResize: false,
    alphaMode: 'premultiplied',
  });
  const inputTex = texture(gpu, {
    kind: '2d',
    size: [W, H],
    format: 'rgba8unorm',
    usage: ['copy_dst', 'render_attachment', 'texture_binding'],
  });
  const inputSampler = sampler(gpu, {
    minFilter: 'linear',
    magFilter: 'linear',
    addressModeU: 'clamp-to-edge',
    addressModeV: 'clamp-to-edge',
  });
  const shaderEffect = effect(gpu, SHADERS.shader, { label: 'codefilm-shader' });
  const finishEffect = effect(gpu, SHADERS.finish, {
    label: 'codefilm-finish',
    set: {
      u: {
        res_mode_seed: [W, H, 1, 1],
        params: [0.18, 0.018, 0.65, 0],
      },
      frame_tex: inputTex,
      frame_sampler: inputSampler,
    },
  });

  try {
    await Promise.all([
      shaderEffect.compile(canvasSurface),
      finishEffect.compile(canvasSurface),
    ]);
  } catch {
    gpu.dispose();
    return null;
  }

  let disposed = false;
  return {
    canvas,
    deviceName: () => label,
    renderShader(params, destCtx) {
      if (disposed) return;
      shaderEffect.set({
        u: {
          res_time_seed: [W, H, params.time, params.seed],
          style_params: [params.styleIndex, params.energy, params.scale, 0],
          cam: [params.cam.x, params.cam.y, params.cam.zoom, params.cam.turn],
          ground: params.ground,
          ink: params.ink,
          accent: params.accent,
          second: params.second,
          third: params.third,
        },
      });
      frame(gpu, (f) => {
        f.pass({ target: canvasSurface, clear: [0, 0, 0, 1] }, (p) =>
          p.draw(shaderEffect),
        );
      });
      lastDevice = label;
      destCtx.drawImage(canvas, 0, 0);
    },
    renderFinish(srcCanvas, destCtx, params) {
      if (disposed) return;
      gpu.gpu.queue.copyExternalImageToTexture(
        { source: srcCanvas },
        { texture: inputTex.gpu, premultipliedAlpha: true },
        [W, H],
      );
      finishEffect.set({
        u: {
          res_mode_seed: [W, H, params.modeIndex, params.seed],
          params: [params.vignette, params.grain, params.strength, 0],
        },
      });
      frame(gpu, (f) => {
        f.pass({ target: canvasSurface, clear: [0, 0, 0, 1] }, (p) =>
          p.draw(finishEffect),
        );
      });
      lastDevice = label;
      destCtx.drawImage(canvas, 0, 0);
    },
    dispose() {
      if (disposed) return;
      disposed = true;
      shaderEffect.dispose();
      finishEffect.dispose();
      inputTex.destroy();
      canvasSurface.dispose();
      gpu.dispose();
    },
  };
}
