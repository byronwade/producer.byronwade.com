// A title over one large plain shape.
import { ease, seg, lerp, mix, contrast } from '../kit.js';

export default function title(s, g) {
  const { title: words, line, place } = s.set, { text, safe, u, W, H, portrait } = s;
  const o = { size: (portrait ? 210 : 250) * u, weight: 820 }, next = s.random();
  const small = line && text.block(g, line, safe.w * (portrait ? 1 : .6), { size: 46 * u, weight: 520 }, { rows: portrait ? 4 : 3 }), foot = line ? 42 * u + small.lines.length * 58 * u : 0;
  const { lines, size } = text.block(g, words, safe.w * (portrait ? 1 : .86), o, { rows: portrait ? 5 : 3, high: safe.h - foot, lead: .96 }), tall = lines.length * size * .96;
  const top = { low: safe.b - foot - tall, middle: H / 2 - (tall + foot) / 2, high: safe.y }[place] + size * .78;
  const at = s.hit('title'), later = s.hit('line', .6), kind = Math.floor(next() * 3);
  // The words can cross the shape, so its color has to stand apart from the ground and still carry them.
  const color = ['second', 'third', 'accent'].map(n => s.c[n]).find(v => contrast(v, s.ground) >= 1.25 && contrast(v, s.ink) >= 3.4);
  const fill = color ? mix(s.ground, color, .95) : mix(s.ground, s.ink, .14);
  return (g, t) => {
    const p = ease.out(seg(t, -.2, s.seconds * .8));
    s.seen(g, t, .5, () => {
      g.fillStyle = fill;
      g.beginPath();
      const r = Math.min(W, H) * .52, x = W * (portrait ? .72 : .78), y = place === 'high' ? H * .74 : H * .3;
      if (kind === 0) g.arc(x, y + (1 - p) * r * .5, r, 0, 7);
      else if (kind === 1) g.arc(x, y + r * .5, r * 1.1, Math.PI * lerp(1.6, 1, p), Math.PI * 2);
      else { const w = r * .34; for (let i = 0; i < 4; i++) g.rect(x - r + i * w * 1.5, y - r + (1 - ease.out(seg(t, i * .08 - .1, .9 + i * .08))) * r * 2, w, r * (1.1 + i * .3)); }
      g.fill();
    });
    s.seen(g, t, 1, () => {
      lines.forEach((l, i) => text.line(g, l, { ...o, size, room: safe.w, x: safe.x, y: top + i * size * .96, color: s.ink, shown: ease.out5(seg(t, at + i * .1 - .03, at + i * .1 + .42)) }));
      if (line) small.lines.forEach((l, i) => text.line(g, l, { ...small, room: safe.w - 8 * u, x: safe.x + 4 * u, y: top + (lines.length - 1) * size * .96 + 92 * u + i * 58 * u, color: s.ink, shown: ease.out5(seg(t, later + i * .08, later + i * .08 + .4)) }));
    });
  };
}
