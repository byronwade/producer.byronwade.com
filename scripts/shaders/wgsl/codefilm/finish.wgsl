import { filmicHable, hash21, linearToSrgb, srgbToLinear } from "../common/color.wgsl";

struct FinishUniforms {
  res_mode_seed: vec4f,
  params: vec4f,
}

@group(0) @binding(0) var<uniform> u: FinishUniforms;
@group(0) @binding(1) var frame_tex: texture_2d<f32>;
@group(0) @binding(2) var frame_sampler: sampler;

@fragment
fn fs_main(@location(0) uv: vec2f) -> @location(0) vec4f {
  let res = u.res_mode_seed.xy;
  let mode = u.res_mode_seed.z;
  let seed = u.res_mode_seed.w;
  let vignette_amt = u.params.x;
  let grain_amt = u.params.y;
  let strength = u.params.z;

  let raw = textureSampleLevel(frame_tex, frame_sampler, uv, 0.0);
  var lin = srgbToLinear(clamp(raw.rgb, vec3f(0.0), vec3f(1.0)));

  // Gentle filmic shoulder rolloff blended so brand colors stay crisp and readable.
  let filmic = filmicHable(lin * 1.15);
  lin = mix(lin, filmic, clamp(strength, 0.0, 1.0) * 0.65);

  if (mode > 1.5 && mode < 2.5) {
    // Warm print tone.
    lin = lin * vec3f(1.03, 0.99, 0.90);
  } else if (mode >= 2.5) {
    // Cool daylight tone.
    lin = lin * vec3f(0.92, 0.985, 1.04);
  }

  let centered = (uv - vec2f(0.5)) * 2.0;
  let vig = 1.0 - smoothstep(0.55, 1.45, length(centered)) * vignette_amt;
  let srgb = linearToSrgb(max(lin * vig, vec3f(0.0)));
  let grain = (hash21(floor(uv * res) + vec2f(seed, seed * 0.71)) - 0.5) * grain_amt;
  return vec4f(clamp(srgb + vec3f(grain), vec3f(0.0), vec3f(1.0)), raw.a);
}
