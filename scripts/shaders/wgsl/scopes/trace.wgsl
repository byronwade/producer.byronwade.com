import { CODES, GLOW_LEVEL, scopeGlow } from "./common.wgsl";

struct TraceUniforms {
  origin_area: vec4f,
  grid_meta: vec4i,
  params: vec4f,
  ink: vec4f,
}

@group(0) @binding(0) var<uniform> u: TraceUniforms;
@group(0) @binding(1) var<storage, read> levels: array<u32>;

@fragment
fn fs_main(@builtin(position) pos: vec4f) -> @location(0) vec4f {
  let origin = u.origin_area.xy;
  let area = u.origin_area.zw;
  let grid = u.grid_meta.xy;
  let channel = u.grid_meta.z;
  let columns = u.grid_meta.w;
  let brightness = u.params.x;

  let p = vec2f(pos.x - origin.x, (origin.y + area.y) - pos.y);
  let cells = vec2f(f32(columns), f32(CODES));
  let a = floor(p) / area * cells;
  let b = (floor(p) + vec2f(1.0)) / area * cells;

  let m = max(vec2i(a), vec2i(0));
  let n = min(vec2i(ceil(b)), vec2i(columns, i32(CODES)));
  var sum = 0.0;
  var span = 0.0;
  let ch_offset = u32(channel) * CODES * u32(columns);
  let cols_u = u32(columns);

  for (var x = m.x; x < n.x; x++) {
    let w = min(b.x, f32(x + 1)) - max(a.x, f32(x));
    let samples = ((x + 1) * grid.x + columns - 1) / columns
      - (x * grid.x + columns - 1) / columns;
    span += w * f32(samples * grid.y);
    let x_u = u32(x);
    for (var y = m.y; y < n.y; y++) {
      let h = min(b.y, f32(y + 1)) - max(a.y, f32(y));
      let count = f32(levels[ch_offset + u32(y) * cols_u + x_u]);
      sum += w * h * count;
    }
  }

  let share = sum / max(span, 1e-6) / min(1.0, b.y - a.y);
  let strength = select(0.0, scopeGlow(share, GLOW_LEVEL, brightness) * u.ink.a, share > 0.0);
  return vec4f(u.ink.rgb * strength, strength);
}
