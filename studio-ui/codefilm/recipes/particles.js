// Many small marks that move together. Every position is worked out from the time, so nothing is simulated.
import { board, clamp, ease, fbm, lerp, mix, seg } from '../kit.js';

export default function particles(s, g) {
  const { form, count, caption } = s.set, { text, safe, u, W, H, portrait } = s, next = s.random();
  const o = caption && text.block(g, caption, safe.w * (portrait ? 1 : .7), { size: (portrait ? 128 : 132) * u, weight: 780 }, { rows: 3 });
  const cap = (g, t) => {
    if (!caption) return;
    const at = s.hit('caption', .5), { lines } = o;
    lines.forEach((l, i) => text.line(g, l, { ...o, x: safe.x, y: safe.b - (lines.length - 1 - i) * o.size, color: s.ink, shown: ease.out5(seg(t, at + i * .09, at + i * .09 + .45)) }));
  };
  if (form === 'rain') return rain(s, next, cap);
  if (form === 'gather') return gather(s, g, next);

  // A flock is a soft sheet that stretches, folds and turns. Each bird keeps its own place in it.
  const birds = Array.from({ length: count }, () => {
    const a = next() * Math.PI * 2, r = Math.sqrt(next()), z = next() * 2 - 1;
    return { x: Math.cos(a) * r, y: Math.sin(a) * r, z, k: next(), w: 5 + next() * 5 };
  });
  const cx = W * (portrait ? .5 : .56), cy = H * (caption ? (portrait ? .4 : .36) : .5), rx = Math.min(W * .5, H * .56) * (portrait ? .8 : 1), start = next() * 6;
  const place = (b, t) => {
    const p = t * .62 + start, fold = Math.sin(b.x * 2.6 - p * 1.7) * .34 + Math.sin(b.x * 4.4 + b.z * 1.4 + p * 1.1) * .13, squeeze = .52 + .3 * Math.sin(b.x * 1.9 + p * 1.25), turn = Math.sin(p * .8) * .3;
    const x = b.x * (1.15 + .16 * Math.sin(p)) + .16 * b.z * Math.cos(p * 1.3), y = (b.y * squeeze + fold) * .72 + .1 * b.z;
    const wx = (fbm(b.k * 90, t * .8, 3, 2) - .5) * .1, wy = (fbm(b.k * 90 + 40, t * .8, 5, 2) - .5) * .1;
    return [cx + (x * Math.cos(turn) - y * Math.sin(turn) + wx) * rx + (t / s.seconds - .5) * W * .1, cy + (x * Math.sin(turn) + y * Math.cos(turn) + wy) * rx];
  };
  const near = s.ink, far = mix(s.ink, s.ground, .42);
  return (g, t) => {
    s.seen(g, t, 1.2, () => [far, near].forEach((color, layer) => {
      g.beginPath();
      for (const b of birds) if ((b.z > .1) === !!layer) {
        const [x, y] = place(b, t), [ax, ay] = place(b, t + .03), a = Math.atan2(ay - y, ax - x), size = (layer ? 8.5 : 6) * u * (.8 + b.k * .5), beat = Math.sin(t * b.w * 2.4 + b.k * 40) * .5 + .75;
        const cos = Math.cos(a) * size, sin = Math.sin(a) * size;
        // Two wings and a gap: a bird seen from below.
        g.moveTo(x + cos, y + sin);
        g.lineTo(x - cos * .9 - sin * beat * 1.5, y - sin * .9 + cos * beat * 1.5);
        g.lineTo(x - cos * .2, y - sin * .2);
        g.lineTo(x - cos * .9 + sin * beat * 1.5, y - sin * .9 - cos * beat * 1.5);
        g.closePath();
      }
      g.fillStyle = color;
      g.fill();
    }));
    cap(g, t);
  };
}

function gather(s, g, next) {
  const { text, safe, u, W, H } = s, page = board(W, H), { lines, ...o } = text.block(g, s.set.caption, safe.w, { size: 900 * u, weight: 880, color: '#000' }, { rows: 4, high: H * .6 });
  lines.forEach((l, i) => text.line(page.g, l, { ...o, x: W / 2, align: 'center', y: H / 2 + (i - (lines.length - 1) / 2) * o.size + o.size * .36, role: 'art' }));
  const ink = page.g.getImageData(0, 0, W, H).data, inside = [];
  for (let y = 0; y < H; y += 3) for (let x = 0; x < W; x += 3) if (ink[(y * W + x) * 4 + 3] > 128) inside.push([x, y]);
  const step = Math.sqrt(inside.length * 9 / s.set.count), accent = s.pop('accent', 'second');
  const dots = Array.from({ length: s.set.count }, () => {
    const to = inside[Math.floor(next() * inside.length)] ?? [W / 2, H / 2], a = next() * 6.283, r = .5 + next() * .7;
    return { to, from: [W / 2 + Math.cos(a) * r * W * .75, H / 2 + Math.sin(a) * r * H * .75], k: next(), bend: (next() - .5) * 1.6, hot: next() < .09 };
  });
  return (g, t) => s.seen(g, t, 1, () => [false, true].forEach(hot => {
    g.beginPath();
    for (const d of dots) if (d.hot === hot) {
      const p = ease.io(seg(t, d.k * .3 + d.to[0] / W * .3, s.seconds * .42 + d.k * .3 + d.to[0] / W * .3)), side = Math.sin(p * Math.PI) * d.bend * .3;
      const x = lerp(d.from[0], d.to[0], p) + (d.to[1] - d.from[1]) * side, y = lerp(d.from[1], d.to[1], p) - (d.to[0] - d.from[0]) * side, r = clamp(step * (.36 + d.k * .3), 2.4 * u, 11 * u);
      g.moveTo(x + r, y); g.arc(x, y, r, 0, 6.3);
    }
    g.fillStyle = hot ? accent : s.ink;
    g.fill();
  }));
}

function rain(s, next, cap) {
  const { u, W, H } = s, drops = Array.from({ length: s.set.count }, () => ({ x: next() * 1.3 - .15, k: next(), z: next(), v: .8 + next() * .5 }));
  const near = s.ink, far = mix(s.ink, s.ground, .55);
  return (g, t) => {
    s.seen(g, t, 1, () => [far, near].forEach((color, layer) => {
      g.beginPath();
      for (const d of drops) if ((d.z > .7) === !!layer) {
        const long = (layer ? 74 : 40) * u, p = (d.k + t * d.v * (layer ? 1.5 : 1)) % 1, ground = H * (.62 + d.z * .4), y = p * (ground + long * 2) - long, x = d.x * W - y * .16;
        if (y < ground) { g.moveTo(x, y); g.lineTo(x + long * .16, y - long); } else { const r = (y - ground) / long * 20 * u; g.moveTo(x + r, ground); g.ellipse(x, ground, r, r * .3, 0, 0, 6.3); }
      }
      g.strokeStyle = color; g.lineWidth = (layer ? 3.4 : 2) * u; g.lineCap = 'round';
      g.stroke();
    }));
    cap(g, t);
  };
}
