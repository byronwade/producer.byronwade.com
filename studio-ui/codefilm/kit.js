// Small pure helpers shared by every shot. Nothing here reads a clock or Math.random.
export const clamp = (x, a = 0, b = 1) => Math.min(b, Math.max(a, x));
export const lerp = (a, b, p) => a + (b - a) * p;
export const seg = (t, a, b) => b > a ? clamp((t - a) / (b - a)) : +(t >= b);
export const smooth = p => p * p * (3 - 2 * p);
export const ease = {
  linear: p => p,
  out: p => 1 - (1 - p) ** 3,
  out5: p => 1 - (1 - p) ** 5,
  in: p => p ** 3,
  io: p => p < .5 ? 4 * p ** 3 : 1 - (2 - 2 * p) ** 3 / 2,
  io5: p => p < .5 ? 16 * p ** 5 : 1 - (2 - 2 * p) ** 5 / 2,
  sine: p => .5 - Math.cos(Math.PI * p) / 2,
  // Lands a little past the mark and comes back once.
  back: p => 1 + 2.2 * (p - 1) ** 3 + 1.2 * (p - 1) ** 2,
};
/** A damped spring from 0 to 1, in closed form so any moment can be asked for. */
export function spring(t, damping = .5, speed = 14) {
  if (t <= 0) return 0;
  const w = speed * Math.sqrt(1 - damping * damping);
  const left = Math.exp(-damping * speed * t);
  if (left < 2e-4) return 1; // Come to a full stop, so type at rest is drawn exactly in place.
  return 1 - left * (Math.cos(w * t) + damping * speed / w * Math.sin(w * t));
}

export function random(seed) {
  let a = seed >>> 0;
  return () => {
    a = a + 0x6D2B79F5 | 0;
    let t = Math.imul(a ^ a >>> 15, 1 | a);
    t = t + Math.imul(t ^ t >>> 7, 61 | t) ^ t;
    return ((t ^ t >>> 14) >>> 0) / 4294967296;
  };
}
const hash = (x, y, s) => {
  let h = Math.imul(x, 374761393) ^ Math.imul(y, 668265263) ^ Math.imul(s, 2147483647);
  h = Math.imul(h ^ h >>> 13, 1274126177);
  return ((h ^ h >>> 16) >>> 0) / 4294967296;
};
/** Smooth noise from 0 to 1. */
export function noise(x, y = 0, s = 1) {
  const a = Math.floor(x), b = Math.floor(y), u = smooth(x - a), v = smooth(y - b);
  return lerp(lerp(hash(a, b, s), hash(a + 1, b, s), u), lerp(hash(a, b + 1, s), hash(a + 1, b + 1, s), u), v);
}
export function fbm(x, y = 0, s = 1, octaves = 4) {
  let sum = 0, gain = .5, total = 0;
  for (let i = 0; i < octaves; i++) {
    sum += gain * noise(x, y, s + i * 17);
    total += gain;
    gain *= .5; x *= 2.03; y *= 2.03;
  }
  return sum / total;
}

export const rgb = hex => [1, 3, 5].map(i => parseInt(hex.slice(i, i + 2), 16));
export const hex = c => '#' + c.map(v => Math.round(clamp(v, 0, 255)).toString(16).padStart(2, '0')).join('');
export const mix = (a, b, p) => { const x = rgb(a), y = rgb(b); return hex(x.map((v, i) => lerp(v, y[i], p))); };
export const fade = (color, alpha) => `rgba(${rgb(color).join(',')},${clamp(alpha)})`;
const linear = v => (v /= 255) <= .04045 ? v / 12.92 : ((v + .055) / 1.055) ** 2.4;
export const light = c => { const [r, g, b] = (Array.isArray(c) ? c : rgb(c)).map(linear); return .2126 * r + .7152 * g + .0722 * b; };
export const contrast = (a, b) => { const x = light(a), y = light(b); return (Math.max(x, y) + .05) / (Math.min(x, y) + .05); };

export function board(w, h) {
  const canvas = new OffscreenCanvas(Math.max(1, Math.round(w)), Math.max(1, Math.round(h)));
  // Drawn by the processor: exact from run to run, and quick to read back.
  return { canvas, g: canvas.getContext('2d', { willReadFrequently: true }) };
}
export function rounded(g, x, y, w, h, r) {
  g.beginPath();
  g.roundRect(x, y, w, h, Math.max(0, Math.min(r, w / 2, h / 2)));
}
/** The part of a line of points drawn after `p` of its length. */
export function trace(g, points, p) {
  let total = 0;
  const parts = points.slice(1).map((b, i) => { const d = Math.hypot(b[0] - points[i][0], b[1] - points[i][1]); total += d; return d; });
  let left = total * clamp(p), tip = points[0];
  g.beginPath();
  g.moveTo(...points[0]);
  for (let i = 0; i < parts.length && left > 0; i++) {
    const k = Math.min(1, left / (parts[i] || 1));
    tip = [lerp(points[i][0], points[i + 1][0], k), lerp(points[i][1], points[i + 1][1], k)];
    g.lineTo(...tip);
    left -= parts[i];
  }
  return tip;
}
/** A smooth curve through points, as many short steps. */
export function curve(points, steps = 24) {
  const out = [], at = i => points[clamp(i, 0, points.length - 1)];
  for (let i = 0; i < points.length - 1; i++) for (let k = 0; k < steps; k++) {
    const t = k / steps, [a, b, c, d] = [at(i - 1), at(i), at(i + 1), at(i + 2)];
    out.push([0, 1].map(j => .5 * (2 * b[j] + (c[j] - a[j]) * t + (2 * a[j] - 5 * b[j] + 4 * c[j] - d[j]) * t * t + (3 * b[j] - a[j] - 3 * c[j] + d[j]) * t ** 3)));
  }
  out.push(points.at(-1));
  return out;
}
