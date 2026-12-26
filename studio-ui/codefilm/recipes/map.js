// A drawn sea chart of a coast that does not exist: land, height lines, depth lines, places and a route.
import { clamp, curve, ease, fbm, lerp, mix, seg, spring, trace } from '../kit.js';
import { PAD } from '../text.js';

/** Closed outlines where a grid of heights crosses a level. */
function outlines(field, nx, ny, level, put) {
  const links = new Map(), v = (i, j) => field[j * nx + i] - level, cut = (a, b) => clamp(a / (a - b), .001, .999);
  const point = { T: (i, j) => [i + cut(v(i, j), v(i + 1, j)), j], B: (i, j) => [i + cut(v(i, j + 1), v(i + 1, j + 1)), j + 1], L: (i, j) => [i, j + cut(v(i, j), v(i, j + 1))], R: (i, j) => [i + 1, j + cut(v(i + 1, j), v(i + 1, j + 1))] };
  const name = (side, i, j) => side === 'B' ? `T${i},${j + 1}` : side === 'R' ? `L${i + 1},${j}` : `${side}${i},${j}`;
  const table = { 1: ['LB'], 2: ['BR'], 3: ['LR'], 4: ['RT'], 5: ['LT', 'RB'], 6: ['BT'], 7: ['LT'], 8: ['TL'], 9: ['TB'], 10: ['TR', 'BL'], 11: ['TR'], 12: ['RL'], 13: ['RB'], 14: ['BL'] };
  for (let j = 0; j < ny - 1; j++) for (let i = 0; i < nx - 1; i++) {
    const k = (v(i, j) > 0) * 8 + (v(i + 1, j) > 0) * 4 + (v(i + 1, j + 1) > 0) * 2 + (v(i, j + 1) > 0);
    for (const [a, b] of table[k] ?? []) links.set(name(a, i, j), { p: point[a](i, j), next: name(b, i, j) });
  }
  const loops = [];
  while (links.size) {
    const start = links.keys().next().value, loop = [];
    let at = start;
    while (links.has(at)) { const l = links.get(at); links.delete(at); loop.push(put(...l.p)); at = l.next; }
    if (loop.length > 5) loops.push(loop);
  }
  return loops;
}
const shape = loops => {
  const p = new Path2D();
  for (const l of loops) {
    // Pass through the middle of each step, so the line reads as drawn by hand and not by a grid.
    const m = (a, b) => [(a[0] + b[0]) / 2, (a[1] + b[1]) / 2];
    p.moveTo(...m(l.at(-1), l[0]));
    l.forEach((q, i) => p.quadraticCurveTo(...q, ...m(q, l[(i + 1) % l.length])));
    p.closePath();
  }
  return p;
};

export default function map(s, g) {
  const { places, route, caption, note } = s.set, { text, safe, u, W, H, portrait, seed } = s;
  const head = caption && heading(s, g, caption, note), top = head ? Math.max((portrait ? .2 : .24) * H, head.bottom + 20 * u) : 0;
  const start = Math.max(safe.y + top * .55, head ? head.bottom : 0);
  // The coast is invented whatever the names say, so every map says so, from its first frame to its last. The plan
  // counts the time these words take to read (cues.rs).
  const truth = 'Not a real map', tag = { size: 36 * u * s.fine, weight: 680, color: s.c.paper, plate: s.c.ink, role: 'small' }, tall = tag.size * 1.46, space = 70 * u;
  const area = { x: safe.x, y: start, w: safe.w, h: safe.b - tall - start };
  // Room is kept around each place for its name.
  const spots = places.map(p => [area.x + (.06 + p.x * .84) * area.w, area.y + (.14 + p.y * .78) * area.h]);
  const cell = Math.min(W, H) / 74, nx = Math.ceil(W * 1.24 / cell) + 2, ny = Math.ceil(H * 1.24 / cell) + 2, ox = -W * .12, oy = -H * .12;
  const field = new Float32Array(nx * ny), k = 1 / (Math.min(W, H) * .42);
  for (let j = 0; j < ny; j++) for (let i = 0; i < nx; i++) {
    const x = ox + i * cell, y = oy + j * cell, edge = i === 0 || j === 0 || i === nx - 1 || j === ny - 1;
    // Land lies to one side, and reaches out wherever there is a place.
    let h = fbm(x * k + 5, y * k + 9, seed % 1000, 5) - .5 + .34 * ((x - W * .5) / W * .75 + (y - H * .5) / H * .5);
    for (const [px, py] of spots) h += .2 * Math.exp(-(((x - px) ** 2 + (y - py) ** 2) / (Math.min(W, H) * .1) ** 2));
    field[j * nx + i] = edge ? -9 : h;
  }
  const put = (i, j) => [ox + i * cell, oy + j * cell], level = v => shape(outlines(field, nx, ny, v, put));
  const coast = level(0), heights = [.07, .14, .21, .28, .36].map(level), depths = [-.035, -.075, -.125].map(level);
  const land = mix(s.ground, s.c.paper === s.ground ? s.c.third : s.c.paper, .82), sea = s.ground, line = s.ink;
  const at = s.hits('place'), path = spots.length > 1 ? curve(spots) : null, accent = s.c.accent === s.ground ? s.c.ink : s.c.accent;
  // Each name goes on whichever side of its marker hides the least of the route and of the other names.
  const o = { size: 44 * u, weight: 680, color: s.c.paper, plate: s.c.ink };
  // The camera moves the names but not these words, so the space kept for them is larger than they are.
  const taken = [[safe.x - space, safe.b - tall - space, text.width(g, truth, tag) + tag.size * PAD * 2 + space * 2, tall + space * 2]];
  const names = spots.map(([x, y], i) => {
    const w = text.width(g, places[i].name, o) + o.size * PAD * 2, h = o.size * 1.46, gap = 24 * u * 1.7;
    const sides = [[x + gap, y - h / 2], [x - gap - w, y - h / 2], [x - w / 2, y + gap], [x - w / 2, y - gap - h]];
    const cost = ([a, b]) => (a < safe.x + (W / 2 - a) * .08 || a + w > safe.r - (a + w - W / 2) * .08 || b < top || b + h > safe.b + 20 * u ? 500 : 0) + (route && path ? path.filter(q => q[0] > a - 9 * u && q[0] < a + w + 9 * u && q[1] > b - 9 * u && q[1] < b + h + 9 * u).length : 0)
      + [...taken, ...spots.map(q => [q[0] - 24 * u, q[1] - 24 * u, 48 * u, 48 * u])].filter(q => a < q[0] + q[2] && a + w > q[0] && b < q[1] + q[3] && b + h > q[1]).length * 60;
    let best = sides.reduce((m, q) => cost(q) < cost(m) ? q : m), far = false;
    // Where places crowd together, a name moves out to clear water and a thin line ties it to its marker.
    if (cost(best) >= 60) for (let ring = 1; ring < 9; ring++) for (let turn = 0; turn < 16; turn++) {
      const a = turn / 16 * Math.PI * 2, q = [x + Math.cos(a) * (w / 2 + ring * h * .8) - w / 2, y + Math.sin(a) * ring * h * 1.2 - h / 2];
      if (cost(q) + ring * 6 < cost(best) + (far && far * 6)) { best = q; far = ring; }
    }
    taken.push([...best, w, h]);
    return { at: best, far, tie: [clamp(x, best[0], best[0] + w), clamp(y, best[1], best[1] + h)] };
  });
  const said = s.hit('caption', .3), last = spots.at(-1), pinned = 24 * u;
  return (g, t) => {
    const go = ease.sine(clamp(t / s.seconds)), base = s.camera(t);
    s.seen(g, t, 1, () => {
      // Drift towards where the route is heading.
      const z = 1 + .05 * go * (base.zoom === 1 ? 0 : 1);
      g.translate(last[0], last[1]); g.scale(z, z); g.translate(-last[0], -last[1]);
      g.lineJoin = 'round';
      depths.forEach((d, i) => { g.setLineDash(i ? [2 * u, 9 * u] : []); g.lineWidth = 2 * u; g.strokeStyle = mix(sea, line, .42 - i * .08); g.stroke(d); });
      g.setLineDash([]);
      g.fillStyle = land;
      g.fill(coast, 'evenodd');
      g.lineWidth = 1.6 * u;
      g.strokeStyle = mix(land, line, .3);
      heights.forEach(h => g.stroke(h));
      g.lineWidth = 4 * u;
      g.strokeStyle = line;
      g.stroke(coast);
      if (route && path) {
        // The line reaches each place exactly when its marker lands.
        let done = 0;
        for (let i = 1; i < at.length; i++) done += ease.io(seg(t, at[i - 1] + .1, at[i]));
        g.lineWidth = 9 * u; g.lineCap = 'round'; g.strokeStyle = accent;
        const share = done / (spots.length - 1) * (path.length - 1), whole = path.slice(0, Math.floor(share) + 2);
        if (done > 0) { trace(g, whole.length > 1 ? [...path.slice(0, Math.floor(share) + 1), mid(path, share)] : path.slice(0, 2), 1); g.stroke(); }
      }
      names.forEach(({ far, tie }, i) => {
        if (!far) return;
        g.lineWidth = 4 * u; g.strokeStyle = s.c.ink;
        const open = seg(t - (at[i] ?? 0), 0, .2);
        if (open) { trace(g, [spots[i], tie], open); g.stroke(); }
      });
      spots.forEach(([x, y], i) => {
        const since = t - (at[i] ?? 0);
        if (since < -.12) return;
        const fall = seg(since, -.12, 0), ring = seg(since, 0, .5);
        if (ring > 0 && ring < 1) { g.lineWidth = 5 * u * (1 - ring); g.strokeStyle = accent; g.beginPath(); g.arc(x, y, pinned * (1 + ring * 2.6), 0, 7); g.stroke(); }
        const size = pinned * (since < 0 ? lerp(2.4, 1, fall ** 2) : 1 + .25 * (1 - spring(since, .4, 22)));
        g.globalAlpha = since < 0 ? fall : 1;
        g.fillStyle = accent; g.beginPath(); g.arc(x, y, size, 0, 7); g.fill();
        g.fillStyle = s.c.paper; g.beginPath(); g.arc(x, y, size * .4, 0, 7); g.fill();
        g.globalAlpha = 1;
      });
      // Names go on last, so no marker or line crosses one.
      names.forEach(({ at: [x, y] }, i) => text.plate(g, places[i].name, { ...o, x, y: y + o.size * 1.06, shown: ease.out(seg(t - (at[i] ?? 0), .06, .4)) }));
    });
    if (head) head.draw(g, t, said);
    text.plate(g, truth, { ...tag, x: safe.x, y: safe.b - tag.size * .4 });
  };
}
const mid = (path, at) => { const i = Math.min(path.length - 2, Math.floor(at)), k = Math.min(1, at - i); return [lerp(path[i][0], path[i + 1][0], k), lerp(path[i][1], path[i + 1][1], k)]; };

/** A heading on solid strips at the left, used where the picture runs to the edges. Set once, then drawn at any moment. */
export function heading(s, g, caption, note, low = false) {
  const { text, safe, u, portrait } = s, strips = 2 * PAD;
  const wide = safe.w * (portrait ? .92 : .6), set = (words, o, room, rows) => { const b = text.block(g, words, room - o.size * strips, o, { rows }); return { ...b, step: b.size * 1.4 }; };
  const big = set(caption, { size: (portrait ? 92 : 96) * u, weight: 780, color: s.c.ink, plate: s.c.paper }, wide, 3), print = note && set(note, { size: 38 * u * s.fine, weight: 560, color: s.c.paper, plate: s.c.ink, role: 'small' }, safe.w, 3);
  const deep = (big.lines.length - 1) * big.step + big.size * .4 + (print ? print.lines.length * print.step + print.size * .06 : 0);
  const first = low ? safe.b - deep : safe.y + big.size * 1.06, under = first + (big.lines.length - 1) * big.step + big.size * .4 + (print ? print.size * 1.06 : 0);
  return {
    top: first - big.size * 1.06, bottom: first + deep,
    draw(g, t, at) {
      big.lines.forEach((l, i) => text.plate(g, l, { ...big, x: safe.x, y: first + i * big.step, shown: ease.out(seg(t, at + i * .1, at + i * .1 + .5)) }));
      if (print) print.lines.forEach((l, i) => text.plate(g, l, { ...print, x: safe.x, y: under + i * print.step, shown: ease.out(seg(t, at + .25 + i * .06, at + .7 + i * .06)) }));
    },
  };
}
