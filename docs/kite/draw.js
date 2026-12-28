/* Kite, drawn by the app's own quick preview (shot-desk.js): a few shared shapes, one light setup, no library. */
const { PI, sin, cos, min, max, hypot, atan2, abs } = Math, rad = x => x * PI / 180, clamp = (n, a, b) => min(b, max(a, n));
const add = (a, b) => [a[0] + b[0], a[1] + b[1], a[2] + b[2]], sub = (a, b) => [a[0] - b[0], a[1] - b[1], a[2] - b[2]], mul = (a, v) => [v[0] * a, v[1] * a, v[2] * a], dot = (a, b) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
const cross = ([a, b, c], [x, y, z]) => [b * z - c * y, c * x - a * z, a * y - b * x], norm = p => mul(1 / (hypot(p[0], p[1], p[2]) || 1), p), within = (a, t) => [a[0] * cos(t) + a[2] * sin(t), a[1], a[2] * cos(t) - a[0] * sin(t)];
const rotate = ([x, y, z], [a, b, c]) => { const Y = y * cos(a) - z * sin(a), Z = z * cos(a) + y * sin(a), X = x * cos(b) + Z * sin(b); return [X * cos(c) - Y * sin(c), X * sin(c) + Y * cos(c), Z * cos(b) - x * sin(b)]; };
const rgb = h => new Float32Array([1, 3, 5].map(n => parseInt(h.slice(n, n + 2), 16) / 255));
const WHITE = '#fdf1dc', GLOW = '#d1f8ee', INK = '#142332', DARK = '#263543', SLATE = '#637481', ZERO = [0, 0, 0];
const SHADE = rgb('#fff5ec'), WARM = rgb('#def2ff'), ROT = new Float32Array(9);

const prepared = new WeakMap();
function prepareTracks(v) {
  const bones = Object.create(null);
  for (const k of v.keys || []) {
    if (k.angle == null) continue;
    const id = `${k.bone}:${k.axis || 'z'}`;
    (bones[id] ||= []).push(k);
  }
  for (const id in bones) bones[id].sort((a, b) => a.frame - b.frame);
  const face = Object.create(null), rawFace = v.face || [];
  for (const prop of ['blink', 'open', 'round', 'smile']) {
    face[prop] = rawFace.filter(k => k[prop] != null).sort((a, b) => a.frame - b.frame);
  }
  const track = v.track?.length ? [0, 1, 2].map(i => v.track.filter(x => x.target?.[i] != null).map(x => ({ frame: x.frame, v: x.target[i], curve: x.curve })).sort((a, b) => a.frame - b.frame)) : null;
  const out = { bones, face, track };
  prepared.set(v, out);
  return out;
}

/** The value of a pre-sorted key track at a frame. */
function sample(all, key, f, otherwise = 0) {
  if (!all || !all.length) return otherwise;
  if (f <= all[0].frame) return all[0][key];
  for (let i = 1; i < all.length; i++) {
    const l = all[i - 1], r = all[i]; if (r.frame < f) continue; if (r.frame === f) return r[key];
    let t = (f - l.frame) / (r.frame - l.frame); if (l.curve === 'hold') t = 0; else if (l.curve !== 'linear') t = t * t * (3 - 2 * t); return l[key] + (r[key] - l[key]) * t;
  }
  return all[all.length - 1][key];
}

const VERTEX = `#version 300 es
layout(location=0) in vec3 p;layout(location=1) in vec3 normal;uniform mat3 rot;uniform vec3 pos,size,eye,right,up,front;uniform float focal,wide;out vec3 n,view;
void main(){vec3 w=pos+rot*(size*p);n=normalize(rot*(normal/size));view=eye-w;vec3 q=w-eye;float z=dot(q,front);gl_Position=vec4(dot(q,right)*focal*wide,dot(q,up)*focal*16./9.,z-.29,z);}`;
const PIXEL = `#version 300 es
precision highp float;in vec3 n,view;uniform vec3 base,shade,warm;uniform float metal,rough,power;out vec4 pixel;
void main(){vec3 N=normalize(n);vec3 V=normalize(view);N=dot(N,V)<0.?-N:N;vec3 L=normalize(vec3(-.5,-.62,.7));vec3 R=reflect(-V,N);
float rim=pow(1.-max(dot(N,V),0.),3.);float key=max(0.,dot(N,L));float spec=pow(max(0.,dot(N,normalize(L+V))),mix(122.,7.,rough));
vec3 b=base*base;vec3 soft=b*(.16+.63*key*shade+.31*max(0.,dot(N,normalize(vec3(1.,-.5,.5))))*warm);
float refl=.06+smoothstep(-.25,.02,R.z)*.92-smoothstep(.21,.5,R.z)*.7;vec3 surface=mix(soft,b*(refl+.2),metal);
vec3 highlights=spec*mix(vec3(.63),vec3(1.),metal)+rim*.2*warm+smoothstep(.85,1.,dot(N,normalize(vec3(.9,.62,.93))))*.54*warm;
pixel=vec4(sqrt(max((surface+highlights)*power,vec3(0.))),1.);}`;

export function kite(canvas) {
  const gl = canvas.getContext('webgl2', { alpha: true, antialias: true, powerPreference: 'low-power' }); if (!gl) return null;
  const u = {}, shape = {}, colors = new Map([[WHITE, rgb(WHITE)], [GLOW, rgb(GLOW)], [INK, rgb(INK)], [DARK, rgb(DARK)], [SLATE, rgb(SLATE)]]);
  let program, eye, right, up, front, focal, wide;
  const surface = (cols, rows, f, verts = [], idx = []) => {
    const base = verts.length / 6, stride = rows + 1;
    for (let x = 0; x <= cols; x++) for (let y = 0; y <= rows; y++) verts.push(...f(x / cols, y / rows));
    for (let x = 0; x < cols; x++) for (let y = 0; y < rows; y++) {
      const a = base + x * stride + y, b = a + stride, c = b + 1, d = a + 1;
      idx.push(a, b, c, a, c, d);
    }
    return { verts, idx };
  };
  const mesh = ({ verts, idx }) => {
    const vao = gl.createVertexArray(); gl.bindVertexArray(vao);
    gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer()); gl.bufferData(gl.ARRAY_BUFFER, new Float32Array(verts), gl.STATIC_DRAW);
    gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, gl.createBuffer()); gl.bufferData(gl.ELEMENT_ARRAY_BUFFER, new Uint16Array(idx), gl.STATIC_DRAW);
    for (const i of [0, 1]) { gl.enableVertexAttribArray(i); gl.vertexAttribPointer(i, 3, gl.FLOAT, false, 24, i * 12); }
    return { vao, count: idx.length };
  };
  function init() {
    program = gl.createProgram(); for (const [type, text] of [[gl.VERTEX_SHADER, VERTEX], [gl.FRAGMENT_SHADER, PIXEL]]) { const s = gl.createShader(type); gl.shaderSource(s, text); gl.compileShader(s); gl.attachShader(program, s); }
    gl.linkProgram(program); if (!gl.getProgramParameter(program, gl.LINK_STATUS)) return false; gl.useProgram(program);
    for (const k of ['pos', 'rot', 'size', 'eye', 'right', 'up', 'front', 'focal', 'wide', 'base', 'shade', 'warm', 'metal', 'rough', 'power']) u[k] = gl.getUniformLocation(program, k);
    gl.uniform3fv(u.shade, SHADE); gl.uniform3fv(u.warm, WARM); gl.uniform1f(u.power, 1);
    shape.sphere = mesh(surface(14, 8, (a, b) => { a *= 2 * PI; b = (b - .5) * PI; const n = [cos(b) * cos(a), cos(b) * sin(a), sin(b)]; return [...mul(.5, n), ...n]; }));
    for (const [k, r] of [['box', .085], ['soft', .27]]) {
      const verts = [], idx = [];
      for (let face = 0; face < 6; face++) surface(4, 4, (a, b) => { const p = face < 2 ? [0, a - .5, b - .5] : face < 4 ? [a - .5, 0, b - .5] : [a - .5, b - .5, 0]; p[face >> 1] = face % 2 ? .5 : -.5; const core = p.map(x => clamp(x, -.5 + r, .5 - r)), n = norm(sub(p, core)); return [...add(core, mul(r, n)), ...n]; }, verts, idx);
      shape[k] = mesh({ verts, idx });
    }
    const ring = [[0, -.5, 0, -1], [.5, -.5, 0, -1], [.5, -.5, 1, 0], [.5, .5, 1, 0], [.5, .5, 0, 1], [0, .5, 0, 1]];
    shape.tube = mesh(surface(16, 5, (a, b) => { a *= 2 * PI; const [r, z, q, n] = ring[Math.round(b * 5)]; return [r * cos(a), r * sin(a), z, q * cos(a), q * sin(a), n]; }));
    gl.enable(gl.DEPTH_TEST); gl.depthFunc(gl.LEQUAL); return true;
  }
  if (!init()) return null;
  function object(kind, pos, size, color, rot = ZERO, metal = .18, rough = .37) {
    let col = colors.get(color); if (!col) { col = rgb(color); colors.set(color, col); }
    const m = shape[kind] || shape.box;
    const rx = rotate([1, 0, 0], rot), ry = rotate([0, 1, 0], rot), rz = rotate([0, 0, 1], rot);
    ROT[0] = rx[0]; ROT[1] = rx[1]; ROT[2] = rx[2]; ROT[3] = ry[0]; ROT[4] = ry[1]; ROT[5] = ry[2]; ROT[6] = rz[0]; ROT[7] = rz[1]; ROT[8] = rz[2];
    gl.uniform3fv(u.pos, pos); gl.uniform3fv(u.size, size); gl.uniform3fv(u.base, col); gl.uniformMatrix3fv(u.rot, false, ROT); gl.uniform1f(u.metal, metal); gl.uniform1f(u.rough, rough);
    gl.bindVertexArray(m.vao); gl.drawElements(gl.TRIANGLES, m.count, gl.UNSIGNED_SHORT, 0);
  }
  function actor(v, tracks, f, t, pose) {
    const C = v.color, A = v.accent, { bones, face } = tracks;
    const has = (bone, axis = 'z') => !!bones[`${bone}:${axis}`]?.length;
    const angle = (bone, or) => -rad(sample(bones[`${bone}:z`], 'angle', f, or));
    const other = (bone, axis, or) => rad(sample(bones[`${bone}:${axis}`], 'angle', f, or));
    const torso = angle('chest', pose[5]), head = torso + angle('head', pose[7]), spin = rad(pose[3]), delta = pose.slice(0, 3), tilt = other('head', 'x', pose[8]), yaw = other('head', 'y', pose[9]), pitch = other('chest', 'x', pose[6]), hips = [0, 0, .78];
    const global = p => add(delta, rotate(p, [0, 0, spin])), pivot = (p, loc, a) => add(p, rotate(within(loc, a), [pitch, 0, 0])); let isHead = false;
    const part = (kind, p, size, color, rot = 0, m = .14) => object(kind, global(p), size, color, [isHead ? pitch + tilt : 0, rot, spin + (isHead ? yaw : 0)], m, .3), globe = (p, r, c) => part('sphere', p, [r * 2, r * 2, r * 2], c);
    const center = p => pivot(hips, p, torso), neck = center([0, 0, .79]), skull = p => add(neck, rotate(within(p, head), [pitch + tilt, 0, yaw]));
    part('sphere', hips, [.62, .444, .288], DARK); part('soft', center([0, 0, .4]), [.718, .505, .692], C, torso); part('box', center([0, -.248, .407]), [.439, .07, .36], WHITE, torso); part('sphere', center([0, -.285, .41]), [.19, .036, .19], INK); part('sphere', center([0, -.302, .41]), [.135, .025, .135], A); part('box', center([0, -.012, .113]), [.56, .426, .07], A, torso); part('sphere', neck, [.38, .37, .29], DARK);
    isHead = true; part('soft', skull([0, 0, .433]), [1.025, .708, .764], WHITE, head); part('box', skull([0, -.273, .424]), [.941, .109, .61], C, head); part('soft', skull([0, -.302, .43]), [.895, .202, .552], INK, head, .48); part('box', skull([0, -.13, .075]), [.45, .314, .083], A, head);
    const ant = skull([0, 0, .69]), sway = head + angle('antenna', pose[10]); part('tube', pivot(ant, [0, 0, .158], sway), [.05, .05, .32], DARK, sway); globe(pivot(ant, [0, 0, .33], sway), .075, A);
    const blink = sample(face.blink, 'blink', f, max(0, 1 - min(abs(t - .33), abs(t - .84)) * 26)), mouth = sample(face.open, 'open', f, 0), round = sample(face.round, 'round', f, 0), smile = sample(face.smile, 'smile', f, v.smile ?? .75);
    if (!smile || mouth > .28) part('sphere', skull([0, -.41, .31]), [.193 - round * .081, .036, .046 + .1 * mouth], A, head);
    else {
      const lift = atan2(smile * .035, .07);
      part('sphere', skull([0, -.41, .302 + smile * .003]), [.086, .022, .035], A, head);
      for (const s of [-1, 1]) part('sphere', skull([.055 * s, -.41, .302 + smile * .018]), [.084, .021, .028], A, head - s * lift);
    }
    for (const [i, side] of ['L', 'R'].entries()) {
      const x = i === 0 ? 1 : -1; isHead = true;
      part('sphere', skull([.507 * x, -.016, .443]), [.204, .388, .406], A, head); part('sphere', skull([.589 * x, -.041, .444]), [.09, .25, .238], C, head); part('sphere', skull([.18 * x, -.409, .486]), [.132, .038, .188 * (1 - .91 * blink)], GLOW, head); part('sphere', skull([.18 * x, -.427, .486]), [.056, .018, .108 * (1 - .93 * blink)], INK, head);
      for (let j = 0; j < 3; j++) part('box', skull([(.284 + .034 * j) * x, -.406, .342]), [.017, .012, .063], SLATE, head); isHead = false;
      const shoulder = center([.378 * x, 0, .565]), j = 11 + i * 7, solved = n => center([pose[n], pose[n + 1], pose[n + 2] - .78]), a = torso + angle('upper.' + side, 0), b = a + angle('lower.' + side, 0), hand = b + angle('hand.' + side, 0);
      const elbow = has('upper.' + side) ? pivot(shoulder, [.192 * x, 0, -.335], a) : solved(j), wrist = has('lower.' + side) || has('upper.' + side) ? pivot(elbow, [.134 * x, 0, -.3], b) : solved(j + 3);
      const limb = (p, q, width, color) => { const d = sub(global(q), global(p)); object('tube', mul(.5, add(global(p), global(q))), [width, width, max(.05, hypot(d[0], d[1], d[2]) - .073)], color, [0, atan2(hypot(d[0], d[1]), d[2]), atan2(d[1], d[0])]); };
      limb(shoulder, elbow, .222, C); limb(elbow, wrist, .222, WHITE); globe(shoulder, .138, A); globe(elbow, .098, DARK); globe(wrist, .104, A);
      part('sphere', has('hand.' + side) ? pivot(wrist, [.04 * x, 0, -.095], hand) : add(wrist, mul(.101, norm(sub(wrist, elbow)))), [.218, .203, .254], C);
      const hip = add(hips, [.184 * x, 0, 0]), k = 25 + i * 6, knee = pose.slice(k, k + 3), ankle = pose.slice(k + 3, k + 6), foot = add(ankle, [.012 * x, -.057, -.055]);
      limb(hip, knee, .244, WHITE); limb(knee, ankle, .232, C); globe(knee, .099, DARK); part('soft', foot, [.311, .433, .226], WHITE); part('box', add(foot, [0, 0, -.087]), [.322, .444, .083], A);
    }
  }
  return {
    ok: () => !gl.isContextLost(),
    restore: init,
    prepare: prepareTracks,
    /** One frame. `look` turns the camera around Kite, in degrees. Returns where the feet are, for a shadow on the page. */
    draw(v, f, pose, look = 0) {
      const tracks = prepared.get(v) || prepareTracks(v);
      const count = v.fps * v.seconds, t = (f - 1) / max(1, count - 1), w = canvas.width, h = canvas.height, middle = [0, 0, 1.36], az = rad(look) + (v.camera === 'arc' ? (t - .5) * .92 : 0), e = .096 + (v.camera === 'tilt' ? .29 * (1 - t) : 0);
      focal = 2 * v.lens / 36; wide = 16 / 9 / (w / h); const far = focal * 2.975 * (v.camera === 'push' ? 1.2 - .215 * t : 1); eye = add(middle, mul(far, [sin(az) * cos(e), -cos(az) * cos(e), sin(e)]));
      const target = tracks.track ? middle.map((q, i) => sample(tracks.track[i], 'v', f, q)) : middle; front = norm(sub(target, eye)); right = norm(cross(front, [0, 0, 1])); up = cross(right, front);
      gl.viewport(0, 0, w, h); gl.clearColor(0, 0, 0, 0); gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
      gl.uniform3fv(u.eye, eye); gl.uniform3fv(u.front, front); gl.uniform3fv(u.right, right); gl.uniform3fv(u.up, up); gl.uniform1f(u.focal, focal); gl.uniform1f(u.wide, wide);
      actor(v, tracks, f, t, pose); const q = sub([pose[0], pose[1], 0], eye), z = dot(q, front); return { x: .5 + dot(q, right) * focal * wide / z / 2, y: .5 - dot(q, up) * focal * 16 / 9 / z / 2, lift: max(0, pose[2]) };
    },
    dispose() { gl.getExtension('WEBGL_lose_context')?.loseContext(); },
  };
}
