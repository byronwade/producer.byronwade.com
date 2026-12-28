import {
  CODES,
  CHROMA_BINS,
  scopeChromaBin,
  scopeFinishColor,
  scopeLuma,
  scopePickCoord,
} from "./common.wgsl";

struct AnalyseParams {
  size_grid: vec4u,
  config: vec4u,
  flags: vec4u,
  to0: vec4f,
  to1: vec4f,
  to2: vec4f,
  g0: vec4f,
  g1: vec4f,
  g2: vec4f,
}

@group(0) @binding(0) var<uniform> params: AnalyseParams;
@group(0) @binding(1) var picture: texture_2d<f32>;
@group(0) @binding(2) var<storage, read_write> levels: array<atomic<u32>>;
@group(0) @binding(3) var<storage, read_write> chroma: array<atomic<u32>>;

@compute @workgroup_size(16, 16)
fn cs_main(@builtin(global_invocation_id) id: vec3u) {
  let size = params.size_grid.xy;
  let grid = params.size_grid.zw;
  if (id.x >= grid.x || id.y >= grid.y) {
    return;
  }

  let columns = params.config.x;
  let channel_mask = params.config.y;
  let want_vector = params.config.z;
  let convert = params.config.w;
  let has_grade = params.flags.x;

  let coord = scopePickCoord(id.x, id.y, size, grid);
  let raw = textureLoad(picture, coord, 0).rgb;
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
  let y = scopeLuma(c);
  let col = (id.x * columns) / grid.x;

  if ((channel_mask & 1u) != 0u) {
    let code = u32(clamp((y + 5000) / 10000, 0, 255));
    atomicAdd(&levels[code * columns + col], 1u);
  }
  if ((channel_mask & 2u) != 0u) {
    let code = u32(clamp(c.r, 0, 255));
    atomicAdd(&levels[(CODES + code) * columns + col], 1u);
  }
  if ((channel_mask & 4u) != 0u) {
    let code = u32(clamp(c.g, 0, 255));
    atomicAdd(&levels[(CODES * 2u + code) * columns + col], 1u);
  }
  if ((channel_mask & 8u) != 0u) {
    let code = u32(clamp(c.b, 0, 255));
    atomicAdd(&levels[(CODES * 3u + code) * columns + col], 1u);
  }
  if (want_vector != 0u) {
    let bx = clamp(scopeChromaBin(10000 * c.b - y, 255 * 18556), 0, 255);
    let by = clamp(scopeChromaBin(10000 * c.r - y, 255 * 15748), 0, 255);
    atomicAdd(&chroma[u32(by) * CHROMA_BINS + u32(bx)], 1u);
  }
}
