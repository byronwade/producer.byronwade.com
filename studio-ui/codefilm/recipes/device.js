// An interface on a real object: a phone, or a window floating in space.
import { board, clamp, ease, lerp, mix, rounded, seg } from '../kit.js';
import { Space, kit as T, picture, finish, part, slab } from '../space.js';
import { phone } from '../models.js';

export default function device(s) {
  const { frame, title, rows, tap, opens, picture: shot, caption } = s.set, { text, safe, u, W, H, portrait, c } = s, wide = frame === 'window';
  const space = new Space(s, { lens: 22, floor: !wide }), sw = wide ? 1600 : 900, sh = wide ? 1000 : 1920, screen = board(sw, sh), map = picture(screen.canvas);
  let body, glass, height;
  if (wide) {
    body = new T.Group(); height = 5;
    part(slab(8.16, 5.16, .16, .2, .05), finish(c.ink, { rough: .4 }), 0, 2.58, -.085, body);
    glass = new T.Mesh(new T.PlaneGeometry(8, 5), new T.MeshBasicMaterial({ map, toneMapped: false }));
    glass.position.set(0, 2.58, .003);
    body.add(glass);
  } else ({ body, glass, height } = phone(s, map));
  space.scene.add(body);
  if (!wide) space.scene.add(space.contact(4.4, 1.6, .5));
  const at = s.hits('row'), press = s.hit('tap', s.seconds * .6), said = s.hit('caption', .4), next = s.random(), wave = Array.from({ length: 64 }, (_, i) => .15 + .85 * Math.abs(Math.sin(i * .41 + next() * .9) * Math.sin(i * .13 + 1)));
  // Words on the screen are measured where they land in the picture, not where they sit on the glass.
  const spot = new T.Vector3(), land = ([x, y]) => { const { width, height: h } = glass.geometry.parameters; spot.set((x / sw - .5) * width, (.5 - y / sh) * h, 0); return space.spot(glass.localToWorld(spot)); };
  const width = portrait ? safe.w : W * (wide ? .25 : .44), o = caption && text.block(screen.g, caption, width, { size: (portrait ? 116 : 136) * u, weight: 780 }, { rows: portrait ? 2 : 4 });
  const fitted = (g, words, room, o) => ({ ...o, size: text.fit(g, words, room, o) });
  const pad = wide ? 60 : 64, left = wide ? 420 : pad, full = sw - left - pad, first = wide ? 250 : 420, tall = wide ? Math.min(150, 700 / Math.max(1, rows.length)) : 210;
  const page = c.paper, ink = c.ink, line = mix(page, ink, .16), quiet = mix(ink, page, .14), chosen = rows[tap - 1];

  const bars = (g, x, y, w, h, n, played, color) => { const step = w / n; for (let i = 0; i < n; i++) { g.fillStyle = i / n < played ? c.accent : color; const v = wave[i % 64] * h; g.fillRect(x + i * step, y - v / 2, step * .5, v); } };
  const player = opens === 'player';
  function paint(t) {
    const g = screen.g;
    g.setTransform(1, 0, 0, 1, 0, 0);
    g.fillStyle = page;
    g.fillRect(0, 0, sw, sh);
    const open = ease.io(seg(t, press + .16, press + .62));
    if (shot) {
      const image = s.pictures[shot], k = Math.max(sw / image.width, sh / image.height), long = Math.max(0, image.height * k - sh);
      g.imageSmoothingQuality = 'high';
      g.drawImage(image, (sw - image.width * k) / 2, -Math.min(long, sh * .8) * open, image.width * k, image.height * k);
      return;
    }
    if (wide) {
      g.fillStyle = mix(page, ink, .07); g.fillRect(0, 0, 340, sh);
      g.fillStyle = c.accent; g.fillRect(60, 70, 56, 56);
      for (let i = 0; i < 5; i++) { g.fillStyle = mix(page, ink, i ? .2 : .62); g.fillRect(60, 205 + i * 74, [190, 150, 210, 130, 170][i], 18); }
    } else {
      g.fillStyle = ink;
      text.line(g, '9:41', { size: 40, weight: 640, x: pad + 6, y: 92, color: ink, role: 'art' });
      rounded(g, sw - pad - 72, 60, 66, 32, 9); g.lineWidth = 4; g.strokeStyle = ink; g.stroke(); g.fillStyle = ink; g.fillRect(sw - pad - 65, 67, 40, 18);
    }
    // Rows that slide under the player are meant to be hidden, so they are not checked as reading matter.
    const sheet = chosen && open ? sh - (wide ? 330 : 830) * open : sh, role = y => y + tall * .4 > sheet ? 'art' : undefined;
    text.line(g, title, { ...fitted(g, title, full, { size: wide ? 84 : 104, weight: 800 }), x: left, y: wide ? 150 : 268, color: ink });
    rows.forEach((r, i) => {
      const y = first + i * tall, shown = ease.out5(seg(t, (at[i] ?? 0) - .02, (at[i] ?? 0) + .36));
      if (!shown) return;
      const pushed = i === tap - 1 ? seg(t, press - .05, press) * (1 - seg(t, press + .2, press + .5)) : 0;
      if (pushed) { g.fillStyle = mix(page, c.second, pushed); g.fillRect(left - 30, y - tall * .5, full + 60, tall); }
      const box = wide ? 74 : 112;
      g.fillStyle = [c.accent, c.third, c.second, ink, c.third][i % 5];
      g.fillRect(left, y - box / 2, box * shown, box);
      const name = { size: wide ? 46 : 62, weight: 680 }, most = (wide && player ? full * .58 : full) - box - 40;
      text.line(g, r.name, { ...fitted(g, r.name, most, name), x: left + box + 36, y: y + (r.note ? -6 : 18), color: ink, shown, role: role(y) });
      if (r.note) text.line(g, r.note, { ...fitted(g, r.note, most, { size: wide ? 32 : 46, weight: 500 }), x: left + box + 36, y: y + (wide ? 40 : 54), color: quiet, shown, role: role(y) ?? 'small' });
      if (wide && player) bars(g, left + full * .6, y, full * .4 * shown, tall * .5, 40, 0, line);
      g.fillStyle = line; g.fillRect(left, y + tall / 2 - 2, full * shown, 3);
    });
    if (chosen) {
      const ring = seg(t, press - .3, press), gone = seg(t, press + .05, press + .3), y = first + (tap - 1) * tall, x = left + full * .72;
      if (ring > 0 && gone < 1) { g.globalAlpha = .85 * ring * (1 - gone); g.fillStyle = mix(ink, page, .25); g.beginPath(); g.arc(x, y + (1 - ease.out(ring)) * 120, (58 - 14 * seg(t, press - .06, press)) * (wide ? .7 : 1) + gone * 40, 0, 7); g.fill(); g.globalAlpha = 1; }
      if (open) {
        // The row opens into a player.
        const h = wide ? 330 : 830, top = sh - h * open;
        g.fillStyle = ink; g.fillRect(wide ? 340 : 0, top, sw, h);
        text.line(g, chosen.name, { ...fitted(g, chosen.name, full - (wide ? 170 : 0), { size: wide ? 60 : 84, weight: 780 }), x: left, y: top + (wide ? 96 : 150), color: page });
        if (!player) {
          const mark = [c.accent, c.third, c.second, ink, c.third][(tap - 1) % 5], y = top + (wide ? 150 : 236);
          if (chosen.note) text.line(g, chosen.note, { ...fitted(g, chosen.note, full, { size: wide ? 38 : 54, weight: 520 }), x: left, y, color: page, role: 'small' });
          // Plain bars stand in for content, so nothing is claimed that was not given.
          [1, .82, .58].forEach((w, i) => { g.fillStyle = i ? mix(ink, page, .3) : mark === ink ? c.accent : mark; g.fillRect(left, y + (wide ? 40 : 90) + i * (wide ? 42 : 130), full * w * ease.out(seg(t, press + .3 + i * .1, press + .8 + i * .1)), wide ? 22 : 72); });
          return;
        }
        const played = clamp((t - press - .4) / 6 + .16);
        bars(g, left, top + (wide ? 210 : 370), full, wide ? 130 : 230, wide ? 90 : 48, played, mix(ink, page, .42));
        if (!wide) { g.fillStyle = c.accent; g.beginPath(); g.arc(sw / 2, top + 650, 88, 0, 7); g.fill(); g.fillStyle = page; g.fillRect(sw / 2 - 30, top + 612, 20, 76); g.fillRect(sw / 2 + 10, top + 612, 20, 76); }
      }
    }
  }
  return (g, t) => {
    const cam = s.camera(t), p = ease.sine(clamp(t / s.seconds));
    const side = !portrait && caption, close = wide ? (portrait ? 45 : 19.5) : (portrait ? (caption ? 23 : 19.5) : 16.4);
    space.look({ turn: lerp(side ? -30 : -24, side ? -13 : 9, p) * (wide && portrait ? .5 : 1), rise: wide ? 9 : 6, away: close / cam.zoom, at: [0, height * (wide ? .52 : portrait ? .5 : .495), 0], roll: cam.turn, shift: [(side ? (wide ? .165 : .2) : 0) + cam.x, (portrait && caption ? -.075 : 0) + cam.y] });
    body.updateMatrixWorld(true);
    text.outer = land;
    paint(t);
    text.outer = null;
    map.needsUpdate = true;
    space.draw(g);
    if (!caption) return;
    const { lines, size } = o;
    lines.forEach((l, i) => text.line(g, l, { ...o, x: safe.x, y: (portrait ? safe.b - (lines.length - 1) * size : H / 2 - (lines.length - 1) * size * .5 + size * .34) + i * size, color: s.ink, shown: ease.out5(seg(t, said + i * .09, said + i * .09 + .45)) }));
  };
}
