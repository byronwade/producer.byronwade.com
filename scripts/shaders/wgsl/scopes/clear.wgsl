struct ClearParams {
  lengths: vec4u,
}

@group(0) @binding(0) var<uniform> params: ClearParams;
@group(0) @binding(1) var<storage, read_write> levels: array<u32>;
@group(0) @binding(2) var<storage, read_write> chroma: array<u32>;
@group(0) @binding(3) var<storage, read_write> histogram: array<u32>;
@group(0) @binding(4) var<storage, read_write> clips: array<u32>;

@compute @workgroup_size(256)
fn cs_main(@builtin(global_invocation_id) id: vec3u) {
  let i = id.x;
  if (i < params.lengths.x) {
    levels[i] = 0u;
  }
  if (i < params.lengths.y) {
    chroma[i] = 0u;
  }
  if (i < params.lengths.z) {
    histogram[i] = 0u;
  }
  if (i < params.lengths.w) {
    clips[i] = 0u;
  }
}
