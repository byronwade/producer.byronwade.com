// Every word in a film is drawn here, so that each one is measured and can be checked.
import { fade } from './kit.js';

const FACES = { sans: 'Film Sans', mono: 'Film Mono' };
export const CAP = .727; // The height of a capital, as a share of the type size.

// Letters of these scripts stand alone. All others join, stack or change shape beside each other, so they move as one piece.
const LOOSE = /^[\p{Script=Latin}\p{Script=Greek}\p{Script=Cyrillic}\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}\p{Script=Hangul}\p{Script=Common}\p{Script=Inherited}]*$/u;
const BACKWARD = /^[^\p{L}]*[\p{Script=Arabic}\p{Script=Hebrew}\p{Script=Syriac}\p{Script=Thaana}\p{Script=Nko}]/u;
// Written without spaces between words.
const UNSPACED = /[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}\p{Script=Thai}\p{Script=Lao}\p{Script=Khmer}\p{Script=Myanmar}]/u;
const cut = (text, by) => [...new Intl.Segmenter(undefined, { granularity: by }).segment(text)].map(s => s.segment);

export class Text {
  /** `u` is the size of the frame, so that a half-size preview is spaced like the full film. */
  constructor(u = 1) { this.u = u; this.paint = true; this.items = []; this.outer = null; }

  font(g, o, text = '') {
    const face = o.face ?? 'sans';
    g.font = `${Math.round(o.weight ?? 600)} ${o.size}px "${FACES[face]}"`;
    // Given back rather than read from the canvas, which can answer with an empty string when there is none.
    const gap = LOOSE.test(text) ? (o.track ?? (face === 'mono' ? 0 : o.size > 60 * this.u ? -.035 : -.012)) * o.size : 0;
    g.letterSpacing = `${gap.toFixed(3)}px`;
    g.direction = BACKWARD.test(text) ? 'rtl' : 'ltr';
    g.textBaseline = 'alphabetic';
    g.textAlign = 'left';
    return gap;
  }
  /** The width of a line, and how far it rises above and hangs below the line it stands on. */
  measure(g, text, o) {
    g.save();
    const gap = this.font(g, o, text), m = g.measureText(text), w = m.width - gap;
    g.restore();
    return { w, up: m.actualBoundingBoxAscent, down: Math.max(0, m.actualBoundingBoxDescent) };
  }
  width(g, text, o) { return this.measure(g, text, o).w; }
  /** The largest size, up to `o.size`, at which every line fits the width. */
  fit(g, lines, width, o) {
    const at = size => Math.min(size, size * width / Math.max(1, ...[].concat(lines).map(l => this.width(g, l, { ...o, size }))));
    // Small type is spaced more loosely than large type, so the answer is measured once more at its own size.
    return at(at(o.size));
  }
  /**
   * Words set as large as `width` by `high` allows, in up to `rows` even lines. Fewer lines win unless another makes the
   * type clearly larger. Everything given is always shown.
   */
  block(g, text, width, o, { rows = 2, high = Infinity, lead = 1 } = {}) {
    const parts = text.trim().split(/\s+/).flatMap(word => (UNSPACED.test(word) ? cut(word, 'word') : [word]).map((p, i) => ({ p, gap: i ? '' : ' ' })));
    const set = room => parts.reduce((lines, { p, gap }) => {
      const longer = lines.length ? lines.at(-1) + gap + p : p;
      if (lines.length && this.width(g, longer, o) <= room) lines[lines.length - 1] = longer; else lines.push(p);
      return lines;
    }, []);
    let best = null;
    for (let n = 1; n <= Math.min(rows, parts.length); n++) {
      // The narrowest room that still holds the words in n lines gives the most even lines.
      let low = 0, wide = this.width(g, text, o) + 1;
      for (let i = 0; i < 14; i++) { const mid = (low + wide) / 2; if (set(mid).length > n) low = mid; else wide = mid; }
      const lines = set(wide), size = Math.min(this.fit(g, lines, width, o), high / (lines.length * lead));
      if (!best || size > best.size * 1.12) best = { ...o, lines, size };
    }
    return best;
  }

  /** Where a line begins. `room` is the width it may use: a script that reads from the right starts at the right of it. */
  start(text, o, w) {
    if (o.room && BACKWARD.test(text)) return o.x + o.room - w;
    return o.x - (o.align === 'center' ? w / 2 : o.align === 'right' ? w : 0);
  }

  /** One line of type. `shown` below 1 slides it up from behind an edge at its own foot. */
  line(g, text, o) {
    if (!text) return;
    const shown = o.shown ?? 1, alpha = o.alpha ?? 1, m = this.measure(g, text, o), x = this.start(text, o, m.w);
    this.note(g, text, o, x, m, shown, alpha);
    if (this.paint && shown > 0 && alpha > 0) {
      g.save();
      this.font(g, o, text);
      let y = o.y;
      if (shown < 1) {
        g.beginPath();
        g.rect(x - o.size, o.y - o.size * .98, m.w + o.size * 2, o.size * 1.24);
        g.clip();
        y += (1 - shown) * o.size * 1.24;
      }
      g.fillStyle = alpha < 1 ? fade(o.color, alpha) : o.color;
      g.fillText(text, x, y);
      g.restore();
    }
    return m.w;
  }

  /**
   * A line whose letters move on their own. `each(i, n)` gives { dy, weight, shown }. With `roof`, nothing is drawn
   * above the line's own row, so letters on their way down do not cross the words over them.
   */
  letters(g, text, o, each) {
    const all = LOOSE.test(text) ? cut(text, 'grapheme') : [text], poses = all.map((_, i) => each(i, all.length)), m = this.measure(g, text, o);
    g.save();
    const widths = all.map((c, i) => {
      const gap = this.font(g, { ...o, weight: poses[i].weight ?? o.weight }, text), next = all[i + 1];
      // Keep the pair spacing the type designer drew.
      return next ? g.measureText(c + next).width - g.measureText(next).width : g.measureText(c).width - gap;
    });
    const w = widths.reduce((a, b) => a + b, 0);
    let x = this.start(text, o, w);
    this.note(g, text, o, x, { ...m, w }, Math.min(...poses.map(p => p.shown ?? 1)), o.alpha ?? 1);
    if (this.paint) {
      if (o.roof) {
        g.beginPath();
        g.rect(x - o.size, o.y - Math.max(m.up + 1, o.size * .76), w + o.size * 2, o.size * 3);
        g.clip();
      }
      all.forEach((c, i) => {
        const p = poses[i];
        if ((p.shown ?? 1) > 0 && c !== ' ') {
          this.font(g, { ...o, weight: p.weight ?? o.weight }, text);
          g.fillStyle = o.color;
          g.fillText(c, x, o.y + (p.dy ?? 0));
        }
        x += widths[i];
      });
    }
    g.restore();
    return w;
  }

  /** Words on a solid strip, for places where the picture behind could be anything. */
  plate(g, text, o) {
    const w = this.width(g, text, o), px = o.size * PAD, x = o.align === 'right' ? o.x - w - px * 2 : o.x, open = o.shown ?? 1;
    if (open <= 0) return;
    const strip = [x, o.y - o.size * 1.06, (w + px * 2) * Math.min(1, open * 1.35), o.size * 1.46];
    g.fillStyle = o.plate;
    g.save();
    g.beginPath();
    g.rect(...strip);
    g.clip();
    g.fill();
    this.line(g, text, { ...o, x: x + px, align: 'left', shown: Math.max(0, open * 1.5 - .5), strip });
    g.restore();
  }

  /** Where four corners of a box land in the finished picture. */
  corners(g, x, y, w, h) {
    const m = g.getTransform(), all = [[x, y], [x + w, y], [x + w, y + h], [x, y + h]].map(([a, b]) => [m.a * a + m.c * b + m.e, m.b * a + m.d * b + m.f]);
    return this.outer ? all.map(this.outer) : all;
  }
  note(g, text, o, x, m, shown, alpha) {
    if (o.role === 'art') return;
    // `core` runs from the foot of the letters to the height of a capital. Tight lines may touch outside it, never inside.
    const core = this.corners(g, x, o.y - CAP * o.size, m.w, CAP * o.size), high = Math.min(Math.max(m.up, CAP * o.size), o.size * 1.2);
    this.items.push({
      text, small: o.role === 'small', ...around(this.corners(g, x, o.y - high, m.w, high + m.down)), core, over: o.strip ? this.corners(g, ...o.strip) : core,
      cap: Math.hypot(core[3][0] - core[0][0], core[3][1] - core[0][1]), shown, alpha, color: o.color,
    });
  }
  /** Words that are part of an object, such as a label on a box, given by where their corners land. */
  object(text, corners) {
    this.items.push({ text, object: true, ...around(corners), core: corners, over: corners, cap: 0, shown: 1, alpha: 1 });
  }
}
/** The space at each end of a strip, as a share of the type size. */
export const PAD = .42;
const around = c => { const xs = c.map(p => p[0]), ys = c.map(p => p[1]); return { x0: Math.min(...xs), y0: Math.min(...ys), x1: Math.max(...xs), y1: Math.max(...ys) }; };
