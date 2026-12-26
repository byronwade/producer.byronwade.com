// Three-dimensional shots: one shared renderer, a photo-studio light set and hand-built shapes.
import { lerp, clamp, rgb, board, mix } from './kit.js';

const T = self.sceneKit;
let shared = null;
/** One renderer for the whole film. Drawing is by the processor or the card, whichever the browser was given. */
function renderer(W, H) {
  if (!shared) {
    const canvas = new OffscreenCanvas(W, H);
    shared = new T.WebGLRenderer({ canvas, alpha: true, antialias: true, preserveDrawingBuffer: true, powerPreference: 'low-power' });
    shared.setPixelRatio(1);
    shared.shadowMap.enabled = true;
    shared.shadowMap.type = T.PCFSoftShadowMap;
    shared.toneMapping = 7; // Neutral: brand colors stay the color they were given.
    shared.setClearColor(0, 0);
  }
  const size = shared.getSize(new T.Vector2());
  if (size.x !== W || size.y !== H) shared.setSize(W, H, false);
  return shared;
}
export function device() {
  const gl = shared?.getContext();
  const info = gl?.getExtension('WEBGL_debug_renderer_info');
  return gl ? gl.getParameter(info ? info.UNMASKED_RENDERER_WEBGL : gl.RENDERER) : null;
}

/** A room of large soft lamps, seen only as reflections. */
function studio(tint) {
  const w = 256, h = 128, data = new Float32Array(w * h * 4), [r, g, b] = rgb(tint).map(v => (v / 255) ** 2.2);
  const lamp = (x, y, cx, cy, hw, hh, soft) => {
    let dx = Math.abs(x - cx); dx = Math.min(dx, 1 - dx);
    return clamp((hw - dx) / soft + .5) * clamp((hh - Math.abs(y - cy)) / soft + .5);
  };
  for (let j = 0; j < h; j++) for (let i = 0; i < w; i++) {
    const x = i / w, y = j / h; // y is 0 overhead only after the flip below
    const sky = lerp(.62, .2, y), key = 7 * lamp(x, y, .62, .3, .085, .15, .02), strip = 5 * lamp(x, y, .93, .4, .018, .27, .012);
    const top = 3.4 * lamp(x, y, .3, .1, .2, .05, .04), floor = y > .55 ? .5 * (y - .55) : 0;
    const at = ((h - 1 - j) * w + i) * 4;
    data[at] = sky + key + strip + top + floor * r * 2;
    data[at + 1] = sky + key * .97 + strip * 1.02 + top + floor * g * 2;
    data[at + 2] = sky * 1.03 + key * .92 + strip * 1.06 + top + floor * b * 2;
    data[at + 3] = 1;
  }
  const map = new T.Texture({ width: w, height: h, data });
  Object.assign(map, { isDataTexture: true, mapping: 303, type: 1015, format: 1023, magFilter: T.LinearFilter, minFilter: T.LinearFilter, generateMipmaps: false, flipY: false, colorSpace: T.LinearSRGBColorSpace, needsUpdate: true });
  return map;
}

export class Space {
  constructor(s, { lens = 26, shade = .3, floor = true } = {}) {
    this.s = s;
    this.scene = new T.Scene();
    this.camera = new T.PerspectiveCamera(lens, s.W / s.H, .1, 200);
    this.scene.environment = studio(s.ground);
    this.scene.environmentIntensity = .85;
    const key = this.key = new T.DirectionalLight('#fff4e6', 2.1);
    key.position.set(-5, 9, 7);
    key.castShadow = true;
    key.shadow.mapSize.set(2048, 2048);
    Object.assign(key.shadow.camera, { left: -7, right: 7, top: 7, bottom: -7, near: 1, far: 30 });
    key.shadow.radius = 7;
    key.shadow.bias = -.0004;
    key.shadow.normalBias = .02;
    this.scene.add(key, key.target);
    if (floor) {
      const plane = new T.Mesh(new T.PlaneGeometry(80, 80), new T.ShadowMaterial({ opacity: shade }));
      plane.material.color = new T.Color(mix(s.c.ink, s.ground, .12));
      plane.rotation.x = -Math.PI / 2;
      plane.receiveShadow = true;
      this.scene.add(plane);
    }
  }
  /** Soft dark where something touches the floor. */
  contact(w, d, strength = .5) {
    const { canvas, g } = board(256, 256), [r, gg, b] = rgb(mix(this.s.c.ink, this.s.ground, .08));
    const fall = g.createRadialGradient(128, 128, 6, 128, 128, 126);
    for (let i = 0; i <= 8; i++) fall.addColorStop(i / 8, `rgba(${r},${gg},${b},${strength * (1 - i / 8) ** 2.2})`);
    g.fillStyle = fall;
    g.fillRect(0, 0, 256, 256);
    const map = new T.CanvasTexture(canvas);
    map.colorSpace = T.SRGBColorSpace;
    const m = new T.Mesh(new T.PlaneGeometry(w, d), new T.MeshBasicMaterial({ map, transparent: true, depthWrite: false, toneMapped: false }));
    m.rotation.x = -Math.PI / 2;
    m.position.y = .004;
    m.renderOrder = -1;
    return m;
  }
  /** Place the camera on a circle around a point. Angles are in degrees. */
  look({ turn = 0, rise = 8, away = 12, at = [0, 2, 0], roll = 0, shift = [0, 0] }) {
    const a = turn * Math.PI / 180, b = rise * Math.PI / 180, c = this.camera;
    c.position.set(at[0] + Math.sin(a) * Math.cos(b) * away, at[1] + Math.sin(b) * away, at[2] + Math.cos(a) * Math.cos(b) * away);
    c.up.set(Math.sin(roll), Math.cos(roll), 0);
    c.lookAt(...at);
    // Slide the finished picture so the subject can sit off center without being skewed.
    c.setViewOffset(this.s.W, this.s.H, -shift[0] * this.s.W, -shift[1] * this.s.H, this.s.W, this.s.H);
    c.updateMatrixWorld();
  }
  draw(g) {
    const r = renderer(this.s.W, this.s.H);
    r.toneMappingExposure = 1;
    r.render(this.scene, this.camera);
    g.drawImage(r.domElement, 0, 0);
  }
  /** Where a point in the scene lands in the picture. */
  spot(point) {
    const v = point.clone().project(this.camera);
    return [(v.x + 1) / 2 * this.s.W, (1 - v.y) / 2 * this.s.H];
  }
}

function geometry(points, normals, faces, uvs) {
  const g = new T.BufferGeometry();
  g.setAttribute('position', new T.Float32BufferAttribute(points, 3));
  g.setAttribute('normal', new T.Float32BufferAttribute(normals, 3));
  if (uvs) g.setAttribute('uv', new T.Float32BufferAttribute(uvs, 2));
  g.setIndex(faces);
  return g;
}

/** A flat body with round corners and a soft edge, like a phone or a recorder. */
export function slab(w, h, d, corner, edge = .04) {
  edge = Math.min(edge, d / 2 - 1e-4, corner - 1e-4);
  const around = [], arc = 14, round = 6, r = corner - edge, x = w / 2 - corner, y = h / 2 - corner;
  for (let q = 0; q < 4; q++) for (let i = 0; i <= arc; i++) {
    const a = (q + i / arc) * Math.PI / 2, nx = Math.cos(a), ny = Math.sin(a);
    around.push([(q === 0 || q === 3 ? x : -x) + nx * r, (q < 2 ? y : -y) + ny * r, nx, ny]);
  }
  const rings = [], n = around.length, p = [], m = [], uv = [], f = [];
  for (const side of [-1, 1]) for (let i = 0; i <= round; i++) {
    const a = (side < 0 ? -1 + i / round : i / round) * Math.PI / 2;
    rings.push([Math.cos(a), Math.sin(a), side * (d / 2 - edge) + Math.sin(a) * edge]);
  }
  const put = (a, b, c, nx, ny, nz) => { p.push(a, b, c); m.push(nx, ny, nz); uv.push(a / w + .5, b / h + .5); return p.length / 3 - 1; };
  for (const [k, nz, z] of rings) for (const [ax, ay, nx, ny] of around) put(ax + nx * edge * k, ay + ny * edge * k, z, nx * k, ny * k, nz);
  for (let j = 0; j < rings.length - 1; j++) for (let i = 0; i < n; i++) {
    const a = j * n + i, b = j * n + (i + 1) % n;
    f.push(a, b, b + n, a, b + n, a + n);
  }
  for (const side of [-1, 1]) {
    const z = side * d / 2, mid = put(0, 0, z, 0, 0, side), first = p.length / 3;
    for (const [ax, ay] of around) put(ax, ay, z, 0, 0, side);
    for (let i = 0; i < n; i++) { const a = first + i, b = first + (i + 1) % n; side > 0 ? f.push(mid, a, b) : f.push(mid, b, a); }
  }
  return geometry(p, m, f, uv);
}

/** Spin an outline of [radius, height] points around the upright axis. Corners stay sharp where asked. */
export function lathe(outline, around = 96) {
  const p = [], m = [], uv = [], f = [];
  let row = 0;
  for (let i = 0; i < outline.length - 1; i++) {
    const [r0, y0] = outline[i], [r1, y1] = outline[i + 1], long = Math.hypot(r1 - r0, y1 - y0) || 1;
    const flat = [(y1 - y0) / long, -(r1 - r0) / long];
    const bend = (a, b) => { // Share a normal between neighbors unless the corner is sharp.
      if (!a || !b) return flat;
      const l = Math.hypot(b[0] - a[0], b[1] - a[1]) || 1, other = [(b[1] - a[1]) / l, -(b[0] - a[0]) / l];
      if (other[0] * flat[0] + other[1] * flat[1] < .8) return flat;
      const x = other[0] + flat[0], y = other[1] + flat[1], k = Math.hypot(x, y);
      return [x / k, y / k];
    };
    const ends = [[r0, y0, bend(outline[i - 1], outline[i])], [r1, y1, bend(outline[i + 1], outline[i + 2])]];
    for (const [r, y, [nr, ny]] of ends) for (let j = 0; j <= around; j++) {
      const a = j / around * Math.PI * 2;
      p.push(Math.sin(a) * r, y, Math.cos(a) * r);
      m.push(Math.sin(a) * nr, ny, Math.cos(a) * nr);
      uv.push(j / around, (y - outline[0][1]) / ((outline.at(-1)[1] - outline[0][1]) || 1));
    }
    for (let j = 0; j < around; j++) {
      const a = row + j, b = row + around + 1 + j;
      f.push(a, a + 1, b + 1, a, b + 1, b);
    }
    row += (around + 1) * 2;
  }
  return geometry(p, m, f, uv);
}
/** A disc or knob with softened rims, standing on its base. */
export const drum = (r, h, edge = .03, around = 96) => {
  const out = [[0, 0], [r - edge, 0]], n = 5;
  for (let i = 0; i <= n; i++) { const a = i / n * Math.PI / 2; out.push([r - edge + Math.sin(a) * edge, edge - Math.cos(a) * edge]); }
  for (let i = 0; i <= n; i++) { const a = i / n * Math.PI / 2; out.push([r - edge + Math.cos(a) * edge, h - edge + Math.sin(a) * edge]); }
  out.push([0, h]);
  return lathe(out, around);
};

export function finish(color, { rough = .5, metal = 0, map = null, glow = null, env = 1 } = {}) {
  const m = new T.MeshStandardMaterial({ color, roughness: rough, metalness: metal, map, envMapIntensity: env });
  if (glow) { m.emissive = new T.Color('#fff'); m.emissiveMap = glow; m.emissiveIntensity = .8; }
  return m;
}
export function part(shape, material, x = 0, y = 0, z = 0, parent = null) {
  const m = new T.Mesh(shape, material);
  m.position.set(x, y, z);
  m.castShadow = m.receiveShadow = true;
  parent?.add(m);
  return m;
}
/** Many copies of one shape at [x, y, z] points. */
export function many(shape, material, points, parent) {
  const m = new T.InstancedMesh(shape, material, points.length), place = new T.Matrix4();
  points.forEach((p, i) => m.setMatrixAt(i, place.makeTranslation(...p)));
  m.receiveShadow = true;
  parent?.add(m);
  return m;
}
export function picture(canvas) {
  const map = new T.CanvasTexture(canvas);
  map.colorSpace = T.SRGBColorSpace;
  map.anisotropy = 8;
  return map;
}
export const kit = T;
