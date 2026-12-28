import { execFileSync } from "node:child_process";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { prepareShader } from "@vgpu/wgsl/prepare";
import { resolveShader } from "@vgpu/wgsl/runtime";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const WGSL_ROOT = path.join(HERE, "wgsl");
const VGPU_BIN = path.join(HERE, "node_modules/vgpu/bin/vgpu.js");

const ENTRIES = [
  "scopes/clear.wgsl",
  "scopes/analyse.wgsl",
  "scopes/clip.wgsl",
  "scopes/histogram.wgsl",
  "scopes/trace.wgsl",
  "scopes/dots.wgsl",
  "color/grade.wgsl",
  "codefilm/shader.wgsl",
  "codefilm/finish.wgsl",
];

for (const rel of ENTRIES) {
  const full = path.join(WGSL_ROOT, rel);
  execFileSync(process.execPath, [VGPU_BIN, "check", full], {
    cwd: HERE,
    stdio: "inherit",
  });
  const resolved = await resolveShader({
    entry: full,
    rootDir: WGSL_ROOT,
    validate: "off",
  });
  const prepared = prepareShader(
    { wgsl: resolved.wgsl, functionExports: resolved.functionExports },
    rel,
  );
  if (prepared.version !== 2) {
    throw new Error(`${rel}: expected ShaderSource version 2, got ${prepared.version}`);
  }
  console.log(`ok  ${rel} (v2, ${resolved.wgsl.length} chars, ${resolved.deps.length} deps)`);
}
