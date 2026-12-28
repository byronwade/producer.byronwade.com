// Turns a compiled film (from the codefilm_plan job) into pictures. draw(frame) depends only on the
// film and the frame number, never on what was drawn before.
import { clamp, ease, lerp, noise, random, seg, contrast, board, mix } from './kit.js';
import { Text } from './text.js';
import type from './recipes/type.js';
import title from './recipes/title.js';
import product from './recipes/product.js';
import device from './recipes/device.js';
import map from './recipes/map.js';
import chart from './recipes/chart.js';
import particles from './recipes/particles.js';
import paper from './recipes/paper.js';
import photo from './recipes/photo.js';
import shader from './recipes/shader.js';
import end from './recipes/end.js';
import { initCodefilmGpu } from './vgpu.js';

const RECIPES = { type, title, product, device, map, chart, particles, paper, photo, shader, end };
const FINISH_MODES = { filmic: 1, warm: 2, cool: 3 };

function buildFilmicLut(strength = 0.65) {
  const partial = (x) => ((x * (0.15 * x + 0.05) + 0.004) / (x * (0.15 * x + 0.5) + 0.06)) - 0.02 / 0.3;
  const white = partial(11.2);
  const lut = new Uint8ClampedArray(256);
  for (let i = 0; i < 256; i++) {
    const s = i / 255;
    const lin = s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
    const mapped = clamp(partial(lin * 2.3) / white, 0, 1);
    const outLin = lin + (mapped - lin) * strength * 0.65;
    const outSrgb = outLin <= 0.0031308 ? outLin * 12.92 : 1.055 * outLin ** (1 / 2.4) - 0.055;
    lut[i] = Math.round(clamp(outSrgb, 0, 1) * 255);
  }
  return lut;
}

function applyCpuFinish(g, W, H, modeIndex, lut, vignetteAmt, grainData) {
  const img = g.getImageData(0, 0, W, H);
  const px = img.data;
  const rGain = modeIndex === 2 ? 1.014 : modeIndex === 3 ? 0.96 : 1;
  const gGain = modeIndex === 2 ? 0.996 : modeIndex === 3 ? 0.993 : 1;
  const bGain = modeIndex === 2 ? 0.955 : modeIndex === 3 ? 1.018 : 1;
  const hw = W / 2;
  const hh = H / 2;
  let gi = 0;
  for (let y = 0; y < H; y++) {
    const ny = (y - hh) / hh;
    for (let x = 0; x < W; x++) {
      const nx = (x - hw) / hw;
      const d = Math.hypot(nx, ny);
      const t = clamp((d - 0.55) / 0.9, 0, 1);
      const vig = 1 - t * t * (3 - 2 * t) * vignetteAmt;
      const i = (y * W + x) * 4;
      const n = grainData[gi++];
      px[i] = lut[px[i]] * rGain * vig + n;
      px[i + 1] = lut[px[i + 1]] * gGain * vig + n;
      px[i + 2] = lut[px[i + 2]] * bGain * vig + n;
    }
  }
  g.putImageData(img, 0, 0);
}

const faces = base => [
  new FontFace('Film Sans', `url(${base}Inter.woff2)`, { weight: '100 900' }),
  new FontFace('Film Mono', `url(${base}GeistMono.woff2)`, { weight: '100 900' }),
];

/** Fine paper-like grain. It stays still, because moving grain costs quality in the finished file. */
function grain(seed) {
  const { canvas, g } = board(256, 256), next = random(seed), data = g.createImageData(256, 256);
  for (let i = 0; i < data.data.length; i += 4) {
    const v = next() + next() - 1;
    data.data[i] = data.data[i + 1] = data.data[i + 2] = v > 0 ? 255 : 0;
    data.data[i + 3] = Math.abs(v) * 13;
  }
  g.putImageData(data, 0, 0);
  return canvas;
}

function context(film, shot, text, pictures) {
  const { width: W, height: H } = film, portrait = H > W * 1.1, c = film.theme.colors;
  const u = Math.min(W, H) / 1080, ground = c[shot.ground] ?? c.paper;
  const inks = [c.ink, c.paper].sort((a, b) => contrast(b, ground) - contrast(a, ground));
  const side = W * (portrait ? .075 : .06), top = H * (portrait ? .1 : .085), foot = H * (portrait ? .15 : .085);
  const s = {
    W, H, u, portrait, c, ground, text, pictures, ink: inks[0], seed: shot.seed, set: shot.settings, seconds: shot.seconds,
    // The space that phone apps leave clear for a picture.
    safe: { x: side, y: top, w: W - side * 2, h: H - top - foot, r: W - side, b: H - foot },
    soft: mix(inks[0], ground, .3),
    /** Small print is set larger on a tall frame, which is seen on a phone. */
    fine: portrait ? 1.28 : 1,
    /** The first of these colors that stands out from the ground. */
    pop: (...names) => names.map(n => c[n]).find(v => contrast(v, ground) >= 3) ?? inks[0],
    random: (extra = 0) => random(shot.seed + extra * 7919),
    beat: n => n < shot.beats.length ? shot.beats[Math.floor(n)] + (n % 1) * ((shot.beats[Math.floor(n) + 1] ?? shot.seconds) - shot.beats[Math.floor(n)]) : shot.seconds,
    hits: name => shot.hits.filter(h => h.name === name).map(h => h.t),
    hit: (name, other = 0) => shot.hits.find(h => h.name === name)?.t ?? other,
  };
  const { move, amount } = shot.camera, { sin, PI } = Math;
  /** Where the camera is, as shifts in picture widths, a zoom and a turn. */
  s.camera = t => {
    const p = t / shot.seconds, k = amount, slow = lerp(p, ease.sine(clamp(p)), .5);
    const at = { x: 0, y: 0, zoom: 1, turn: 0, p: slow };
    if (move === 'push') at.zoom = 1 + .09 * k * slow;
    if (move === 'pull') at.zoom = 1 + .09 * k * (1 - slow);
    if (move === 'left') at.x = .06 * k * (slow - .5);
    if (move === 'right') at.x = -.06 * k * (slow - .5);
    if (move === 'up') at.y = .06 * k * (slow - .5);
    if (move === 'down') at.y = -.06 * k * (slow - .5);
    if (move === 'drift') { at.x = .012 * k * sin(t * .7 + 1); at.y = .01 * k * sin(t * .53); at.zoom = 1 + .02 * k * slow; }
    if (move === 'hand') {
      at.x = .012 * k * (noise(t * 1.7, 3, shot.seed) - .5); at.y = .014 * k * (noise(t * 1.9, 9, shot.seed) - .5);
      at.turn = .008 * k * (noise(t * 1.3, 5, shot.seed) - .5); at.zoom = 1 + .02 * k;
    }
    if (move === 'roll') at.turn = -.035 * k * PI * (1 - ease.out(clamp(p * 1.6)));
    return at;
  };
  /** Draw as seen by the camera. Things near the lens move more than things far away. */
  s.seen = (g, t, depth, paint) => {
    const cam = s.camera(t);
    g.save();
    g.translate(W / 2 + cam.x * W * depth, H / 2 + cam.y * W * depth);
    g.rotate(cam.turn * depth);
    g.scale(1 + (cam.zoom - 1) * depth, 1 + (cam.zoom - 1) * depth);
    g.translate(-W / 2, -H / 2);
    paint();
    g.restore();
  };
  /** How far, in picture widths, a layer at this depth can be moved by the camera. It has to be drawn that much larger. */
  s.reach = depth => .008 + depth * Math.max(...Array.from({ length: 25 }, (_, i) => {
    const cam = s.camera((i / 20 - .1) * shot.seconds);
    return Math.max(Math.abs(cam.x), Math.abs(cam.y)) + Math.abs(cam.turn) * .5 * Math.max(1, H / W);
  }));
  return s;
}

const WIPES = { right: [1, 0], left: [-1, 0], up: [0, -1], down: [0, 1] };
/** Join two pictures. `p` runs from 0 to 1 and is one half at the cut. */
function join(g, from, to, how, p, W, H) {
  const [dx, dy] = WIPES[how.direction] ?? WIPES.right, k = ease.io(p);
  g.drawImage(from, 0, 0);
  if (how.kind === 'slide') {
    g.drawImage(from, dx * W * k, dy * H * k);
    g.drawImage(to, dx * W * (k - 1), dy * H * (k - 1));
  } else if (how.kind === 'wipe') {
    const lean = Math.abs(dx) * H * .18, reach = dx ? W + lean * 2 : H, e = k * reach;
    g.save();
    g.beginPath();
    if (dx) {
      const a = dx > 0 ? -lean : W + lean;
      g.moveTo(a, 0); g.lineTo(a + dx * e + lean, 0); g.lineTo(a + dx * e - lean, H); g.lineTo(a, H);
    } else g.rect(0, dy > 0 ? 0 : H - e, W, e);
    g.clip();
    g.drawImage(to, 0, 0);
    g.restore();
  } else if (how.kind === 'iris') {
    g.save();
    g.beginPath();
    g.arc(W / 2, H / 2, k * Math.hypot(W, H) / 2, 0, 7);
    g.clip();
    g.drawImage(to, 0, 0);
    g.restore();
  } else if (how.kind === 'blinds') {
    const n = dx ? 7 : 5;
    g.save();
    g.beginPath();
    for (let i = 0; i < n; i++) {
      const at = dx + dy > 0 ? i : n - 1 - i, q = ease.io(clamp(p * 1.7 - at / n * .7));
      if (dx) g.rect(i * W / n, 0, W / n * q + 1, H); else g.rect(0, i * H / n, W, H / n * q + 1);
    }
    if (p > 0) g.clip();
    if (p > 0) g.drawImage(to, 0, 0);
    g.restore();
  } else if (how.kind === 'zoom') {
    const near = p < .5, z = near ? 1 + 1.4 * ease.in(p * 2) : 1.35 - .35 * ease.out(p * 2 - 1);
    g.save();
    g.translate(W / 2, H / 2);
    g.scale(z, z);
    g.drawImage(near ? from : to, -W / 2, -H / 2);
    g.restore();
  } else {
    g.globalAlpha = ease.sine(p);
    g.drawImage(to, 0, 0);
    g.globalAlpha = 1;
  }
}

/** An accent typed as its own mark becomes part of its letter, so both ways of typing a name give one picture. */
const whole = value => JSON.parse(JSON.stringify(value).normalize('NFC'));

export async function createFilm(given, { base = './', picture } = {}) {
  const film = whole(given), loaded = await Promise.all(faces(base).map(f => f.load()));
  loaded.forEach(f => (self.fonts ?? document.fonts).add(f));
  const pictures = Object.fromEntries(await Promise.all(film.pictures.map(async id => {
    const reply = await fetch(picture(id));
    if (!reply.ok) throw new Error('A picture changed or went missing after the film was planned');
    return [id, await createImageBitmap(await reply.blob()).catch(() => { throw new Error("plain:A picture could not be opened. The file may be damaged"); })];
  })));
  for (const { id, settings: { picture: back, cutout } } of film.shots) if (cutout) {
    const [a, b] = [back, cutout].map(k => pictures[k].width / pictures[k].height);
    if (Math.abs(a / b - 1) > .01) throw new Error(`plain:Shot "${id}": the cut-out must be the same shape as the picture. Export both from the same file without cropping`);
  }
  const { width: W, height: H } = film, text = new Text(Math.min(film.width, film.height) / 1080), pattern = grain(film.seed);
  const finishMode = FINISH_MODES[film.finish] ?? 0;
  const needsGpu = film.shots.some(x => x.recipe === 'shader') || finishMode > 0;
  const vgpu = needsGpu ? await initCodefilmGpu(W, H) : null;
  const finishLut = finishMode > 0 && !vgpu ? buildFilmicLut(0.65) : null;
  const finishGrain = finishMode > 0 && !vgpu ? (() => {
    const next = random(film.seed ^ 0x5f3759df);
    const arr = new Int8Array(W * H);
    for (let i = 0; i < arr.length; i++) arr[i] = Math.round((next() - 0.5) * 4.5);
    return arr;
  })() : null;
  const shots = film.shots.map(shot => ({ shot, s: Object.assign(context(film, shot, text, pictures), { vgpu }), draw: null }));
  const main = board(W, H), layers = [board(W, H), board(W, H)], halves = [];

  function paint(g, index, t) {
    const item = shots[index];
    item.draw ??= RECIPES[item.shot.recipe](item.s, g);
    g.setTransform(1, 0, 0, 1, 0, 0);
    g.globalAlpha = 1;
    g.fillStyle = item.s.ground;
    g.fillRect(0, 0, W, H);
    g.save();
    item.draw(g, t);
    g.restore();
    g.fillStyle = g.createPattern(pattern, 'repeat');
    g.fillRect(0, 0, W, H);
  }
  /** One moment. `at` can fall between two frames, for motion blur. */
  function moment(g, at) {
    const joint = film.shots.findIndex((x, i) => i && x.join && at >= x.join.from && at < x.join.to);
    if (joint > 0) {
      const { from, to } = film.shots[joint].join;
      layers.forEach((l, i) => { const n = joint - 1 + i; paint(l.g, n, (at - film.shots[n].start) / film.fps); });
      join(g, layers[0].canvas, layers[1].canvas, film.shots[joint].join, (at - from) / (to - from), W, H);
    } else {
      let n = film.shots.findLastIndex(x => at >= x.start);
      paint(g, Math.max(0, n), (at - film.shots[Math.max(0, n)].start) / film.fps);
    }
  }
  return {
    canvas: main.canvas, g: main.g, text, W, H,
    /** Draw one frame. With words off, everything but the type is drawn. */
    draw(frame, words = true) {
      text.paint = words;
      text.items = [];
      const x = film.shots.find(x => x.join && x.join.kind !== 'dissolve' && x.join.kind !== 'iris' && frame >= x.join.from && frame < x.join.to);
      if (!x) {
        moment(main.g, frame);
        if (finishMode > 0) {
          if (vgpu) vgpu.renderFinish(main.canvas, main.g, { modeIndex: finishMode, seed: film.seed % 10000, vignette: 0.18, grain: 0.018, strength: 0.65 });
          else applyCpuFinish(main.g, W, H, finishMode, finishLut, 0.18, finishGrain);
        }
        // While two shots share the frame, words are on their way in or out and are not there to be read.
        if (film.shots.some(x => x.join && frame >= x.join.from && frame < x.join.to)) text.items = [];
        return text.items;
      }
      // A shutter open for half a frame, so a fast join does not strobe. Both shots are drawn once and
      // the moves between them are averaged in pairs, which keeps the rounding of each step from adding up.
      const { from, to } = x.join, second = film.shots.indexOf(x), depth = to - from <= 12 ? 5 : 4, steps = 2 ** depth;
      layers.forEach((l, i) => { const n = second - 1 + i; paint(l.g, n, (frame - film.shots[n].start) / film.fps); });
      const average = (target, first, level) => {
        if (!level) return join(target, layers[0].canvas, layers[1].canvas, x.join, clamp((frame + ((first + .5) / steps - .5) * .55 - from) / (to - from)), W, H);
        average(target, first, level - 1);
        const half = halves[level] ??= board(W, H);
        average(half.g, first + 2 ** (level - 1), level - 1);
        target.globalAlpha = .5;
        target.drawImage(half.canvas, 0, 0);
        target.globalAlpha = 1;
      };
      average(main.g, 0, depth);
      if (finishMode > 0) {
        if (vgpu) vgpu.renderFinish(main.canvas, main.g, { modeIndex: finishMode, seed: film.seed % 10000, vignette: 0.18, grain: 0.018, strength: 0.65 });
        else applyCpuFinish(main.g, W, H, finishMode, finishLut, 0.18, finishGrain);
      }
      text.items = [];
      return text.items;
    },
    dispose() {
      vgpu?.dispose();
    },
  };
}
