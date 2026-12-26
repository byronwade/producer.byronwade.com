// Measures the words in a film: size, place, time on screen, and contrast from the finished pixels.
import { contrast, rgb } from './kit.js';

const area = c => Math.abs(c.reduce((sum, [x, y], i) => { const [a, b] = c[(i + 1) % c.length]; return sum + x * b - a * y; }, 0)) / 2;
/** The part of one four-sided shape that lies inside another. */
function shared(shape, inside) {
  const way = Math.sign(inside.reduce((sum, [x, y], i) => { const [a, b] = inside[(i + 1) % 4]; return sum + x * b - a * y; }, 0));
  let out = shape;
  inside.forEach(([x, y], i) => {
    const [a, b] = inside[(i + 1) % 4], side = p => way * ((a - x) * (p[1] - y) - (b - y) * (p[0] - x));
    out = out.flatMap((p, k) => {
      const q = out[(k + 1) % out.length], d = side(p), e = side(q), mid = () => [p[0] + (q[0] - p[0]) * d / (d - e), p[1] + (q[1] - p[1]) * d / (d - e)];
      return d >= 0 ? (e >= 0 ? [q] : [mid()]) : e >= 0 ? [mid(), q] : [];
    });
  });
  return out.length > 2 ? area(out) : 0;
}

export function inspect(film) {
  const { width: W, height: H, fps } = film, found = new Map(), short = Math.min(W, H);
  const shotAt = n => film.shots.findLast(s => n >= s.start) ?? film.shots[0];
  const entry = (n, item) => {
    const shot = shotAt(n).id, key = shot + (item.object ? '\0' : '\n') + item.text;
    if (!found.has(key)) found.set(key, { shot, text: item.text, small: item.small, object: !!item.object, frames: 0, hidden: 0, clear: 0, cut: 0, cap: 0, contrast: null, covered: false });
    return found.get(key);
  };
  return {
    frame(n, items) {
      const seen = items.filter(i => i.alpha >= .5 && i.shown >= .5);
      for (const [k, i] of seen.entries()) {
        // A label turned out of sight is not there to be read, so it cannot be cut off either.
        if (i.object && (i.x1 < 0 || i.y1 < 0 || i.x0 > W || i.y0 > H)) continue;
        const e = entry(n, i), out = i.x0 < -1 || i.y0 < -1 || i.x1 > W + 1 || i.y1 > H + 1;
        e.frames++;
        e.cap = Math.max(e.cap, i.cap / short);
        if (out) e.cut++;
        // Later words are drawn on top, on their own strip if they have one.
        const under = seen.slice(k + 1).some(o => shared(i.core, o.over) > .1 * Math.min(area(i.core), area(o.core)));
        if (under) e.hidden++;
        else if (!out && i.alpha > .9 && i.shown > .93) e.clear++;
      }
    },
    /** Draw the frame again without words. What changed is the type, and what is there now is behind it. */
    words(n, made, full) {
      const items = made.draw(n, false).filter(i => !i.object && i.alpha > .95 && i.shown > .99);
      const bare = made.g.getImageData(0, 0, W, H).data;
      for (const i of items) {
        const x0 = Math.max(0, Math.floor(i.x0)), x1 = Math.min(W, Math.ceil(i.x1)), y0 = Math.max(0, Math.floor(i.y0)), y1 = Math.min(H, Math.ceil(i.y1));
        const area = (x1 - x0) * (y1 - y0), far = [];
        let most = 0;
        for (let y = y0; y < y1; y++) for (let x = x0; x < x1; x++) {
          const p = (y * W + x) * 4, d = Math.abs(full[p] - bare[p]) + Math.abs(full[p + 1] - bare[p + 1]) + Math.abs(full[p + 2] - bare[p + 2]);
          if (d > 24) far.push(p, d);
          if (d > most) most = d;
        }
        const e = entry(n, i), ink = [0, 0, 0];
        let count = 0;
        for (let k = 0; k < far.length; k += 2) if (far[k + 1] > most * .8) {
          for (let c = 0; c < 3; c++) ink[c] += full[far[k] + c];
          count++;
        }
        if (area < 1) continue;
        if (far.length / 2 / area < .03) { e.covered = true; e.contrast = Math.min(e.contrast ?? 21, 1); continue; }
        // Judge the words by their hardest part to read, not by the average behind them.
        // Type a few pixels tall is all soft edge and never shows its full color, so there the color it was given is used.
        const color = i.cap < 14 && i.color?.[0] === '#' ? rgb(i.color) : ink.map(v => v / count), parts = Math.max(1, Math.min(10, Math.round((x1 - x0) / (y1 - y0) * 1.5)));
        let value = 21;
        for (let k = 0; k < parts; k++) {
          const a = Math.floor(x0 + (x1 - x0) * k / parts), b = Math.floor(x0 + (x1 - x0) * (k + 1) / parts), sum = [0, 0, 0], same = [0, 0, 0];
          let seen = 0, lost = 0;
          for (let y = y0; y < y1; y += 2) for (let x = a; x < b; x += 2) { const p = (y * W + x) * 4; const under = [bare[p], bare[p + 1], bare[p + 2]];
            for (let c = 0; c < 3; c++) sum[c] += under[c];
            seen++;
            if (contrast(color, under) < 1.6) { for (let c = 0; c < 3; c++) same[c] += under[c]; lost++; }
          }
          if (seen) value = Math.min(value, contrast(color, sum.map(v => v / seen)));
          // Letters that run into a shape of their own color are lost there, however clear the rest of the part is.
          if (lost > seen * .2) value = Math.min(value, contrast(color, same.map(v => v / lost)));
        }
        e.contrast = Math.min(e.contrast ?? 21, value);
      }
    },
    result: () => [...found.values()].map(({ hidden, ...e }) => ({ ...e, covered: e.covered || hidden > Math.max(2, e.frames * .3), seconds: e.clear / fps, contrast: e.contrast && Math.round(e.contrast * 100) / 100, cap: Math.round(e.cap * 1e4) / 1e4 })),
  };
}
