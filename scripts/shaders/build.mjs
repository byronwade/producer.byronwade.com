import { readFileSync, writeFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { build } from "esbuild";
import { prepareShader } from "@vgpu/wgsl/prepare";
import { resolveShader } from "@vgpu/wgsl/runtime";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const WGSL_ROOT = path.join(HERE, "wgsl");
const UI_ROOT = path.resolve(HERE, "../../studio-ui");
const pkg = JSON.parse(readFileSync(path.join(HERE, "package.json"), "utf8"));
const vgpuPkg = JSON.parse(
  readFileSync(path.join(HERE, "node_modules/vgpu/package.json"), "utf8"),
);
const vgpuLicense = readFileSync(
  path.join(HERE, "node_modules/vgpu/LICENSE"),
  "utf8",
).trim();

const BANNER = `/*! vgpu ${vgpuPkg.version} · build with scripts/shaders/build.mjs\n${vgpuLicense}\n*/`;

async function compileShader(logicalName) {
  const entry = path.join(WGSL_ROOT, logicalName);
  const resolved = await resolveShader({
    entry,
    rootDir: WGSL_ROOT,
    validate: "off",
  });
  const cleanWgsl = resolved.wgsl.replace(/^\/\/ vgsl-module: .*$/gm, (line) => {
    const rawPath = line.slice("// vgsl-module: ".length).trim();
    const rel = path.relative(WGSL_ROOT, rawPath).replaceAll("\\", "/");
    return `// vgsl-module: ${rel && !rel.startsWith("..") ? rel : path.basename(rawPath)}`;
  });
  const prepared = prepareShader(
    { wgsl: cleanWgsl, functionExports: resolved.functionExports },
    logicalName,
  );
  if (prepared.version !== 2) {
    throw new Error(`Expected prepared ShaderSource v2 for ${logicalName}, got ${prepared.version}`);
  }
  return prepared;
}

function assertNoLocalPaths(label, text) {
  const user = os.userInfo().username;
  const escaped = user.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const hit =
    /[A-Za-z]:\\/.exec(text) ||
    /\/Users\//.exec(text) ||
    /\/home\//.exec(text) ||
    (user.length >= 3 ? new RegExp(`\\\\${escaped}\\\\|/${escaped}/`, "i").exec(text) : null);
  if (hit) {
    throw new Error(`Bundle ${label} leaked local path token: ${hit[0]}`);
  }
}

async function bundleTarget({ label, outFile, format, globalName, exportsList, shaders }) {
  const preparedMap = {};
  for (const [key, relPath] of Object.entries(shaders)) {
    preparedMap[key] = await compileShader(relPath);
  }
  const source = [
    `export { ${exportsList.join(", ")} } from "vgpu";`,
    `export const SHADERS = ${JSON.stringify(preparedMap)};`,
  ].join("\n");

  const result = await build({
    stdin: {
      contents: source,
      resolveDir: HERE,
      sourcefile: `${label}.entry.js`,
      loader: "js",
    },
    bundle: true,
    platform: "browser",
    minify: true,
    format,
    ...(globalName ? { globalName } : {}),
    target: "es2022",
    write: false,
    charset: "ascii",
    legalComments: "inline",
    banner: { js: BANNER },
  });

  const code = result.outputFiles[0].text;
  assertNoLocalPaths(label, code);
  writeFileSync(outFile, code, "utf8");
  console.log(
    `${label} · vgpu ${pkg.dependencies.vgpu} · ${Buffer.byteLength(code, "utf8")} bytes -> ${path.relative(UI_ROOT, outFile)}`,
  );
}

await bundleTarget({
  label: "vgpu-scopes",
  outFile: path.join(UI_ROOT, "scopes/vgpu-scopes.min.js"),
  format: "esm",
  exportsList: ["init", "compute", "effect", "frame", "surface", "texture", "storage"],
  shaders: {
    clear: "scopes/clear.wgsl",
    analyse: "scopes/analyse.wgsl",
    clip: "scopes/clip.wgsl",
    histogram: "scopes/histogram.wgsl",
    trace: "scopes/trace.wgsl",
    dots: "scopes/dots.wgsl",
  },
});

await bundleTarget({
  label: "vgpu-grade",
  outFile: path.join(UI_ROOT, "vgpu-grade.min.js"),
  format: "iife",
  globalName: "vgpuGradeKit",
  exportsList: ["init", "effect", "frame", "surface", "texture", "sampler"],
  shaders: {
    grade: "color/grade.wgsl",
  },
});

await bundleTarget({
  label: "vgpu-codefilm",
  outFile: path.join(UI_ROOT, "codefilm/vgpu-codefilm.min.js"),
  format: "esm",
  exportsList: ["init", "effect", "frame", "surface", "texture", "sampler"],
  shaders: {
    shader: "codefilm/shader.wgsl",
    finish: "codefilm/finish.wgsl",
  },
});
