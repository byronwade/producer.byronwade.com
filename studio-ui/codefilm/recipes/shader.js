// Procedural WGSL shader shot colored from the film theme.
// Uses vgpu WebGPU in card mode and a deterministic Canvas 2D renderer in processor mode.
import { clamp, fade, fbm, mix, rgb } from '../kit.js';
import { heading } from './map.js';

const STYLES = { aurora: 0, contour: 1, horizon: 2, prism: 3 };
const vec4 = (hex) => {
  const [r, g, b] = rgb(hex);
  return [r / 255, g / 255, b / 255, 1];
};

function drawCpu(s, g, t) {
  const { W, H, c, ground, ink, set, seed } = s;
  const { style, energy, scale } = set;
  const cam = s.camera(t);
  const time = t * (0.45 + 0.55 * energy);
  const sc = Math.max(scale, 0.25);

  g.save();
  g.fillStyle = ground;
  g.fillRect(0, 0, W, H);
  g.translate(W / 2 + cam.x * W * 0.4, H / 2 + cam.y * W * 0.4);
  g.rotate(cam.turn * 0.5);
  g.scale(cam.zoom, cam.zoom);

  const diag = Math.hypot(W, H);
  if (style === 'aurora') {
    const grad = g.createLinearGradient(-W * 0.6, -H * 0.5, W * 0.6, H * 0.5);
    grad.addColorStop(0, ground);
    grad.addColorStop(0.55, mix(ground, c.third, 0.72));
    grad.addColorStop(1, mix(ink, c.third, 0.25));
    g.fillStyle = grad;
    g.fillRect(-diag, -diag, diag * 2, diag * 2);
    const palette = [c.third, c.accent, c.second];
    for (let k = 0; k < 3; k++) {
      g.beginPath();
      const base = (k - 1) * H * 0.22;
      g.moveTo(-diag * 0.7, diag * 0.7);
      for (let i = 0; i <= 36; i++) {
        const px = -diag * 0.6 + (i / 36) * diag * 1.2;
        const n = fbm((px / (W * 0.4)) * sc + k * 2.1 + time * 0.35, k + time * 0.15, (seed % 97) + 1, 3);
        const py = base + (n - 0.5) * H * 0.55 + Math.sin(i * 0.35 + time * (0.8 + k * 0.2)) * H * 0.08;
        g.lineTo(px, py);
      }
      g.lineTo(diag * 0.7, diag * 0.7);
      g.closePath();
      g.fillStyle = fade(palette[k], k === 2 ? 0.55 : 0.78);
      g.fill();
    }
  } else if (style === 'contour') {
    g.fillStyle = ground;
    g.fillRect(-diag, -diag, diag * 2, diag * 2);
    const bands = 6;
    for (let b = 0; b < bands; b++) {
      const f = b / bands;
      g.beginPath();
      const rx = (W * (0.68 - f * 0.09)) / Math.sqrt(sc);
      const ry = (H * (0.56 - f * 0.07)) / Math.sqrt(sc);
      for (let i = 0; i <= 48; i++) {
        const a = (i / 48) * Math.PI * 2;
        const n = fbm(Math.cos(a) * 1.4 + time * 0.16, Math.sin(a) * 1.4 + b * 0.4, (seed % 199) + 3, 3);
        const r = 0.78 + n * 0.44;
        const x = Math.cos(a) * rx * r;
        const y = Math.sin(a) * ry * r;
        if (i === 0) g.moveTo(x, y);
        else g.lineTo(x, y);
      }
      g.closePath();
      g.fillStyle = b % 3 === 2 ? c.accent : b % 3 === 1 ? c.second : mix(ground, c.third, 0.55 + f * 0.3);
      g.fill();
      g.strokeStyle = fade(ink, 0.78);
      g.lineWidth = Math.max(2, H * 0.004);
      g.stroke();
    }
  } else if (style === 'horizon') {
    const sky = g.createLinearGradient(0, -H * 0.6, 0, H * 0.12);
    sky.addColorStop(0, ground);
    sky.addColorStop(0.55, c.third);
    sky.addColorStop(1, c.second);
    g.fillStyle = sky;
    g.fillRect(-diag, -diag, diag * 2, diag + H * 0.12);
    const sx = Math.sin(time * 0.35) * W * 0.08;
    const sy = -H * 0.04;
    const sr = Math.min(W, H) * 0.18;
    const halo = g.createRadialGradient(sx, sy, sr * 0.4, sx, sy, sr * 2.5);
    halo.addColorStop(0, fade(c.accent, 0.85));
    halo.addColorStop(1, fade(c.accent, 0));
    g.fillStyle = halo;
    g.beginPath();
    g.arc(sx, sy, sr * 2.5, 0, Math.PI * 2);
    g.fill();
    g.fillStyle = c.accent;
    g.beginPath();
    g.arc(sx, sy, sr, 0, Math.PI * 2);
    g.fill();
    const sea = g.createLinearGradient(0, H * 0.08, 0, H * 0.6);
    sea.addColorStop(0, mix(c.third, ink, 0.35));
    sea.addColorStop(1, ink);
    g.fillStyle = sea;
    g.fillRect(-diag, H * 0.08, diag * 2, diag);
    for (let i = 0; i < 8; i++) {
      const y = H * (0.12 + i * 0.055);
      const w = W * (0.08 + i * 0.04);
      const off = Math.sin(time * 2.0 + i * 1.3) * W * 0.015;
      g.fillStyle = fade(c.accent, clamp(0.75 - i * 0.07, 0.15, 0.8));
      g.fillRect(sx - w / 2 + off, y, w, Math.max(2, H * 0.008));
    }
  } else {
    g.fillStyle = ink;
    g.fillRect(-diag, -diag, diag * 2, diag * 2);
    const colors = [c.ground, c.third, c.second, c.accent];
    const slices = 7;
    const rot = time * 0.42;
    for (let i = 0; i < slices; i++) {
      const a0 = rot + (i / slices) * Math.PI * 2;
      const a1 = rot + ((i + 1) / slices) * Math.PI * 2;
      g.beginPath();
      g.moveTo(0, 0);
      g.arc(0, 0, diag * 0.85, a0, a1);
      g.closePath();
      g.fillStyle = colors[i % colors.length];
      g.fill();
    }
    for (let r = 1; r <= 4; r++) {
      const rad = Math.min(W, H) * (0.12 + ((r * 0.16 + time * 0.06) % 0.64)) / Math.sqrt(sc);
      g.strokeStyle = fade(ink, 0.72);
      g.lineWidth = Math.max(3, H * 0.012);
      g.beginPath();
      g.arc(0, 0, rad, 0, Math.PI * 2);
      g.stroke();
    }
  }
  g.restore();
}

export default function shader(s, page) {
  const { style, energy, scale, caption, note } = s.set;
  const { c, seed } = s;
  const head = caption && heading(s, page, caption, note, true);

  const groundVec = vec4(s.ground);
  const inkVec = vec4(c.ink);
  const accentVec = vec4(c.accent);
  const secondVec = vec4(c.second);
  const thirdVec = vec4(c.third);
  const styleIndex = STYLES[style] ?? 0;

  return (g, t) => {
    if (s.vgpu) {
      s.vgpu.renderShader(
        {
          time: t,
          seed: seed % 10000,
          styleIndex,
          energy,
          scale,
          cam: s.camera(t),
          ground: groundVec,
          ink: inkVec,
          accent: accentVec,
          second: secondVec,
          third: thirdVec,
        },
        g,
      );
    } else {
      drawCpu(s, g, t);
    }

    if (head) head.draw(g, t, s.hit('caption', 0.45));
  };
}
