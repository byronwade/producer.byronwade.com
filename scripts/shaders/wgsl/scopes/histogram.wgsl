import { CODES } from "./common.wgsl";

struct HistParams {
  config: vec4u,
}

@group(0) @binding(0) var<uniform> params: HistParams;
@group(0) @binding(1) var<storage, read> levels: array<u32>;
@group(0) @binding(2) var<storage, read_write> histogram: array<u32>;

@compute @workgroup_size(64)
fn cs_main(@builtin(global_invocation_id) id: vec3u) {
  let idx = id.x;
  if (idx >= CODES * 4u) {
    return;
  }
  let columns = params.config.x;
  let base = idx * columns;
  var sum = 0u;
  for (var x = 0u; x < columns; x++) {
    sum += levels[base + x];
  }
  histogram[idx] = sum;
}
