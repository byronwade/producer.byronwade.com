// A product turning on a table in a photo studio. The lights and the camera stay put; the product turns.
import { ease, lerp, seg, clamp } from '../kit.js';
import { Space, kit as T } from '../space.js';
import { build } from '../models.js';
import { heading } from './map.js';

export default function product(s, g) {
  const { model, color, label, turn, view, caption, note } = s.set, { text, safe, u, W, H, portrait } = s;
  const space = new Space(s), made = build(model, s, { color: s.c[color] ?? color, label });
  space.scene.add(made.body, space.contact(made.width * 1.9, made.depth * 3, .5));
  const at = s.hit('caption', .4), tall = made.height, room = Math.max(tall, made.width * (portrait ? 1.9 : 1.1));
  const frames = {
    hero: { rise: 7, away: room * 2.42, at: [0, tall * .5, 0] },
    close: { rise: 13, away: room * 1.02, at: made.focus },
    top: { rise: 50, away: room * 2.6, at: [0, tall * .47, 0] },
  };
  // Close up, the product can fill the frame, so the words bring their own ground.
  const head = caption && view === 'close' && heading(s, g, caption, note, true);
  const wide = portrait ? safe.w : W * .42, o = caption ? text.block(g, caption, wide, { size: (portrait ? 132 : 148) * u, weight: 780 }, { rows: portrait ? 3 : 4 }) : {}, { lines, size } = o;
  const print = note && text.block(g, note, wide, { size: 40 * u * s.fine, weight: 520 }, { rows: 3 }), step = print && print.size * 1.3;
  const base = frames[view];
  base.shift = portrait ? [0, !caption ? 0 : view === 'close' ? -.12 : -.1] : [caption ? (view === 'close' ? .1 : .2) : 0, 0];
  if (portrait && caption && view !== 'close') {
    // Each further line of words needs its own room below the product.
    const more = lines.length - 1 + (note ? print.lines.length - 1 : 0) * .4;
    base.shift[1] -= more * .042;
    base.away *= 1 + more * .09;
  }
  if (portrait) base.away *= view === 'close' ? 1.72 : 1.42;
  const aim = t => {
    const cam = s.camera(t), p = clamp(t / s.seconds, -.1, 1.1), eased = lerp(p, ease.sine(clamp(p)), .6);
    made.pose?.(t, s);
    made.body.rotation.y = lerp(turn[0], turn[1], eased) * Math.PI / 180;
    space.look({ ...base, turn: 0, rise: base.rise + cam.y * 60, away: base.away / cam.zoom, roll: cam.turn, shift: [base.shift[0] + cam.x, base.shift[1]] });
  };
  /** Where the corners of the label land, or nothing while it is turned away. */
  const point = new T.Vector3(), landed = () => {
    if (!made.tag) return null;
    made.body.updateMatrixWorld(true);
    const spots = made.tag.map(p => made.body.localToWorld(point.set(...p)).clone()), a = made.body.rotation.y, eye = space.camera.position.clone().sub(spots[0]);
    return Math.sin(a) * eye.x + Math.cos(a) * eye.z > .2 * eye.length() ? spots.map(p => space.spot(p)) : null;
  };
  if (view === 'close' && made.read) {
    // Step back until the whole label stays in the picture, from the first moment of the move to the last.
    const foot = (head ? head.top : H) - H * .03, inside = ([x, y]) => x > W * .05 && x < W * .95 && y > H * .03 && y < foot;
    const holds = () => Array.from({ length: 13 }, (_, i) => (i / 10 - .1) * s.seconds).every(t => { aim(t); return (landed() ?? []).every(inside); });
    for (let i = 0; i < 40 && !holds(); i++) base.away *= 1.05;
  }
  return (g, t) => {
    aim(t);
    space.draw(g);
    const seen = landed();
    if (seen) text.object(label, seen);
    if (!caption) return;
    if (head) return head.draw(g, t, at);
    const last = portrait ? safe.b - (note ? 84 * u + (print.lines.length - 1) * step : 0) : H / 2 + (lines.length - 1) * size * .5 + size * (note ? .1 : .34);
    lines.forEach((l, i) => text.line(g, l, { ...o, x: safe.x, y: last - (lines.length - 1 - i) * size, color: s.ink, shown: ease.out5(seg(t, at + i * .09, at + i * .09 + .45)) }));
    if (note) print.lines.forEach((l, i) => text.line(g, l, { ...print, x: safe.x + 4 * u, y: last + 84 * u + i * step, color: s.ink, shown: ease.out5(seg(t, at + .3, at + .75)), role: 'small' }));
  };
}
