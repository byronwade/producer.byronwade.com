// Original products, built from plain shapes. Sizes are in one loose unit; every model stands on the floor.
import { slab, lathe, drum, finish, part, many, picture, kit as T } from './space.js';
import { board, contrast, mix, clamp } from './kit.js';
import { CAP } from './text.js';

const group = () => new T.Group();
const inkOn = (s, color) => contrast(s.c.ink, color) > contrast(s.c.paper, color) ? s.c.ink : s.c.paper;

/** Type printed on a face, as a see-through picture just above it. */
function print(s, words, w, h, color, o = {}) {
  const k = 260, { canvas, g } = board(w * k, h * k), first = { size: (o.size ?? .2) * k, weight: o.weight ?? 700 }, size = s.text.fit(g, words, w * k * .98, first);
  s.text.font(g, { ...first, size }, words);
  g.fillStyle = color;
  g.fillText(words, 0, h * k * .5 + size * .36);
  const m = new T.Mesh(new T.PlaneGeometry(w, h), new T.MeshStandardMaterial({ map: picture(canvas), transparent: true, roughness: .55, depthWrite: false }));
  m.receiveShadow = true;
  const { w: long } = s.text.measure(g, words, { ...first, size });
  m.userData.box = [-w / 2, -size * .36 / k, long / k, size * CAP / k];
  return m;
}
/** The corners of a flat label: left, foot, width and height, on a face at depth z. */
const flat = (x, y, w, h, z) => [[x, y + h, z], [x + w, y + h, z], [x + w, y, z], [x, y, z]];

function recorder(s, { color, label }) {
  const body = group(), w = 2.3, h = 4.5, d = .95, front = d / 2, dark = '#17191a', ink = inkOn(s, color);
  const shell = finish(color, { rough: .46 }), black = finish(dark, { rough: .55 }), steel = finish('#c9ccca', { rough: .24, metal: 1 });
  const mid = h / 2 + .06;
  part(slab(w, h, d, .34, .09), shell, 0, mid, 0, body);
  // The seam where the two halves of the shell meet, and rubber feet.
  part(slab(w + .012, h + .012, .03, .345, .012), black, 0, mid, -.12, body);
  for (const x of [-.7, .7]) part(drum(.17, .07, .02, 40), black, x, 0, 0, body);

  // Speaker holes in a round field.
  const holes = [], step = .127, cy = h - .98;
  for (let j = -7; j <= 7; j++) for (let i = -7; i <= 7; i++) {
    const x = (i + (j & 1) / 2) * step, y = j * step * .87;
    if (Math.hypot(x, y) < .82) holes.push([x, cy + y, front + .001]);
  }
  const hole = drum(.041, .004, .001, 18);
  hole.rotateX(Math.PI / 2);
  many(hole, finish('#0c0d0d', { rough: .9, env: .2 }), holes, body);

  // A small window with the level of the sound.
  const pane = board(560, 220), map = picture(pane.canvas), wy = 2.5;
  part(slab(1.86, .78, .05, .1, .02), black, 0, wy, front + .005, body);
  const glass = part(new T.PlaneGeometry(1.7, .668), finish('#0b0d0c', { rough: .16, glow: map }), 0, wy, front + .032, body);
  glass.castShadow = false;

  // The dial, with grip lines and one mark.
  const dial = group(), knob = drum(.52, .3, .045, 120);
  knob.rotateX(Math.PI / 2);
  part(knob, finish(s.c.paper, { rough: .4 }), 0, 0, 0, dial);
  const grips = [], ridge = slab(.022, .034, .22, .008, .003);
  for (let i = 0; i < 60; i++) grips.push(i / 60 * Math.PI * 2);
  const ring = new T.InstancedMesh(ridge, finish(mix(s.c.paper, s.c.ink, .16), { rough: .5 }), grips.length), put = new T.Object3D();
  grips.forEach((a, i) => { put.position.set(Math.cos(a) * .522, Math.sin(a) * .522, .14); put.rotation.z = a + Math.PI / 2; put.updateMatrix(); ring.setMatrixAt(i, put.matrix); });
  ring.castShadow = true;
  dial.add(ring);
  part(slab(.05, .2, .02, .02, .006), finish(s.c.accent, { rough: .5 }), 0, .34, .302, dial);
  dial.position.set(.42, 1.22, front);
  body.add(dial);
  const collar = drum(.62, .03, .012, 90);
  collar.rotateX(Math.PI / 2);
  part(collar, black, .42, 1.22, front - .005, body);

  // Record, play and stop.
  const key = drum(.17, .12, .04, 48);
  key.rotateX(Math.PI / 2);
  const red = color === s.c.accent ? s.c.paper : s.c.accent;
  [[1.62, red], [1.2, black.color], [.78, black.color]].forEach(([y, c]) => part(key, finish(c, { rough: .38 }), -.68, y, front, body));

  // Two microphones crossed at the top.
  const mesh = finish('#2a2d2c', { rough: .5, metal: .6 });
  for (const side of [-1, 1]) {
    const mic = group();
    part(drum(.2, .62, .05, 56), steel, 0, 0, 0, mic);
    part(drum(.206, .26, .05, 56), mesh, 0, .42, 0, mic);
    const bands = [];
    for (let i = 0; i < 4; i++) bands.push([0, .45 + i * .055, 0]);
    many(drum(.212, .016, .005, 56), steel, bands, mic);
    mic.position.set(side * .4, h + .02, side * .1);
    mic.rotation.z = side * .62;
    body.add(mic);
  }
  part(slab(1.5, .2, .56, .09, .04), black, 0, h + .08, 0, body);

  let tag;
  if (label) {
    const name = print(s, label, 1.3, .3, ink, { size: .23, weight: 760 }), [x, y, long, tall] = name.userData.box;
    tag = flat(x - .3, y + .36, long, tall, front);
    name.position.set(-.3, .36, front + .003);
    body.add(name);
  }
  return {
    body, width: w, height: h + .75, depth: d, focus: [.05, 1.75, front], tag,
    pose(t) {
      dial.rotation.z = .9 - t * .55;
      const { g, canvas } = pane;
      g.fillStyle = '#0b0d0c';
      g.fillRect(0, 0, canvas.width, canvas.height);
      const n = 46, next = s.random(3), phase = Array.from({ length: n }, next);
      for (let i = 0; i < n; i++) {
        const v = .12 + .8 * Math.abs(Math.sin(phase[i] * 9 + t * (2 + phase[i] * 5)) * Math.sin(i * .37 + t * 1.6)), tall = 128 * clamp(v);
        g.fillStyle = i === 34 ? s.c.accent : '#e8ece6';
        g.fillRect(26 + i * 11.1, 84 - tall / 2, 5, tall);
      }
      s.text.font(g, { size: 36, weight: 500, face: 'mono' });
      g.fillStyle = '#e8ece6';
      g.fillText('00:' + String(12 + Math.floor(t)).padStart(2, '0') + '.' + Math.floor(t % 1 * 10), 26, 194);
      g.fillStyle = s.c.accent;
      g.beginPath();
      g.arc(520, 182, 11, 0, 7);
      g.fill();
      map.needsUpdate = true;
    },
  };
}

/** A phone whose glass shows `map`. */
export function phone(s, map) {
  const body = group(), w = 2.86, h = 5.94, d = .3, mid = h / 2;
  const shell = mix(s.c.ink, '#8b918f', s.ground === s.c.ink ? .75 : .3);
  part(slab(w, h, d, .44, .07), finish(shell, { rough: .28, metal: .85 }), 0, mid, 0, body);
  part(slab(w - .05, h - .05, d + .01, .42, .03), finish('#0a0b0b', { rough: .12 }), 0, mid, 0, body);
  const glass = new T.Mesh(new T.PlaneGeometry(2.62, 5.59), new T.MeshBasicMaterial({ map, toneMapped: false }));
  glass.position.set(0, mid, d / 2 + .008);
  body.add(glass);
  // Round the corners of the picture with four small masks the color of the frame.
  const r = .3, bend = [[r, 0]];
  for (let i = 0; i <= 10; i++) { const a = i / 10 * Math.PI / 2; bend.push([r - Math.sin(a) * r, r - Math.cos(a) * r]); }
  const mask = new T.BufferGeometry(), points = [];
  for (let i = 1; i < bend.length - 1; i++) points.push(0, 0, 0, ...bend[i], 0, ...bend[i + 1], 0);
  mask.setAttribute('position', new T.Float32BufferAttribute(points, 3));
  for (const [x, y] of [[-1, -1], [1, -1], [-1, 1], [1, 1]]) {
    const m = new T.Mesh(mask, new T.MeshBasicMaterial({ color: '#0a0b0b', side: T.DoubleSide, toneMapped: false }));
    m.position.set(x * 1.312, mid + y * 2.797, d / 2 + .01);
    m.scale.set(-x, -y, 1);
    body.add(m);
  }
  const key = finish(shell, { rough: .3, metal: .85 });
  part(slab(.05, .62, .11, .024, .012), key, w / 2 + .008, mid + .9, 0, body);
  for (const y of [1.25, .66]) part(slab(.05, .42, .11, .024, .012), key, -w / 2 - .008, mid + y, 0, body);
  return { body, glass, width: w, height: h, depth: d, focus: [0, mid, 0] };
}

function plainPhone(s, { color, label }) {
  const { canvas, g } = board(900, 1920);
  g.fillStyle = color;
  g.fillRect(0, 0, 900, 1920);
  g.fillStyle = inkOn(s, color);
  g.beginPath(); g.arc(450, 1920, 560, Math.PI, 0); g.fill();
  let tag;
  if (label) {
    const size = s.text.fit(g, label, 760, { size: 230, weight: 820 });
    s.text.font(g, { size, weight: 820 }, label);
    g.fillText(label, 70, 420);
    const k = 2.62 / 900;
    tag = flat(70 * k - 1.31, 2.97 + 5.59 / 2 - 420 * k, s.text.width(g, label, { size, weight: 820 }) * k, size * CAP * k, .16);
  }
  return { ...phone(s, picture(canvas)), tag, read: true };
}

/** A label that wraps a round body. `share` is how much of the circle it covers. */
function wrapLabel(s, label, r, y, h, paperColor, ink, share = .46) {
  const wide = Math.PI * 2 * r * share, k = 240, { canvas, g } = board(wide * k, h * k);
  g.fillStyle = paperColor;
  g.fillRect(0, 0, canvas.width, canvas.height);
  g.fillStyle = ink;
  g.fillRect(0, canvas.height * .8, canvas.width, canvas.height * .035);
  const o = { size: canvas.height * .42, weight: 840 }, size = s.text.fit(g, label || ' ', canvas.width * .5, o);
  s.text.font(g, { ...o, size }, label);
  g.textAlign = 'center';
  g.fillText(label, canvas.width / 2, canvas.height * .42 + size * .36);
  const shape = new T.CylinderGeometry(r, r, h, 72, 1, true, -Math.PI * share, Math.PI * 2 * share);
  const half = s.text.width(g, label || ' ', { ...o, size }) / 2 / k / r, foot = y + h / 2 - h * .42 - size * .36 / k, spot = (a, b) => [Math.sin(a) * r, b, Math.cos(a) * r];
  return { mesh: part(shape, finish('#ffffff', { rough: .7, map: picture(canvas) }), 0, y, 0), tag: label && [spot(-half, foot + size * CAP / k), spot(half, foot + size * CAP / k), spot(half, foot), spot(-half, foot)] };
}

function bottle(s, { color, label }) {
  const body = group(), r = .92, out = [[0, 0], [r - .1, 0]];
  const arc = (cx, cy, rad, from, to, n = 8) => { for (let i = 0; i <= n; i++) { const a = lerpAngle(from, to, i / n); out.push([cx + Math.cos(a) * rad, cy + Math.sin(a) * rad]); } };
  arc(r - .1, .1, .1, -Math.PI / 2, 0);
  arc(r - .5, 2.7, .5, 0, Math.PI / 2 * .86, 14);
  out.push([.36, 3.3], [.33, 3.42], [.33, 3.72], [0, 3.72]);
  part(lathe(out, 128), finish(color, { rough: .3 }), 0, 0, 0, body);
  const cap = drum(.43, .72, .05, 96);
  part(cap, finish(s.c.ink, { rough: .45 }), 0, 3.5, 0, body);
  const lines = [];
  for (let i = 0; i < 44; i++) lines.push([Math.sin(i / 44 * 6.2832) * .432, 3.86, Math.cos(i / 44 * 6.2832) * .432]);
  many(slab(.018, .5, .018, .008, .003), finish(mix(s.c.ink, '#ffffff', .14), { rough: .5 }), lines, body);
  const { mesh, tag } = wrapLabel(s, label, r + .004, 1.4, 1.5, s.c.paper === color ? s.c.second : s.c.paper, s.c.ink);
  body.add(mesh);
  return { body, width: r * 2, height: 4.6, depth: r * 2, focus: [0, 1.75, r], tag, read: true };
}
const lerpAngle = (a, b, p) => a + (b - a) * p;

function box(s, { color, label }) {
  const body = group(), w = 3, h = 3.7, d = 1.5, ink = inkOn(s, color), second = [s.c.accent, s.c.second, s.c.paper].find(v => v !== color && contrast(v, color) > 1.5) ?? ink;
  let tag;
  const face = (fw, fh, words) => {
    const k = 230, { canvas, g } = board(fw * k, fh * k), W = canvas.width, H = canvas.height;
    g.fillStyle = color; g.fillRect(0, 0, W, H);
    g.fillStyle = second;
    g.beginPath(); g.arc(W * (words ? .6 : .5), H * .34, Math.min(W, H) * .3, 0, 7); g.fill();
    g.fillStyle = ink;
    if (words) {
      const o = { size: H * .24, weight: 840 }, size = s.text.fit(g, words, W * .84, o);
      s.text.font(g, { ...o, size }, words);
      g.fillText(words, W * .08, H * .86);
      tag = flat(fw * .08 - fw / 2, h / 2 + fh / 2 - fh * .86, s.text.width(g, words, { ...o, size }) / k, size * CAP / k, d / 2);
      g.fillRect(W * .08, H * .91, W * .84, H * .012);
    }
    return finish('#ffffff', { rough: .62, map: picture(canvas) });
  };
  part(slab(w, h, d, .05, .03), finish(color, { rough: .62 }), 0, h / 2, 0, body);
  const panel = (fw, fh, words, turn, x, z) => { const m = part(new T.PlaneGeometry(fw, fh), face(fw, fh, words), x, h / 2, z, body); m.rotation.y = turn; m.castShadow = false; };
  panel(w - .06, h - .06, label, 0, 0, d / 2 + .002);
  panel(d - .06, h - .06, '', Math.PI / 2, w / 2 + .002, 0);
  panel(d - .06, h - .06, '', -Math.PI / 2, -w / 2 - .002, 0);
  return { body, width: w, height: h, depth: d, focus: [.3, h * .55, d / 2], tag, read: true };
}

const MODELS = { recorder, bottle, box, phone: plainPhone };
export const build = (name, s, o) => MODELS[name](s, o);
