// BT.709 maths shared by both engines. Everything is counted in 8-bit code
// values, so changing the range only changes scales and limits, never the counts.
export const CHANNELS = ['luma', 'red', 'green', 'blue'];
export const COLUMNS = 512;
export const CODES = 256;
export const CHROMA_BINS = 256;
export const CHROMA_GAIN = 208;   // bins for a full 0-1 swing of Cb or Cr
export const RANGES = {
  full: {black: 0, white: 255},
  limited: {black: 16, white: 235},
};

export const percent = (code, range) => (code - range.black) * 100 / (range.white - range.black);

// R'G'B' in 0-1 to Cb and Cr in -0.5 to 0.5.
export function chroma([r, g, b]) {
  const y = .2126 * r + .7152 * g + .0722 * b;
  return [(b - y) / 1.8556, (r - y) / 1.5748];
}

export const TARGETS = [
  ['R', 'Red', [1, 0, 0]], ['Yl', 'Yellow', [1, 1, 0]], ['G', 'Green', [0, 1, 0]],
  ['Cy', 'Cyan', [0, 1, 1]], ['B', 'Blue', [0, 0, 1]], ['Mg', 'Magenta', [1, 0, 1]],
].map(([label, name, rgb]) => ({label, name, at: chroma(rgb)}));

// The usual guide line, 123 degrees anticlockwise from +Cb. A guide, not a rule.
export const SKIN_ANGLE = 123;

// The sample grid. Each sample is one untouched source pixel from its own cell.
export function sampling(width, height, everyPixel) {
  const columns = Math.min(width, COLUMNS);
  return everyPixel ? {columns, across: width, down: height} : {columns, across: columns, down: Math.min(height, 512)};
}

// The processor lets the browser shrink the picture on an even grid, which a fine pattern could line up with.
// A prime count that is not close to dividing the size drifts across any such pattern instead.
const PRIMES = [521, 509, 499, 487, 479], ROWS = [251, 241, 239, 233, 229];
export function primeSampling(width, height, everyPixel) {
  const pick = (size, primes) => size <= primes[0] ? size
    : primes.find(p => Math.min(size % p, p - size % p) >= 8) ?? primes.at(-1);
  if (everyPixel) return sampling(width, height, true);
  const across = pick(width, PRIMES);
  return {columns: across, across, down: pick(height, ROWS)};
}

// Standard-definition NTSC, PAL, Display P3 and BT.2020 primaries to BT.709, in linear light, row by row, named as
// VideoFrame names them. Browsers show these videos converted but can hand over the unconverted pixels.
export const TO_709 = {
  smpte170m: [[0.939542, 0.050181, 0.010277], [0.017772, 0.965793, 0.016435], [-0.001622, -0.00437, 1.005991]],
  bt470bg: [[1.044043, -0.044043, 0.0], [0.0, 1.0, 0.0], [0.0, 0.011793, 0.988207]],
  smpte432: [[1.22494, -0.22494, 0.0], [-0.042057, 1.042057, 0.0], [-0.019638, -0.078636, 1.098274]],
  bt2020: [[1.660491, -0.587641, -0.07285], [-0.12455, 1.1329, -0.008349], [-0.018151, -0.100579, 1.11873]],
};
export const linear = v => v <= .04045 ? v / 12.92 : ((v + .055) / 1.055) ** 2.4;
export const encoded = v => v < 0 ? -encoded(-v) : v <= .0031308 ? v * 12.92 : 1.055 * v ** (1 / 2.4) - .055;

// A grade is the 20 numbers of an SVG feColorMatrix, as an array or as its values text. The picture is opaque, so the
// alpha column is one more offset. Returns null when there is nothing to do.
export function readGrade(values) {
  if (values === null || values === undefined || values === '') return null;
  const m = typeof values === 'string' ? values.trim().split(/[\s,]+/).map(Number) : Array.from(values);
  if (m.length !== 20 || !m.every(Number.isFinite)) throw Error('A grade needs the 20 numbers of a color matrix.');
  const rows = [0, 5, 10].map(i => m.slice(i, i + 3)), add = [0, 5, 10].map(i => m[i + 3] + m[i + 4]);
  const same = rows.flat().every((n, i) => n === (i % 4 ? 0 : 1)) && add.every(n => n === 0);
  return same ? null : {rows: rows.flat(), add};
}

// How strongly a trace is drawn for the share of pixels behind it. Logarithmic and never below half, so a small
// highlight stays visible. Brightness bends the curve without moving its top.
export const GLOW = {floor: .5, level: 15, dot: 18};
export const glow = (share, slope, brightness) => Math.min(1, Math.max(GLOW.floor, 1 + Math.log(share) / slope)) ** (1 / brightness);
