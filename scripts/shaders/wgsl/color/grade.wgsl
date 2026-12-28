import { filmicHable, filmicPbrNeutral, linearToSrgb, srgbToLinear } from "../common/color.wgsl";

struct GradeUniforms {
  row0: vec4f,
  row1: vec4f,
  row2: vec4f,
  params: vec4f,
}

@group(0) @binding(0) var<uniform> u: GradeUniforms;
@group(0) @binding(1) var source_tex: texture_2d<f32>;
@group(0) @binding(2) var source_sampler: sampler;
@group(0) @binding(3) var lut_tex: texture_3d<f32>;
@group(0) @binding(4) var lut_sampler: sampler;

@fragment
fn fs_main(@location(0) uv: vec2f) -> @location(0) vec4f {
  let lut_strength = u.params.x;
  let filmic_mode = u.params.y;
  let lut_size = max(u.params.z, 2.0);

  let raw = textureSampleLevel(source_tex, source_sampler, uv, 0.0);
  var c = vec3f(
    dot(u.row0.xyz, raw.rgb) + u.row0.w,
    dot(u.row1.xyz, raw.rgb) + u.row1.w,
    dot(u.row2.xyz, raw.rgb) + u.row2.w,
  );
  c = clamp(c, vec3f(0.0), vec3f(1.0));

  if (lut_strength > 0.0) {
    let lut_uv = c * ((lut_size - 1.0) / lut_size) + vec3f(0.5 / lut_size);
    let looked = textureSampleLevel(lut_tex, lut_sampler, lut_uv, 0.0).rgb;
    c = mix(c, looked, clamp(lut_strength, 0.0, 1.0));
  }

  if (filmic_mode > 0.5 && filmic_mode < 1.5) {
    let lin = srgbToLinear(c);
    c = linearToSrgb(filmicHable(lin));
  } else if (filmic_mode >= 1.5) {
    let lin = srgbToLinear(c);
    c = linearToSrgb(filmicPbrNeutral(lin));
  }

  return vec4f(clamp(c, vec3f(0.0), vec3f(1.0)), raw.a);
}
