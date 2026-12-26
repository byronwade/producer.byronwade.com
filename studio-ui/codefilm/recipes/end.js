// The last card. Everything has arrived well before the end, so it can be read.
import { ease, seg, spring } from '../kit.js';

export default function end(s, g) {
  const { name, line, small } = s.set, { text, safe, u, W, H, portrait } = s;
  const at = s.hit('name'), then = s.hit('line', .6), last = s.hit('small', 1.2), color = s.pop('accent', 'second', 'third');
  const second = line && text.block(g, line, safe.w, { size: (portrait ? 74 : 58) * u, weight: 560 }, { rows: portrait ? 4 : 2 }), print = small && text.block(g, small, safe.w, { size: 30 * u * s.fine, weight: 500 }, { rows: 3 });
  const below = second ? 104 * u + (second.lines.length - 1) * second.size * 1.18 + second.size * .3 : 14 * u, floor = safe.b - (print ? print.lines.length * print.size * 1.3 + 36 * u : 0);
  let o, lines, size, step, y, bar;
  // The name gives way until everything under it has its own room.
  for (const share of [.5, .42, .35, .28, .22]) {
    o = text.block(g, name, safe.w, { size: 620 * u, weight: 860 }, { rows: 3, high: H * share, lead: .94 });
    ({ lines, size } = o);
    step = size * .94;
    // The last row of the name stands at y. The bar goes below whatever hangs under it.
    const drop = Math.max(size * .13, text.measure(g, lines.at(-1), o).down + size * .06);
    y = Math.min(H * (portrait ? .47 : .56) + (lines.length - 1) * step * .5, floor - below - drop);
    bar = y + drop;
    if (y - (lines.length - 1) * step - size * .8 >= safe.y) break;
  }
  return (g, t) => s.seen(g, t, 1, () => {
    lines.forEach((l, row) => text.letters(g, l, { ...o, x: safe.x - size * .03, y: y + (row + 1 - lines.length) * step, room: safe.w + size * .06, color: s.ink, roof: row > 0 }, i => {
      const k = t - at - row * .09 - i * .035;
      return { shown: k <= -.001 ? 0 : 1, dy: (spring(k, .66, 18) - 1) * size * (row ? .8 : .4) };
    }));
    // One bar, drawn along the foot of the name.
    g.fillStyle = color;
    g.fillRect(safe.x, bar, safe.w * ease.io(seg(t, at + .15, then + .2)), 14 * u);
    if (line) second.lines.forEach((l, i) => text.line(g, l, { ...second, x: safe.x, room: safe.w, y: bar + 104 * u + i * second.size * 1.18, color: s.ink, shown: ease.out5(seg(t, then + i * .08, then + .45 + i * .08)) }));
    if (small) print.lines.forEach((l, i) => text.line(g, l, { ...print, x: safe.x + 2 * u, room: safe.w - 4 * u, y: safe.b - (print.lines.length - 1 - i) * print.size * 1.3, color: s.ink, shown: ease.out5(seg(t, last, last + .4)), role: 'small' }));
  });
}
