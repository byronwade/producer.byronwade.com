// A scene cut from sheets of colored paper. Each sheet slides up into place and casts a shadow on the one behind.
import { board, clamp, ease, fbm, lerp, light, mix, random, seg, spring } from '../kit.js';
import { heading } from './map.js';

export default function paper(s, page) {
  const { scene, caption } = s.set, { W, H, u, c } = s, next = s.random(), at = s.hits('layer');
  const M = Math.round(Math.max(120 * u, (s.reach(1.35) + .035) * W)), w = W + M * 2, h = H + M * 2, short = Math.min(W, H);
  // Sheets run from a pale far tone to the darkest near one, so distance reads at a glance.
  const dark = light(s.ground) < .2, sky = s.ground, far = mix(c.third, sky, .5), tones = [far, c.third, mix(c.third, c.ink, .42), mix(c.ink, c.third, .2), dark ? mix(c.ink, c.third, .1) : c.ink];

  /** One sheet: its outline is cut, given fibers, a pale cut edge and a soft shadow. */
  const sheet = (color, cut, height = 1) => {
    const page = board(w, h), out = board(w, h), g = page.g, grain = random(s.seed + color.charCodeAt(2) * 31 + height * 97);
    g.translate(M, M);
    g.fillStyle = color;
    cut(g);
    g.setTransform(1, 0, 0, 1, 0, 0);
    g.globalCompositeOperation = 'source-atop';
    for (let i = 0; i < 2600; i++) {
      const x = grain() * w, y = grain() * h, a = grain() * 6.3, l = (6 + grain() * 22) * u;
      g.strokeStyle = grain() > .5 ? 'rgba(255,255,255,.055)' : 'rgba(0,0,0,.05)';
      g.lineWidth = (.6 + grain()) * u;
      g.beginPath(); g.moveTo(x, y); g.quadraticCurveTo(x + Math.cos(a) * l, y + Math.sin(a) * l, x + Math.cos(a + .7) * l * 1.6, y + Math.sin(a + .7) * l * 1.6); g.stroke();
    }
    const o = out.g;
    o.shadowColor = 'rgba(12,20,18,.42)'; o.shadowBlur = 30 * u * height; o.shadowOffsetY = -5 * u * height; o.shadowOffsetX = 9 * u * height;
    o.drawImage(page.canvas, 0, 0);
    o.shadowColor = 'transparent';
    // The thickness of the sheet catches the light along its upper edge.
    const edge = board(w, h);
    edge.g.drawImage(page.canvas, 0, 0);
    edge.g.globalCompositeOperation = 'source-in'; edge.g.fillStyle = mix(color, '#ffffff', .5); edge.g.fillRect(0, 0, w, h);
    edge.g.globalCompositeOperation = 'destination-out'; edge.g.drawImage(page.canvas, 1.2 * u, 3.2 * u);
    o.drawImage(edge.canvas, 0, 0);
    return out.canvas;
  };
  const ridge = (base, tall, rough, seed, sharp = 0) => x => {
    const n = fbm(x / short * rough + seed, seed * 3, s.seed % 997 + seed, sharp ? 3 : 2);
    return H * base - (sharp ? Math.abs(n - .5) * 2.4 : n) * short * tall;
  };
  const land = line => g => {
    g.beginPath(); g.moveTo(-M, H + M);
    for (let x = -M; x <= W + M; x += 7 * u) g.lineTo(x, line(x));
    g.lineTo(W + M, H + M); g.closePath(); g.fill();
  };
  const waves = (base, size, shift) => g => {
    g.beginPath(); g.moveTo(-M, H + M); g.lineTo(-M, base);
    for (let x = -M - shift; x < W + M; x += size) g.arc(x + size / 2, base, size / 2, Math.PI, 0, true);
    g.lineTo(W + M, H + M); g.closePath(); g.fill();
  };
  const block = (g, x, y, a, b) => g.fillRect(x, y - b, a, b + H);
  const sunAt = [W * lerp(.6, .74, next()), H * .36], sunSize = short * .19;
  const sun = { art: sheet([c.accent, c.second].find(v => v !== s.ground), g => { g.beginPath(); g.arc(...sunAt, sunSize, 0, 7); g.fill(); }, .8), depth: .25, from: .5 };

  let layers;
  if (scene === 'coast') {
    const hill = ridge(.62, .34, 1.5, 3), cape = x => H * .74 - short * .3 * Math.exp(-(((x - W * .2) / (W * .2)) ** 2)) + (fbm(x / short * 5, 2, 5, 2) - .5) * short * .03, lx = W * .2, ly = cape(lx) + 6 * u, k = short / 1080;
    layers = [sun, { art: sheet(tones[0], land(hill)), depth: .45 },
      { art: sheet(tones[2], g => {
        land(cape)(g);
        // The lighthouse belongs to the same sheet as the ground it stands on.
        g.beginPath(); g.moveTo(lx - 34 * k, ly); g.lineTo(lx - 23 * k, ly - 210 * k); g.lineTo(lx + 23 * k, ly - 210 * k); g.lineTo(lx + 34 * k, ly); g.fill();
        g.fillRect(lx - 35 * k, ly - 224 * k, 70 * k, 15 * k); g.fillRect(lx - 17 * k, ly - 262 * k, 34 * k, 40 * k);
        g.beginPath(); g.moveTo(lx - 27 * k, ly - 260 * k); g.lineTo(lx, ly - 292 * k); g.lineTo(lx + 27 * k, ly - 260 * k); g.fill();
        g.globalCompositeOperation = 'destination-out'; g.fillRect(lx - 9 * k, ly - 254 * k, 18 * k, 24 * k);
        for (const y of [60, 118, 168]) g.fillRect(lx - 40 * k, ly - y * k - 18 * k, 80 * k, 15 * k);
        g.globalCompositeOperation = 'source-over';
      }), depth: .7, base: true },
      { art: sheet(c.second === s.ground ? c.paper : c.second, g => {
        const x = W * .66, y = H * .775, b = short * .15;
        g.beginPath(); g.moveTo(x - b, y); g.lineTo(x + b * 1.05, y); g.quadraticCurveTo(x + b * .8, y + b * .42, x + b * .5, y + b * .42); g.lineTo(x - b * .6, y + b * .42); g.closePath(); g.fill();
        g.fillRect(x - 3 * u, y - b * 1.5, 7 * u, b * 1.55);
        g.beginPath(); g.moveTo(x + 12 * u, y - b * 1.46); g.quadraticCurveTo(x + b * .95, y - b * .7, x + b * .86, y - b * .12); g.lineTo(x + 12 * u, y - b * .12); g.fill();
        g.beginPath(); g.moveTo(x - 12 * u, y - b * 1.2); g.lineTo(x - 12 * u, y - b * .12); g.lineTo(x - b * .72, y - b * .12); g.fill();
      }, .8), depth: .9, rock: [W * .66, H * .8] },
      { art: sheet(tones[1], waves(H * .8, short * .13, 0)), depth: 1, sway: 1 }, { art: sheet(tones[3], waves(H * .885, short * .17, short * .09)), depth: 1.3, sway: -1 }];
  } else if (scene === 'mountain') {
    const front = ridge(.98, .2, 2.2, 8), tree = (g, x, y, a) => { for (const [k, f] of [[0, 1], [.32, .78], [.62, .55]]) { g.beginPath(); g.moveTo(x - a * .32 * f, y - a * k); g.lineTo(x, y - a * (k + .5)); g.lineTo(x + a * .32 * f, y - a * k); g.fill(); } g.fillRect(x - a * .035, y - 4, a * .07, a * .16); };
    layers = [sun, { art: sheet(tones[0], land(ridge(.7, .62, 1.7, 2, 1))), depth: .4 }, { art: sheet(tones[1], land(ridge(.8, .5, 2.1, 5, 1))), depth: .65 }, { art: sheet(tones[2], land(ridge(.92, .36, 1.6, 7))), depth: .95 },
      { art: sheet(tones[4], g => { land(front)(g); const place = random(s.seed + 5); for (let x = -M; x < W + M; x += short * (.05 + place() * .09)) if (Math.abs(x - W * .55) > W * .16) tree(g, x, front(x) + 12 * u, short * (.14 + place() * .17)); }), depth: 1.35 }];
  } else {
    const row = (base, tall, least, seed) => g => { const r = random(s.seed + seed); for (let x = -M; x < W + M;) { const a = short * (.07 + r() * .11), b = short * (least + r() * tall); block(g, x, H * base, a + 1, b); if (r() > .6) block(g, x + a * .42, H * base - b + 2, a * .12, short * .06); x += a; } };
    const lit = (base, seed, size) => g => { const r = random(s.seed + seed); g.globalCompositeOperation = 'destination-out'; for (let y = H * base - short * .16; y < H; y += size * 2.4) for (let x = -M; x < W + M; x += size * 2) if (r() > .62) g.fillRect(x, y, size, size * 1.4); g.globalCompositeOperation = 'source-over'; };
    layers = [sun, { art: sheet(tones[0], row(.7, .34, .1, 1)), depth: .4 }, { art: sheet(tones[1], row(.82, .34, .12, 2)), depth: .65 }, { art: sheet(c.second === s.ground ? c.paper : c.second, g => g.fillRect(-M, H * .72, w, H)), depth: .95, base: true }, { art: sheet(tones[3], g => { row(.96, .28, .16, 3)(g); lit(.96, 9, short * .017)(g); }), depth: .96 }];
  }
  const head = caption && heading(s, page, caption);
  return (g, t) => {
    layers.forEach((l, i) => {
      const since = t - (at[Math.min(i, at.length - 1)] ?? 0), up = i === 0 ? spring(t + .1, .75, 9) : spring(since + .06, .74, 11);
      if (up === 0) return;
      const pan = lerp(-.5, .5, ease.sine(clamp(t / s.seconds))) * W * .035;
      s.seen(g, t, l.depth, () => {
        g.translate((1 - l.depth) * pan + (l.sway ?? 0) * Math.sin(t * 1.9) * 12 * u, (1 - up) * H * (l.from ?? .62));
        if (l.rock) { g.translate(...l.rock); g.rotate(Math.sin(t * 1.9 + .6) * .035); g.translate(-l.rock[0], -l.rock[1]); }
        g.drawImage(l.art, -M, -M);
      });
    });
    if (head) head.draw(g, t, s.hit('caption', .8));
  };
}
