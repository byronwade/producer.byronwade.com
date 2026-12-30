# Producer × Blood engineering feasibility audit
**Decision: explore narrowly (GO); wholesale rewrite, runtime substitution and release (HOLD).**  
Audit date: 2026-12-29. Baseline: `f495d20358afb5932d0b99fc859e5fc99f13b215` (`main`, version 1.1.0-preview.2; README describes 1.0.1 release). This is an additive engineering experiment, not a production feature or registered scientific investigation.

## Executive findings

- Producer already has an optional, bounded external Bloodshot CLI bridge. Replacing the entire application to adopt Bloodshot is unnecessary. First exercise and expand this existing adapter behind its current trust boundary.
- Blood is a systems language with ownership/effects, a native compiler, C interoperability, incremental compiler database, a VM test lane and native UI libraries. Bloodshot is a separate renderer/compositor, not a replacement DAW/NLE, capture service or browser runtime.
- Two **actual** compiler releases passed 145 tests each on a Linux x64 VM: 144 generated timeline parity cases plus one boundary test. This is behavioral evidence for a small pure module, not performance, Windows, native compilation, renderer quality or production parity evidence.
- Bloodshot currently pins Blood 0.0.23, although Blood 0.0.27 is latest. Do not upgrade the renderer's compiler until an upstream-compatible matrix is green.
- Windows is a candidate platform, not certified for this project. Blood publishes x64 Windows distributions; Bloodshot Windows support is an experimental headless source-build path, without a published Windows artifact. The customer's GPU/driver, native toolchain, codec and device compatibility must be tested.
- No production component, dependency, workflow, setting or existing file is changed by this experiment. Keep this branch separate; no auto-merge or production deployment.

## Source and version ledger

| Component | Verified revision/version | Primary source |
|---|---|---|
| Producer | f495d20358afb5932d0b99fc859e5fc99f13b215; 2,292 tracked blobs in complete recursive tree | [baseline](https://github.com/byronwade/producer.byronwade.com/tree/f495d20358afb5932d0b99fc859e5fc99f13b215) |
| Blood | published 0.0.27; upstream dev 5ef84b095e291cbdfd22fcb68bb6727911fd5e90 | [release](https://github.com/anomalyco/blood/releases/tag/v0.0.27), [dev snapshot](https://github.com/anomalyco/blood/tree/5ef84b095e291cbdfd22fcb68bb6727911fd5e90) |
| Bloodshot | 0.1.0; dev 49b0ee264a039d4220026524b552a0f10b439f08; pins Blood 0.0.23 | [source snapshot](https://github.com/anomalyco/bloodshot/tree/49b0ee264a039d4220026524b552a0f10b439f08), [Blood pinned release](https://github.com/anomalyco/blood/releases/tag/v0.0.23) |

Blood and Bloodshot upstream licenses are MIT; inspect bundled notices and dependency/media/plugin licenses independently before redistribution. Latest means the upstream release API and source available on the audit date, not a promise of stability. Source statements below are upstream documentation, not measured Producer compatibility.

### Blood feature assessment

| Capability | Engineering consequence |
|---|---|
| Ownership, effects, native code, C ABI, explicit error handling | Useful candidate for isolated CPU-heavy data transforms and agent-authored tools. Validate ABI ownership, alignment, calling conventions, error propagation and cross-thread safety; no direct Rust ABI. |
| Incremental check/test, VM tests, compiler cache and property/fuzz testing | Promising for edit/test loops; measure clean and incremental builds with comparable caches and hardware. No extrapolation from upstream compiler anecdotes. |
| Native UI: retained/declarative layout, controls, state, spring animation, virtualized keyed lists | Can prototype tabs, dock panes, inspector and virtualized lists. Producer tab/workspace routing, accessibility, keyboard navigation, file dialogs, text editing, drag/drop and custom plot rendering still require app-level implementation and tests. |
| Native desktop Windows backed by Win32/D3D12/DirectWrite | Not an HTML/CSS/JS host; no automatic translation of DOM, CSS, Three.js or Tauri invoke APIs. Windows desktop notifications/credential features are incomplete in upstream docs; keep established platform adapters. |
| Canvas primitives | Documented bounded canvas (256 strokes, 128 triangles): unsuitable as-is for a large zoomable timeline/waveform or 3D viewport. Use dedicated batched GPU renderer or retain WebView. |
| 0.0.27 adds MCP packages, font/parquet support, ownership tightening, archive pins, TLS/crypto features with disabled/fail-closed behavior | Candidate for future typed tools and data workflows; no direct drop-in MCP/provider/secret replacement. TLS/crypto has not been independently audited here; maintain Rust transport/security. Breaking changes and pinned stores require exact toolchain lock and upgrade CI. |

### Bloodshot feature assessment

Upstream describes GPU raster/path-traced 3D, procedural SDF (up to 1024³), PBR/materials, glTF/GLB, skeletal/morph animation, rigging/visemes, simulation, 2D, composition, timeline and CLI frame rendering. This is a candidate for **offline** shots, graphics, animation and deterministic-by-design frame jobs. None of these features was executed in this environment. Validate actual asset support, renderer output, memory and deterministic behavior; frame independence does not prove cross-device bitwise output. It does not establish capture-device support, synchronized audio, realtime preview, interactive selection, general-purpose 3D modeling, full NLE timeline semantics or editability of exported assets. No automatic Blender/Three.js project conversion.

## Existing architecture and migration boundaries

Repository sources: [architecture](https://github.com/byronwade/producer.byronwade.com/blob/f495d20358afb5932d0b99fc859e5fc99f13b215/docs/ARCHITECTURE.md), [movie editor](https://github.com/byronwade/producer.byronwade.com/blob/f495d20358afb5932d0b99fc859e5fc99f13b215/docs/Movie-editor.md), [engineering](https://github.com/byronwade/producer.byronwade.com/blob/f495d20358afb5932d0b99fc859e5fc99f13b215/docs/ENGINEERING-v1.md), [connected tools](https://github.com/byronwade/producer.byronwade.com/blob/f495d20358afb5932d0b99fc859e5fc99f13b215/crates/CONNECTED.md).

| Existing system / source anchor | Contract to preserve | Recommendation |
|---|---|---|
| Rust workspace root `Cargo.toml`: bloodshot-core, libobs-sys, obs-bridge, producer-mcp, studio-app | Five crates; release/install, platform dependencies, typed serialization and error behavior | Keep native Rust/Tauri host initially; use isolated executable boundaries before C ABI. |
| `studio-ui/`, Tauri v2 host and WebView2 | Vanilla HTML/CSS/ES2022 without bundler; production/workspace tabs, dynamic assistant shell, inspectors, shortcuts, keyboard focus, accessibility, theme, undo/redo | Native Blood UI shell is a later optional alternative, not a web migration. Prototype separate read-only workspace/tabs; keep old UI usable. |
| `studio-ui/harness-client.js`, studio-app control server and Tauri commands | Typed harness calls via Tauri or loopback random port/capability with bounded HTTP/SSE; some native commands only available via Tauri | Keep the Rust host as sole broker. Explicit allowlist and adapter for native-only routes; no broad unauthenticated localhost access. |
| `libobs-sys`, `obs-bridge`, preview_server.rs | libobs 33.0.3, Windows WASAPI; single OBS owner thread; capture callbacks must not encode/network; bounded single latest-frame preview slot | Keep existing OBS ownership, audio sync, capture, encoder/streaming, recording and driver integration. Use OBS snapshots/API only; never run a second competing capture owner. |
| FFmpeg and 21 connected executables (20 media binaries + bloodshot-qa), plus 19 experimental standalone crates documented separately | FFmpeg 9.1 pinned existing Windows CI; media subprocess timeouts, bounded inputs, artifact types (23 documented), Python exports, executable and JSON protocols | Preserve executables and their licenses. Do not rewrite copied tools. Introduce provider adapter and parity fixtures per tool; keep FFmpeg 9.1 separate from Bloodshot's 8.1.3 runtime. |
| `crates/studio-app/src/bloodshot.rs`, bloodshot_tools.rs, bloodshot-core | Existing optional `bloodshot.exe` discovery via PRODUCER_BLOODSHOT_BIN/LOGICCUT_BLOODSHOT_BIN and bin locations; main-window-only action, no loopback HTTP exposure; allowlisted celadon/copper_relay, frame cap 600, jobs 8GB/16 processes; Rust core and FFmpeg integration | **First integration target**: validate Windows CLI artifacts and exact existing probe/render contract. Preserve containment, timeout, cancellation, output paths and fallback; do not expose arbitrary rendering or commands to assistants. |
| `studio-ui/movie-model.js` | Integer record frames; source time seconds; rational rates, inclusive start/exclusive end; sourceAt/splitAt; speed, reverse, linked tracks, split, trim, ripple, history, audio, camera decisions, export | Pure data kernel is the first language experiment. Shadow-compare before allowing any write; keep JS model as oracle and fallback. |
| Movie editor bounds (docs) | 128 tracks, 20,000 placements, 4,096 assets, 10,000 camera decisions, 24h timeline, 64 movies per production | Stress test all bounds; do not replace bounded state with unbounded allocations. Validate malformed and overflow inputs. |
| `studio-ui/stage3d.js` | Lazy Three.js renderer (~630 KB documented), validated geometry, 2.5M vertices/3M triangles bounds, bounded cache, picking, transforms, interactive cameras, Blender/GLB import through creative tooling | Keep interactive Three.js/Blender path. Add offline Bloodshot rendering with provenance and artifact adapter; compare scene transforms, cameras, clipping, materials, color space, alpha and depth. |
| `harness/scene_graph.rs` | producer-scene-graph/1, stable IDs, 4K nodes, 12K edges, history 50, revisioned undo; measured/reconstructed/inferred/generated provenance | Scene serialization is authority, renderer is consumer. No renderer-owned canonical edits. Ensure stable UUIDs, units, handedness, revision and provenance. |
| `producer-mcp`, assistant.rs, `studio-ui/studio-actions.js` | Provider-independent orchestration, studio-actions/v1 typed allowlist, stale revisions, operator approval, redaction, DPAPI credentials, Rust TLS/ring/reqwest and process Job Objects | Keep security-sensitive AI orchestration, provider transports, scheduling and approvals. Blood workers receive only bounded sanitized data; no keys or direct provider/live device access. |
| `.github/workflows/windows.yml` | Existing main PR workflow Rust 1.91.1, cargo check --workspace --tests --locked, hash-pinned FFmpeg 9.1 and offline media tests | Existing CI stays unchanged. Local Windows experiment first; deliberately opt in to any later paid CI jobs. |

This is a subsystem audit of the complete tree inventory, contracts and key source files, not line-by-line certification of every tracked file, external dependency, GPU driver, codec or tool. LogicCut's independent project and DITS research engine are out of scope.

## Windows x64 feasibility

| Layer | Upstream status / gate |
|---|---|
| Blood compiler | x64 Windows release ZIP; native MSVC ABI exe/cdylib target, not staticlib on this target; official native toolchain needs supported Clang (16+), lld-link, MSVC C++ tools and Windows SDK. Verify compiler package SHA-256 and exact compiler+store pair; test both Debug and Release. |
| Blood UI | Native Win32/D3D12/DirectWrite implementation documented; compiler bootstrap CI exists but full GUI/ABI validation after store changes is not locally verified. Test actual window input, scaling, multi-monitor, keyboard/IME, accessibility, DPI and device loss. |
| Bloodshot | Experimental Windows headless source build; documented LLVM 19+, MSVC SDK, Git, optional glslc; pinned Blood 0.0.23, wgpu 29.0.1.1, FFmpeg 8.1.3 shared and zlib 1.3.2. Windows CLI release binary not published upstream; use supported review path rather than frames/update commands that aren't shipped/supported. |
| GPU | Prefer Vulkan or D3D12 with DXC per upstream; FXC can fall back to CPU for scene3D/material/volume limitations. CPU BGRA readback can be costly. NVENC/Media Foundation depends on device/driver/encoder. Capture actual selected backend, fallback flags, GPU LUID, VRAM, driver and output codec. Never claim GPU acceleration from command success. |
| Isolation/packaging | Side-by-side versioned directory with pinned DLLs; absolute paths and explicit DLL search directories. Do not place Bloodshot FFmpeg DLLs in Producer FFmpeg/OBS directories or alter global PATH. Retain Job Object limits and signer/hash verification. Inspect distribution notices and codecs before packaging. |

Recommended workstation: run Windows x64 local pilot on the actual Producer machine before considering CI. Record OS build, CPU, RAM, GPU, VRAM, driver, monitors, devices and installed build tools. WSL/Linux is suitable for pure tests but cannot qualify Windows desktop, WASAPI or Windows process containment.

## How to run the isolated probe

Use an installed official Blood release (0.0.23 or 0.0.27) with its matching standard store and Node.js. From repo root:

```sh
cd experiments/blood-migration
node generate-parity.cjs
blood check
blood test --engine vm
```

For native validation on Windows with the supported compiler toolchain:
```powershell
blood --version
node generate-parity.cjs
blood check
blood test --engine native
blood test --engine native --release
blood run
blood run --release
```
Record exit codes and complete logs; the smoke executable should return 0. The test VM is not the native linker or runtime. Generated tests are ignored; run the generator before testing (otherwise only the boundary test exists). See [EVIDENCE.md](EVIDENCE.md) and [BENCHMARK-PLAN.md](BENCHMARK-PLAN.md). No package download, service, secrets, network, camera or renderer is needed by the probe itself.
