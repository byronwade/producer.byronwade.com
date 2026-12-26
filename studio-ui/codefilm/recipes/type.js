// Words that carry the shot. Each line lands on its own beat.
import { ease, lerp, seg, clamp, spring } from '../kit.js';

export default function type(s, g) {
  const { lines, style, size } = s.set, { text, safe, u, W, H } = s, at = s.hits('line');
  const strong = s.pop('accent', 'second', 'third');
  const big = { size: 1000 * u, weight: 800 };
  const scale = { small: .5, medium: .74, large: 1 }[size];

  if (style === 'swap') {
    // One line at a time, each as large as the frame allows.
    return (g, t) => {
      const i = Math.max(0, at.findLastIndex(a => t >= a)), since = t - at[i];
      const o = { ...big, size: Math.min(text.fit(g, lines[i], safe.w * scale, big), safe.h * .8) };
      const p = i ? ease.out5(seg(since, 0, .22)) : 1;
      s.seen(g, t, 1, () => text.line(g, lines[i], { ...o, x: W / 2, y: H / 2 + o.size * .36, align: 'center', color: i % 2 ? strong : s.ink, shown: p }));
    };
  }

  const each = s.portrait && lines.length === 1 && lines[0].includes(' ') ? lines[0].split(' ') : lines;
  const room = safe.h / (each.length * .94 + .1), o = { ...big, room: safe.w, size: Math.min(text.fit(g, each, safe.w * scale, big), room) };
  const block = each.length * o.size * .94, first = (s.portrait ? H * .46 : H / 2) - block / 2 + o.size * .82;

  if (style === 'wave') {
    // A swell of weight runs along the line, the way a sound would.
    return (g, t) => s.seen(g, t, 1, () => each.forEach((line, row) => {
      const from = at[Math.min(row, at.length - 1)];
      text.letters(g, line, { ...o, x: safe.x, y: first + row * o.size * .94, color: s.ink }, (i, n) => {
        const reach = (t - from) * 1.15 - i / n * .7, swell = Math.exp(-(((reach - .32) / .17) ** 2));
        return { weight: Math.round(lerp(210, 860, clamp(swell + smoothTail(reach)))) };
      });
    }));
  }

  return (g, t) => s.seen(g, t, 1, () => each.forEach((line, row) => {
    const from = at[Math.min(row, at.length - 1)], y = first + row * o.size * .94;
    const color = row === each.length - 1 && each.length > 1 ? strong : s.ink;
    if (style === 'drop') {
      text.letters(g, line, { ...o, x: safe.x, y, color, roof: row > 0 }, i => {
        const k = t - from - i * .028;
        return { shown: k <= 0 ? 0 : 1, dy: (spring(k, .62, 19) - 1) * o.size * (row ? .8 : .55) };
      });
    } else text.line(g, line, { ...o, x: safe.x, y, color, shown: ease.out5(seg(t, from - .02, from + .42)) });
  }));
}
/** After the swell has passed, the letters keep most of their weight. */
const smoothTail = r => { const p = seg(r, .25, .75); return p * p * (3 - 2 * p) * .82; };
