// Pure color-space, tone-mapping, and deterministic noise helpers.
// No @group/@binding declarations (vgpu pure-module rule).
//
// OKLab conversion matrices M1, M2 and their inverses:
// Copyright (c) 2020 Björn Ottosson — MIT License
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files (the "Software"), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
// copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions:
// The above copyright notice and this permission notice shall be included in
// all copies or substantial portions of the Software.
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT.

export fn srgbToLinear(c: vec3f) -> vec3f {
  let a = abs(c);
  let safe = max((a + vec3f(0.055)) / 1.055, vec3f(1e-7));
  let lin = select(pow(safe, vec3f(2.4)), a / 12.92, a <= vec3f(0.04045));
  return sign(c) * lin;
}

export fn linearToSrgb(c: vec3f) -> vec3f {
  let a = abs(c);
  let safe = max(a, vec3f(1e-7));
  let enc = select(
    1.055 * pow(safe, vec3f(1.0 / 2.4)) - vec3f(0.055),
    a * 12.92,
    a <= vec3f(0.0031308),
  );
  return sign(c) * enc;
}

export fn oklabCbrt(x: vec3f) -> vec3f {
  let a = abs(x);
  let root = pow(max(a, vec3f(1e-20)), vec3f(1.0 / 3.0));
  return select(sign(x) * root, vec3f(0.0), a <= vec3f(0.0));
}

export fn oklabFromLinear(rgb: vec3f) -> vec3f {
  let l = 0.4122214708 * rgb.r + 0.5363325363 * rgb.g + 0.0514459929 * rgb.b;
  let m = 0.2119034982 * rgb.r + 0.6806995451 * rgb.g + 0.1073969566 * rgb.b;
  let s = 0.0883024619 * rgb.r + 0.2817188376 * rgb.g + 0.6299787005 * rgb.b;
  let lms = oklabCbrt(vec3f(l, m, s));
  return vec3f(
    0.2104542553 * lms.x + 0.7936177850 * lms.y - 0.0040720468 * lms.z,
    1.9779984951 * lms.x - 2.4285922050 * lms.y + 0.4505937099 * lms.z,
    0.0259040371 * lms.x + 0.7827717662 * lms.y - 0.8086757660 * lms.z,
  );
}

export fn linearFromOklab(lab: vec3f) -> vec3f {
  let l = lab.x + 0.3963377774 * lab.y + 0.2158037573 * lab.z;
  let m = lab.x - 0.1055613458 * lab.y - 0.0638541728 * lab.z;
  let s = lab.x - 0.0894841775 * lab.y - 1.2914855480 * lab.z;
  let l3 = l * l * l;
  let m3 = m * m * m;
  let s3 = s * s * s;
  return vec3f(
    4.0767416621 * l3 - 3.3077115913 * m3 + 0.2309699292 * s3,
    -1.2684380046 * l3 + 2.6097574011 * m3 - 0.3413193965 * s3,
    -0.0041960863 * l3 - 0.7034186147 * m3 + 1.7076147010 * s3,
  );
}

// Hable (2010) Uncharted 2 filmic curve with standard defaults:
// A=0.15, B=0.50, C=0.10, D=0.20, E=0.02, F=0.30, W=11.2, bias=2.0.
export fn filmicHablePartial(x: vec3f) -> vec3f {
  let a = 0.15;
  let b = 0.50;
  let c = 0.10;
  let d = 0.20;
  let e = 0.02;
  let f = 0.30;
  return ((x * (a * x + c * b) + d * e) / (x * (a * x + b) + d * f)) - e / f;
}

export fn filmicHable(hdr: vec3f) -> vec3f {
  let curr = filmicHablePartial(max(hdr, vec3f(0.0)) * 2.0);
  let white_scale = vec3f(1.0) / filmicHablePartial(vec3f(11.2));
  return clamp(curr * white_scale, vec3f(0.0), vec3f(1.0));
}

// Khronos PBR Neutral tone mapping (startCompression=0.76, desaturation=0.15).
export fn filmicPbrNeutral(color_in: vec3f) -> vec3f {
  let start = 0.76;
  let desat = 0.15;
  let c_in = max(color_in, vec3f(0.0));
  let x = min(c_in.r, min(c_in.g, c_in.b));
  let offset = select(0.04, x - 6.25 * x * x, x < 0.08);
  let c = c_in - vec3f(offset);
  let peak = max(c.r, max(c.g, c.b));
  if (peak < start) {
    return clamp(c, vec3f(0.0), vec3f(1.0));
  }
  let d = 1.0 - start;
  let new_peak = 1.0 - (d * d) / (peak + d - start);
  let scaled = c * (new_peak / peak);
  let g = 1.0 - 1.0 / (desat * (peak - new_peak) + 1.0);
  return clamp(mix(scaled, vec3f(new_peak), g), vec3f(0.0), vec3f(1.0));
}

export fn hash21(p: vec2f) -> f32 {
  var q = fract(p * vec2f(123.34, 456.21));
  q += dot(q, q + vec2f(45.32));
  return fract(q.x * q.y);
}

export fn valueNoise(p: vec2f) -> f32 {
  let i = floor(p);
  let f = fract(p);
  let u = f * f * (vec2f(3.0) - 2.0 * f);
  let a = hash21(i);
  let b = hash21(i + vec2f(1.0, 0.0));
  let c = hash21(i + vec2f(0.0, 1.0));
  let d = hash21(i + vec2f(1.0, 1.0));
  return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

export fn fbm2(p_in: vec2f) -> f32 {
  var p = p_in;
  var sum = 0.0;
  var amp = 0.5;
  var norm = 0.0;
  for (var i = 0; i < 4; i++) {
    sum += amp * valueNoise(p);
    norm += amp;
    p = p * 2.03 + vec2f(13.7, 7.3);
    amp *= 0.5;
  }
  return sum / norm;
}
