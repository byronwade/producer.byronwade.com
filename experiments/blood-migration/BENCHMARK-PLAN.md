# Phased migration, qualification and benchmark plan

## Guardrails

Keep main, application data formats, current UI, OBS and security broker unchanged. Never auto-merge this experiment. No new paid API or paid CI without explicit budget. All phase changes additive and feature-flagged; default routes remain existing implementations. Use isolated working copies, generated synthetic assets, copy-only projects, allowlisted tools and cancellable processes. Keep logs and artifacts local unless separately authorized. Network disabled for parity tests; no provider credentials. A renderer/tool failure must not corrupt scene/project files or disrupt active capture.

| Phase | Deliverable | Exit criteria | Revert |
|---|---|---|---|
| 0: baseline | Pin revisions; run repository Windows build/test and capture representative project fixtures with synthetic assets. Measure existing app first. | Existing native test and media contracts green or documented baseline failures; original output hashes, logs, timings, hardware and settings saved. | No change. |
| 1: compiler qualification | Run this probe on Windows x64 with 0.0.23 and 0.0.27 in separate stores; build native exe, debug/release, validate exit/error codes; C ABI test harness with Rust later. | 145/145 VM and 145/145 native each, smoke exit 0, no leaked handle; sanitizer/fuzz where supported; Windows installer/package hashes verified. | Remove isolated tools. |
| 2: existing Bloodshot adapter | Build pinned source in isolated directory; run supported review command on both allowlisted scenes via CLI, then existing Tauri bridge. Test missing exe, invalid frame, timeout, cancellation, job limits, malicious paths, missing DLLs, renderer failure. | Actual GPU backend recorded; artifact validates dimensions, duration/frame count, alpha/color, hashes; existing CLI and UI contract intact; no secret/path escape; no capture interruption. | Unset configured exe, keep existing renderer. |
| 3: timeline shadow kernel | Expand pure model to trim, ripple, linked and locked tracks, variable rates, audio offsets, transitions, history and limits. Versioned IPC with checked integer bounds, finite values, revision and validation. JS stays authoritative. | Exact structural parity, 1e-9 s where meaningful; randomized/property corpus with reproducible seeds, malformed inputs rejected, undo/redo identical; performance gate met. | Disable shadow worker; no migration of data. |
| 4: offline scene/render worker | Map canonical scene graph into sanitized Bloodshot jobs; GLB fixtures for scale/orientation, materials, skeletons, cameras, lighting, particle/volume, text, depth/alpha. Use explicit missing-feature fallback. Preserve Blender/Three.js editability. | Artifacts pass oracle validation, no dependency collision, existing data/render paths still work; quality review and resource limits pass. | Use old export/renderer. |
| 5: native UI sandbox | Separate executable read-only viewer with tab stack, tabs/docking, virtualized asset list, inspector, timeline canvas and viewports. Route through narrow broker; no raw unrestricted native command endpoint. | Inputs/focus/IME, keyboard accessibility, multi-monitor/DPI, tab reorder/restore, drag/drop, frame pacing, raster performance and screenshots pass agreed acceptance. | Keep WebView2 UI; no project conversion. |
| 6: selective integration | Enable only proven workers one at a time on a local copy; run Rust/Windows/JS regression, packaged offline install, soak capture/record/stream/export then test rollback. | Signed-off native support, complete regression and resource/quality targets; user opts into replacement. | Feature flag off; retain original files and binaries. |

Do not start a full Rust rewrite without evidence from phases 1–6 and explicit approval. Estimated sequence depends on actual Windows toolchain/GPU and test outcomes; no calendar or speedup commitment.

## Benchmark design

Run on the same Windows x64 machine, fixed power plan, resolution, driver, display refresh, codecs, media, GPU adapter and build mode. Record versions, source hashes, CPU/GPU/RAM/VRAM, OS/build, GPU driver, release flags, backend, task sizes, output hashes and baseline failures. Use separate pinned DLL directories. Supersede any baseline only by rerunning both apples-to-apples. For native vs JavaScript timeline comparisons, benchmark both pure kernels in-process and request-to-result IPC end-to-end; the latter is the relevant user experience. Do not compare VM to optimized JS or native release and call it language performance.

| Workload | Baseline / candidate | Measurement | Proposed promotion gate (not measurements) |
|---|---|---|---|
| Compiler | existing JS validation + Rust workspace relevant checks vs equivalent changed Blood module; clean and warm separately | wall-clock clean/incremental check/test/build; test count, cache footprint | Report all; no direct full-project-vs-module claim. |
| Timeline | JS movie-model vs Blood release native + broker | 1, 100, 1k, 20k clips; 128 tracks; split/trim/ripple/undo; 24, 30k/1001, 60, 60k/1001; p50/p95/p99, alloc/peak RSS, throughput | 100% parity, bounded input; p95 end-to-end no more than 5% worse; prefer at least 20% improvement in a demonstrated bottleneck before replacement. |
| UI | actual WebView2 vs standalone Blood UI on identical scripted tasks | first paint/startup, tab switching, scroll, drag, video interaction, timeline zoom; 1080p and 4K; ETW/PresentMon frame intervals, input-to-display, RSS | No UI/keyboard/accessibility regressions; p95 frame interval <=16.7 ms for a simple 60 Hz interactive scenario; comparable workload and no worse tail/input latency than baseline. |
| Capture | current libobs path, with worker off vs active | same devices; OBS stats dropped/lagged frames, CPU/GPU, audio/video timestamps, latency, 30 min + 2h soak | No new capture/encoding failures, deadlocks or unbounded queue; no material A/V drift or loss vs baseline. |
| Render/export | existing production tool or renderer with matched settings vs Bloodshot CLI | 1080p/4K 24/30/60 fps; simple 2D, PBR GLB, rigged and complex scenes; per frame p50/p95, encoding wall time, peak VRAM/RSS, backend/CPU fallback, artifact checks | Same required content, metadata, color and alpha; output quality approved; no resource cap violation; no unsupported feature silently substituted. |
| Media | existing FFmpeg 9.1 workflows vs candidate adapter only where meaningful | identical codec/preset/bit depth/audio/sample rate, pixel formats, GOP, scaling; ffprobe metadata, packet timestamps, frame/audio count, throughput | Contract parity and no quality degradation; never mix DLL versions. |
| AI/orchestration | Rust MCP/harness with deterministic mocked responses, worker off/on | p95 dispatch, cancellation, retries, invalid schema, stale revisions, concurrency, CPU/memory, no outbound requests | Zero unauthorized actions, secret leaks or duplicated execution; existing approval/allowlist semantics, bounded queues and successful cancellation. |
| Startup/shutdown | packaged Windows app vs app + sidecar | first launch cold/warm, idle RSS, shutdown, crash recovery, job children cleanup | No orphan process, data corruption or new ports; fallback available and startup p95 <= baseline + 5% unless explicitly justified. |

Measurement protocol: 5 warm-ups then at least 30 independent measured iterations for short tasks; at least 5 runs for long exports/soaks; randomize/interleave baseline/candidate order. Capture raw per-iteration observations and sizes in CSV/JSON, include medians, percentile method, bootstrap confidence intervals for median difference, max values and failure counts. No dropped outliers without recorded reason. Cold boot/clean cache and warm caches are separate; never force OS cache flush on a production machine. Capture wall time and CPU time via monotonic clock; ETW/PresentMon/WPR/WPA or equivalent for Windows UI; OBS stats for capture; ffprobe for media; Windows process counters and actual GPU adapter/backend logs; external wall-clock cross-check. For image quality use exact hash where appropriate (same backend/settings), per-pixel/tolerant checks only with predefined thresholds, SSIM/PSNR on matched reference render plus visual review and semantic checks. Across GPUs report differences, not blanket determinism. No paid CI needed for first local qualification.

Suggested raw CSV schema:
```text
run_id,utc,baseline_commit,implementation,compiler,os,cpu,gpu,driver,backend,build_mode,cache_mode,fixture_sha256,workload,dimensions,iteration,wall_ms,cpu_ms,peak_rss_bytes,peak_vram_bytes,present_p95_ms,output_sha256,exit_code,errors,notes
```
Acceptance gate decisions are engineering proposals, not established SLAs. Collect initial baseline, agree thresholds and freeze them before candidate measurement. Record failed/skipped/unsupported cases rather than silently excluding them.

## Boundary protocol for future work

Start with a child process and versioned, size-bounded JSON messages over stdin/stdout (no server/listening socket). Include protocol version, operation allowlist, request ID, expected revision, limits, deadline and validated input; reply with request ID, typed result/error and metrics. Rust verifies response schema/limits and revision before applying; read-only shadow worker during qualification. Restrict stderr and redact logs. Child runs under current Job Object containment, no credential/environment inheritance beyond required allowlist, no arbitrary file paths, no shell expansion. If IPC overhead fails the benchmark, consider C ABI with explicit allocator owner, buffer lengths, repr-C types, error/status values, panic/unwind barriers, ABI version and thread-affinity tests. Keep borrowed data lifetime explicit; never expose Rust internal layouts or OBS handles directly.

## Immediate execution order on Windows

1. Clone/check out this experiment only; inspect current main SHA without writing it.
2. Install checksum-pinned release archives and supported MSVC/SDK/Clang/lld-link toolchain using official instructions; do not replace existing Rust/FFmpeg environment.
3. Run Node generator and Blood VM/native tests for each version with independent stores; save full logs.
4. Build Bloodshot using its pinned upstream Windows headless procedure; use source-build instructions at exact snapshot, verify dependencies and record fallback/driver/backend. Do not use latest Blood with pinned source arbitrarily.
5. Exercise existing optional CLI adapter, both scenes and refusal cases. Compare artifact metadata and visually review output. Record the first performance baseline before proposing any replacement.
6. Run phase 3 only after qualification. Keep phase 4/5 optional and do not touch main until evidence and a separate integration review.

If native compiler, renderer, GPU or SDK compatibility fails, freeze at the preceding phase, document the precise error and retain the existing Rust/WebView/OBS stack.
