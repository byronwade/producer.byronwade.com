// Values as bars that start at zero, or as a line. The one that matters is in color and carries its number.
import { clamp, ease, lerp, mix, seg, spring, trace } from '../kit.js';

/** A number as it was given. A long one is shortened only when nothing is lost by it. */
export function figure(v) {
  const [digits, tiny] = String(v).split('e-');
  if (tiny) return '0.' + '0'.repeat(tiny - 1) + digits.replace('.', '');
  for (const [size, name] of [[1e9, 'B'], [1e6, 'M']]) if (v >= size && +(v / size).toFixed(2) * size === v) return +(v / size).toFixed(2) + name;
  const [whole, part] = digits.split('.');
  return whole.replace(/\B(?=(\d{3})+$)/g, ',') + (part ? '.' + part : '');
}

export default function chart(s, g) {
  const { kind, values, unit, mark, caption, source } = s.set, { text, safe, u, W, H, portrait } = s;
  const n = values.length, most = Math.max(...values.map(v => v.value)), best = mark ? mark - 1 : values.findIndex(v => v.value === most);
  const accent = s.pop('accent', 'second', 'paper'), plain = mix(s.ground, s.ink, .3), at = s.hits('bar'), point = s.hit('mark', 1);
  const o = caption ? text.block(g, caption, safe.w * (portrait ? 1 : .8), { size: (portrait ? 104 : 108) * u, weight: 780 }, { rows: 3 }) : { lines: [], size: 108 * u }, { lines } = o;
  const gap = safe.w / n * (n > 8 ? .16 : .12), wide = (safe.w + gap) / n - gap, x = i => safe.x + i * (wide + gap);
  // Labels too long to be read side by side are turned to run up to their bars.
  const names = values.map(v => v.label), first = { size: 38 * u, weight: 560 }, level = text.fit(g, names, wide + gap * .2, first), turned = level < 25 * u;
  const label = { ...first, size: turned ? Math.min(34 * u, (wide + gap) * .8) : level }, deep = turned ? Math.max(...names.map(l => text.width(g, l, label))) + 24 * u : 52 * u;
  const from = text.block(g, source, safe.w, { size: 28 * u * s.fine, weight: 500 }, { rows: 3 }), step = from.size * 1.3, last = safe.b + 12 * u;
  const head = safe.y + o.size * .76, foot = last - (from.lines.length - 1) * step - from.size - deep - (turned ? 12 : 20) * u, room = foot - (head + (lines.length - .4) * o.size) - 190 * u, scale = Math.min(room, H * (portrait ? .5 : .56)) / most;
  const full = `${figure(values[best].value)}${unit && ' ' + unit}`, loud = { size: 120 * u, weight: 820 }, big = { ...loud, size: text.fit(g, full, safe.w, loud) };
  return (g, t) => s.seen(g, t, .5, () => {
    lines.forEach((l, i) => text.line(g, l, { ...o, x: safe.x, y: head + i * o.size, color: s.ink, shown: ease.out5(seg(t, i * .08 - .05, i * .08 + .4)) }));
    const known = ease.out(seg(t, point - .05, point + .25)), grown = i => clamp(spring(t - (at[i] ?? 0), .72, 13), 0, 1.04);
    if (kind === 'bars') values.forEach((v, i) => {
      g.fillStyle = i === best ? mix(plain, accent, known) : plain;
      const h = v.value * scale * grown(i);
      g.fillRect(x(i), foot - h, wide, h);
    });
    else {
      const points = values.map((v, i) => [x(i) + wide / 2, foot - v.value * scale]);
      g.lineWidth = 13 * u; g.lineJoin = g.lineCap = 'round'; g.strokeStyle = s.ink;
      const tip = trace(g, points, ease.sine(seg(t, at[0] ?? 0, (at.at(-1) ?? 1) + .3)));
      g.stroke();
      g.fillStyle = accent; g.beginPath(); g.arc(...(known > 0 ? points[best] : tip), lerp(15, 30, known) * u, 0, 7); g.fill();
    }
    g.fillStyle = s.ink;
    g.fillRect(safe.x, foot, safe.w, 5 * u);
    values.forEach((v, i) => {
      const o = { ...label, color: s.ink, shown: ease.out5(seg(t, (at[i] ?? 0) - .1, (at[i] ?? 0) + .3)), role: 'small' }, middle = x(i) + wide / 2;
      if (!turned) return text.line(g, v.label, { ...o, x: middle, align: 'center', y: foot + 52 * u });
      g.save();
      g.translate(middle + label.size * .36, foot + 20 * u);
      g.rotate(-Math.PI / 2);
      text.line(g, v.label, { ...o, x: 0, align: 'right', y: 0 });
      g.restore();
    });
    // The number sits right on the mark it belongs to, and never leaves the frame.
    const w = text.width(g, full, big), cx = clamp(x(best) + wide / 2, safe.x + w / 2, safe.r - w / 2);
    text.line(g, full, { ...big, x: cx, align: 'center', y: foot - values[best].value * scale - (kind === 'bars' ? 34 : 62) * u, color: accent, shown: ease.out5(seg(t, point, point + .4)) });
    from.lines.forEach((l, i) => text.line(g, l, { ...from, x: safe.x, room: safe.w, y: last - (from.lines.length - 1 - i) * step, color: s.ink, shown: ease.out5(seg(t, .1, .5)), role: 'small' }));
  });
}
