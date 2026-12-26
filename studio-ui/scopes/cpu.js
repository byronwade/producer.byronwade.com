import {CHROMA_BINS as BINS, CHROMA_GAIN as GAIN, CODES, GLOW, TO_709, encoded, glow, linear, primeSampling} from './maths.js';

// Used when WebGL2 is missing or its context has been lost. Same counts, coarser grid.
export function createCpu(canvas) {
  const out = canvas.getContext('2d');
  const work = document.createElement('canvas');
  // Shrinking a 4K video in a software canvas takes about 27 ms. On the card, then copied, it is about 2.
  const ctx = work.getContext('2d', {alpha: false, willReadFrequently: false});
  const tile = document.createElement('canvas'), tileCtx = tile.getContext('2d');
  const tall = document.createElement('canvas'), tallCtx = tall.getContext('2d');
  const chroma = new Float32Array(BINS * BINS), low = [0, 0, 0, 0], high = [0, 0, 0, 0];
  let levels = new Float32Array(0), grid = null, tiles = new Map();
  let decode, encode;
  // Makes the samples match the screen, in the same steps as the FINISH shader.
  function finish(px, sd, grade) {
    if (sd) {
      decode ??= Float32Array.from({length: CODES}, (_, i) => linear(i / 255));
      encode ??= Float32Array.from({length: 65537}, (_, i) => encoded(i / 65536) * 255);
    }
    const [[a, b, c], [d, e, f], [g, h, i]] = TO_709.smpte170m;
    const code = v => v < 0 ? -encode[-v * 65536 + .5 | 0] : v <= 1 ? encode[v * 65536 + .5 | 0] : encoded(v) * 255;
    const [k0, k1, k2, k3, k4, k5, k6, k7, k8] = grade?.rows ?? [1, 0, 0, 0, 1, 0, 0, 0, 1], [p, q, r] = (grade?.add ?? [0, 0, 0]).map(n => n * 255);
    for (let k = 0; k < px.length; k += 4) {
      let x = px[k], y = px[k + 1], z = px[k + 2];
      if (sd) {
        const l = decode[x], m = decode[y], n = decode[z];
        x = code(a * l + b * m + c * n); y = code(d * l + e * m + f * n); z = code(g * l + h * m + i * n);
      }
      // Storing into px rounds and limits to 0-255.
      px[k] = k0 * x + k1 * y + k2 * z + p; px[k + 1] = k3 * x + k4 * y + k5 * z + q; px[k + 2] = k6 * x + k7 * y + k8 * z + r;
    }
  }
  const KB = 255 * 18556, KR = 255 * 15748;

  function paint(key, width, height, fill, ink) {
    let image = tiles.get(key);
    if (image?.width !== width) tiles.set(key, image = new ImageData(width, height));
    const px = new Uint32Array(image.data.buffer).fill(0);
    const rgb = Math.round(ink[0] * 255) | Math.round(ink[1] * 255) << 8 | Math.round(ink[2] * 255) << 16;
    fill((x, y, strength) => { px[(height - 1 - y) * width + x] = rgb | Math.round(strength * ink[3] * 255) << 24; });
    return image;
  }

  return {
    kind: 'cpu',
    clipEveryPixel: false,
    renderer: 'processor',
    fits: () => true,
    waiting: 0,
    analyse(source, width, height, {channels, vector, everyPixel, range, color, grade}) {
      const next = primeSampling(width, height, everyPixel), {columns, across, down} = next;
      if (work.width !== across || work.height !== down) { work.width = across; work.height = down; }
      ctx.imageSmoothingEnabled = false;
      ctx.fillStyle = '#000'; ctx.fillRect(0, 0, across, down);
      ctx.drawImage(source, 0, 0, across, down);
      let px;
      // Throws when the page may not read this source. The canvas then stays blocked until it is resized.
      try { px = ctx.getImageData(0, 0, across, down).data; } catch (e) { work.width = 0; throw e; }
      // The canvas has already converted every other color space.
      const sd = color === 'smpte170m';
      if (sd || grade) finish(px, sd, grade);
      if (levels.length !== columns * CODES * 4) levels = new Float32Array(columns * CODES * 4);
      else levels.fill(0);
      chroma.fill(0); low.fill(0); high.fill(0);
      const {black, white} = range, wantLevels = channels.length > 0;
      const G1 = columns * CODES, G2 = 2 * G1, G3 = 3 * G1;
      for (let j = 0, k = 0; j < down; j++) for (let i = 0; i < across; i++, k += 4) {
        const r = px[k], g = px[k + 1], b = px[k + 2], y = 2126 * r + 7152 * g + 722 * b;
        if (wantLevels) {
          const x = (i * columns / across) | 0;
          levels[((y + 5000) / 10000 | 0) * columns + x]++;
          levels[G1 + r * columns + x]++; levels[G2 + g * columns + x]++; levels[G3 + b * columns + x]++;
        }
        if (vector) chroma[(((10000 * r - y) * GAIN + 128.5 * KR) / KR | 0) * BINS + (((10000 * b - y) * GAIN + 128.5 * KB) / KB | 0)]++;
        if (r <= black || g <= black || b <= black) { low[3]++; if (r <= black) low[0]++; if (g <= black) low[1]++; if (b <= black) low[2]++; }
        if (r >= white || g >= white || b >= white) { high[3]++; if (r >= white) high[0]++; if (g >= white) high[1]++; if (b >= white) high[2]++; }
      }
      grid = next;
      // It also cut colors off at the sRGB range before the grade; the browser does it after.
      return {...grid, samples: across * down, estimated: !!grade && !sd && color !== 'screen'};
    },
    stats(done) {
      const n = grid.columns;
      done({
        histogram: Array.from({length: 4}, (_, c) => Float32Array.from({length: CODES}, (_, code) => {
          let sum = 0;
          for (let k = (c * CODES + code) * n, end = k + n; k < end; k++) sum += levels[k];
          return sum;
        })), low: [...low], high: [...high],
      });
    },
    column(x, done) { done(Float32Array.from({length: CODES * 4}, (_, y) => levels[y * grid.columns + x])); },
    around(x, y, r, done) {
      let n = 0;
      for (let b = Math.max(0, y - r); b <= Math.min(BINS - 1, y + r); b++)
        for (let a = Math.max(0, x - r); a <= Math.min(BINS - 1, x + r); a++) n += chroma[b * BINS + a];
      done(n);
    },
    grids(done) { done({levels: levels.slice(), chroma: chroma.slice()}); },
    collect() {},

    draw(views, inks, dotScale, ratio, brightness) {
      out.clearRect(0, 0, canvas.width, canvas.height);
      if (!grid) return;
      const n = grid.columns, total = grid.across * grid.down;
      for (const v of views) {
        if (v.w < 1 || v.h < 1) continue;
        const level = v.channel !== undefined, ink = inks[v.channel ?? 0], width = level ? n : BINS;
        const image = level
          ? paint(v.channel, n, CODES, put => {
            const from = v.channel * n * CODES, share = columnsOf(grid);
            for (let k = 0; k < n * CODES; k++) {
              const c = levels[from + k];
              if (c) put(k % n, k / n | 0, glow(c / share[k % n], GLOW.level, brightness));
            }
          }, ink)
          : paint('chroma', BINS, BINS, put => {
            for (let k = 0; k < chroma.length; k++) {
              const c = chroma[k];
              if (c) put(k % BINS, k >> 8, glow(c / total * 50, GLOW.dot, brightness));
            }
          }, ink);
        tile.width = width; tile.height = CODES;
        tileCtx.putImageData(image, 0, 0);
        out.save();
        out.beginPath(); out.rect(v.x, v.y, v.w, v.h); out.clip();
        out.imageSmoothingQuality = 'medium';
        if (level && v.h < CODES) out.drawImage(tile, v.x, v.y, v.w, v.h);
        else if (level) {
          // Stretch up without blending first: one bright row must not fade into its empty neighbors.
          tall.width = width; tall.height = v.h; tallCtx.imageSmoothingEnabled = false;
          tallCtx.drawImage(tile, 0, 0, width, v.h);
          out.drawImage(tall, v.x, v.y, v.w, v.h);
        } else {
          // Neutral sits in the middle of bin 128. Drawn over itself nudged, so single bins stay visible.
          const w = v.w * dotScale, bin = w / BINS, left = v.x + (v.w - w) / 2 - bin / 2, top = v.y + (v.h - w) / 2 + bin / 2, d = .6 * ratio;
          for (const [dx, dy] of [[-d, 0], [d, 0], [0, -d], [0, d]]) out.drawImage(tile, left + dx, top + dy, w, w);
        }
        out.restore();
      }
    },
    clear() { grid = null; },
    timed(work) { work(); },
    destroy() { work.width = tile.width = tall.width = 0; tiles.clear(); },
  };
}

function columnsOf({across, down, columns}) {
  const share = new Float32Array(columns);
  for (let i = 0; i < across; i++) share[i * columns / across | 0] += down;
  return share;
}
