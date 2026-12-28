// Shared BT.709 scope math matching studio-ui/scopes/maths.js and gpu.js.
import { srgbToLinear, linearToSrgb } from "../common/color.wgsl";

export const CODES: u32 = 256u;
export const CHROMA_BINS: u32 = 256u;
export const CHROMA_GAIN: i32 = 208;
export const GLOW_FLOOR: f32 = 0.5;
export const GLOW_LEVEL: f32 = 15.0;
export const GLOW_DOT: f32 = 18.0;

export fn scopeGlow(share: f32, slope: f32, brightness: f32) -> f32 {
  return pow(clamp(1.0 + log(share) / slope, GLOW_FLOOR, 1.0), 1.0 / brightness);
}

export fn scopeLuma(c: vec3i) -> i32 {
  return 2126 * c.r + 7152 * c.g + 722 * c.b;
}

export fn scopeChromaBin(diff: i32, denom: i32) -> i32 {
  return (diff * CHROMA_GAIN + 128 * denom + denom / 2) / denom;
}

export fn scopePickCoord(i: u32, j: u32, size: vec2u, grid: vec2u) -> vec2i {
  let inside = fract(vec2f(f32(j), f32(i)) * vec2f(0.61803399, 0.75487767)) * 0.998;
  let at = (vec2u(i, j) * size + vec2u(inside * vec2f(size))) / grid;
  return vec2i(min(at, size - vec2u(1u)));
}

export fn scopeFinishColor(
  raw: vec3f,
  convert: u32,
  to0: vec3f,
  to1: vec3f,
  to2: vec3f,
  has_grade: u32,
  g0: vec4f,
  g1: vec4f,
  g2: vec4f,
) -> vec3i {
  var c = raw;
  if (convert != 0u) {
    let lin = srgbToLinear(c);
    let mapped = vec3f(dot(to0, lin), dot(to1, lin), dot(to2, lin));
    c = linearToSrgb(mapped);
  }
  if (has_grade != 0u) {
    c = vec3f(
      dot(g0.xyz, c) + g0.w,
      dot(g1.xyz, c) + g1.w,
      dot(g2.xyz, c) + g2.w,
    );
  }
  let q = floor(clamp(c, vec3f(0.0), vec3f(1.0)) * 255.0 + vec3f(0.5));
  return vec3i(q);
}
