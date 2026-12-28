import { scopeFinishColor } from "./common.wgsl";

struct ClipParams {
  size_limits: vec4u,
  flags: vec4u,
  to0: vec4f,
  to1: vec4f,
  to2: vec4f,
  g0: vec4f,
  g1: vec4f,
  g2: vec4f,
}

@group(0) @binding(0) var<uniform> params: ClipParams;
@group(0) @binding(1) var picture: texture_2d<f32>;
@group(0) @binding(2) var<storage, read_write> clips: array<atomic<u32>>;

var<workgroup> wg_counts: array<atomic<u32>, 8>;

@compute @workgroup_size(16, 16)
fn cs_main(
  @builtin(global_invocation_id) id: vec3u,
  @builtin(local_invocation_index) li: u32,
) {
  if (li < 8u) {
    atomicStore(&wg_counts[li], 0u);
  }
  workgroupBarrier();

  let size = params.size_limits.xy;
  let low_lim = i32(params.size_limits.z);
  let high_lim = i32(params.size_limits.w);
  let convert = params.flags.x;
  let has_grade = params.flags.y;

  if (id.x < size.x && id.y < size.y) {
    let raw = textureLoad(picture, vec2i(id.xy), 0).rgb;
    let c = scopeFinishColor(
      raw,
      convert,
      params.to0.xyz,
      params.to1.xyz,
      params.to2.xyz,
      has_grade,
      params.g0,
      params.g1,
      params.g2,
    );
    let lr = c.r <= low_lim;
    let lg = c.g <= low_lim;
    let lb = c.b <= low_lim;
    let hr = c.r >= high_lim;
    let hg = c.g >= high_lim;
    let hb = c.b >= high_lim;
    if (lr) { atomicAdd(&wg_counts[0u], 1u); }
    if (lg) { atomicAdd(&wg_counts[1u], 1u); }
    if (lb) { atomicAdd(&wg_counts[2u], 1u); }
    if (lr || lg || lb) { atomicAdd(&wg_counts[3u], 1u); }
    if (hr) { atomicAdd(&wg_counts[4u], 1u); }
    if (hg) { atomicAdd(&wg_counts[5u], 1u); }
    if (hb) { atomicAdd(&wg_counts[6u], 1u); }
    if (hr || hg || hb) { atomicAdd(&wg_counts[7u], 1u); }
  }
  workgroupBarrier();

  if (li < 8u) {
    let v = atomicLoad(&wg_counts[li]);
    if (v != 0u) {
      atomicAdd(&clips[li], v);
    }
  }
}
