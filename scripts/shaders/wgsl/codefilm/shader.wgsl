import {
  fbm2,
  hash21,
  linearFromOklab,
  linearToSrgb,
  oklabFromLinear,
  srgbToLinear,
} from "../common/color.wgsl";

struct ShaderUniforms {
  res_time_seed: vec4f,
  style_params: vec4f,
  cam: vec4f,
  ground: vec4f,
  ink: vec4f,
  accent: vec4f,
  second: vec4f,
  third: vec4f,
}

@group(0) @binding(0) var<uniform> u: ShaderUniforms;

fn mixOklabSrgb(a: vec3f, b: vec3f, t: f32) -> vec3f {
  let la = oklabFromLinear(srgbToLinear(a));
  let lb = oklabFromLinear(srgbToLinear(b));
  return clamp(linearToSrgb(linearFromOklab(mix(la, lb, t))), vec3f(0.0), vec3f(1.0));
}

@fragment
fn fs_main(@location(0) uv_in: vec2f) -> @location(0) vec4f {
  let res = u.res_time_seed.xy;
  let time = u.res_time_seed.z;
  let seed = u.res_time_seed.w;
  let style = u.style_params.x;
  let energy = u.style_params.y;
  let scale = max(u.style_params.z, 0.25);

  let cam_x = u.cam.x;
  let cam_y = u.cam.y;
  let cam_zoom = max(u.cam.z, 0.1);
  let cam_turn = u.cam.w;

  let aspect = res.x / max(res.y, 1.0);
  var p = (uv_in - vec2f(0.5)) * vec2f(aspect, 1.0);
  let cs = cos(cam_turn);
  let sn = sin(cam_turn);
  p = mat2x2f(cs, -sn, sn, cs) * (p / cam_zoom) + vec2f(cam_x, cam_y);
  let sp = p * scale + vec2f(seed * 0.017, seed * 0.029);
  let t = time * (0.45 + 0.55 * energy);

  var col = u.ground.rgb;
  if (style < 0.5) {
    // Aurora: layered OKLab ribbons moving across the frame.
    let w1 = fbm2(sp * 1.6 + vec2f(t * 0.35, -t * 0.18));
    let w2 = fbm2(sp * 2.2 - vec2f(t * 0.24, t * 0.28) + vec2f(w1 * 1.3));
    let band1 = smoothstep(0.28, 0.72, w1);
    let band2 = smoothstep(0.38, 0.84, w2);
    let ridge = exp(-pow(abs(sp.y + (w1 - 0.5) * 0.85), 2.0) * 14.0);
    col = mixOklabSrgb(u.ground.rgb, u.third.rgb, band1 * 0.85);
    col = mixOklabSrgb(col, u.accent.rgb, band2 * 0.9);
    col = mixOklabSrgb(col, u.second.rgb, ridge * 0.75);
    col = mixOklabSrgb(col, u.ink.rgb, smoothstep(0.68, 0.96, 1.0 - w2) * 0.55);
  } else if (style < 1.5) {
    // Contour: crisp topographic bands with dark ink ridges.
    let field = fbm2(sp * 1.9 + vec2f(t * 0.14, t * 0.11));
    let bands = fract(field * 6.5 + t * 0.12);
    let line = 1.0 - smoothstep(0.05, 0.14, min(bands, 1.0 - bands));
    let fill = smoothstep(0.2, 0.85, field);
    col = mixOklabSrgb(u.ground.rgb, u.third.rgb, fill);
    col = mixOklabSrgb(col, u.second.rgb, smoothstep(0.55, 0.8, field) * 0.65);
    col = mixOklabSrgb(col, u.accent.rgb, smoothstep(0.72, 0.92, field) * 0.8);
    col = mixOklabSrgb(col, u.ink.rgb, line * 0.92);
  } else if (style < 2.5) {
    // Horizon: atmospheric sunset sky, glowing disc, and stepped waves.
    let y = 0.5 - p.y;
    let sky = smoothstep(0.15, 0.95, y);
    col = mixOklabSrgb(u.second.rgb, u.third.rgb, sky * 0.7);
    col = mixOklabSrgb(col, u.ground.rgb, smoothstep(0.55, 1.0, sky));
    let sun_pos = vec2f(sin(t * 0.35) * 0.14, -0.06);
    let sun_d = length(p - sun_pos);
    let halo = exp(-sun_d * 5.2) * 0.65;
    let disc = 1.0 - smoothstep(0.14, 0.148, sun_d);
    col = mixOklabSrgb(col, u.accent.rgb, clamp(halo + disc, 0.0, 1.0));
    if (y < 0.42) {
      let wave = sin(sp.x * 9.0 + t * 2.2) * 0.015 + fbm2(vec2f(sp.x * 4.0, t * 0.6)) * 0.04;
      let depth = clamp((0.42 - y) / 0.42, 0.0, 1.0);
      let glint = smoothstep(0.025, 0.0, abs(p.x - sun_pos.x + wave * 3.0) - depth * 0.18) * (1.0 - depth * 0.5);
      col = mixOklabSrgb(u.ink.rgb, u.third.rgb, (1.0 - depth) * 0.55);
      col = mixOklabSrgb(col, u.accent.rgb, glint * 0.85);
    }
  } else {
    // Prism: rotating geometric angular planes with OKLab chroma sweep.
    let a = atan2(sp.y, sp.x) + t * 0.42;
    let r = length(sp);
    let facet = floor((a / 6.2831853 + 0.5) * 7.0) / 7.0;
    let ring = sin(r * 10.0 - t * 2.1 + facet * 6.2831853) * 0.5 + 0.5;
    let edge = smoothstep(0.0, 0.18, ring) * (1.0 - smoothstep(0.82, 1.0, ring));
    let k = fract(facet + ring * 0.25);
    col = mixOklabSrgb(u.ground.rgb, u.third.rgb, smoothstep(0.0, 0.35, k));
    col = mixOklabSrgb(col, u.second.rgb, smoothstep(0.3, 0.65, k));
    col = mixOklabSrgb(col, u.accent.rgb, smoothstep(0.6, 0.92, k));
    col = mixOklabSrgb(col, u.ink.rgb, (1.0 - edge) * 0.62);
  }

  let grain = (hash21(floor(uv_in * res) + vec2f(seed, seed * 0.37)) - 0.5) * 0.024;
  return vec4f(clamp(col + vec3f(grain), vec3f(0.0), vec3f(1.0)), 1.0);
}
