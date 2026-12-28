import { CHROMA_BINS, GLOW_DOT, scopeGlow } from "./common.wgsl";

struct DotsUniforms {
  origin_area: vec4f,
  params: vec4f,
  ink: vec4f,
}

@group(0) @binding(0) var<uniform> u: DotsUniforms;
@group(0) @binding(1) var<storage, read> chroma: array<u32>;

@fragment
fn fs_main(@builtin(position) pos: vec4f) -> @location(0) vec4f {
  let origin = u.origin_area.xy;
  let area = u.origin_area.zw;
  let total = u.params.x;
  let scale = u.params.y;
  let spot = u.params.z;
  let brightness = u.params.w;

  let bins_f = f32(CHROMA_BINS);
  let p = vec2f(pos.x - origin.x, (origin.y + area.y) - pos.y) / area - vec2f(0.5);
  let cell = bins_f / area.x / scale;
  let at = p * bins_f / scale + vec2f(128.5);
  let reach = max(spot * cell, 0.75);

  let m = max(vec2i(floor(at - vec2f(reach))), vec2i(0));
  let n = min(vec2i(floor(at + vec2f(reach))), vec2i(i32(CHROMA_BINS) - 1));
  var strength = 0.0;

  for (var y = m.y; y <= n.y; y++) {
    let row = u32(y) * CHROMA_BINS;
    for (var x = m.x; x <= n.x; x++) {
      let count = f32(chroma[row + u32(x)]);
      if (count <= 0.0) {
        continue;
      }
      let share = count / total;
      let d = length(vec2f(f32(x), f32(y)) + vec2f(0.5) - at) / reach;
      strength = max(strength, scopeGlow(share * 50.0, GLOW_DOT, brightness) * smoothstep(1.15, 0.55, d));
    }
  }

  strength *= u.ink.a;
  return vec4f(u.ink.rgb * strength, strength);
}
