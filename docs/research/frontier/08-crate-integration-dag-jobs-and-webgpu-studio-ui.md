# Frontier 08: Connecting the 34 experimental crates, DAG job orchestration, and WebGPU Studio UI

**Maturity:** Design

Domain monograph supporting the [2026 recursive technology frontier synthesis](../recursive-technology-frontier-2026.md).
Subordinate to [README.md](../../../README.md), [crates/CONNECTED.md](../../../crates/CONNECTED.md),
[crates/CONNECTING.md](../../../crates/CONNECTING.md), and [Production-scale.md](../../Production-scale.md).
Labels: **[local]**, **[literature]**, **[external]**, **[modeled]**.

## 1. Architectural friction across 34 unconnected crates

**[local]** Producer carries 4 root workspace crates (`Cargo.toml:2`), 6 connected standalone
media crates (`crates/CONNECTED.md`), and **34 standalone experimental crates** (each its own
`[workspace]` + `Cargo.lock`). Four structural barriers prevent connecting them cleanly:

1. **Manual vendoring & disjoint workspaces [local]:** Every crate needs a separate
   `--manifest-path` release build, manual SHA-256 table in `CONNECTED.md`, manual row in
   `tool_jobs/tools.rs:60`, entry in `scripts/assemble_preview.py:21`, and bespoke JS panel
   in `studio-ui/tool-jobs.js` (`CONNECTING.md:14-24`).
2. **Single-subject `Takes::Clip | Takes::Export` boundary [local]:**
   `tool_jobs/tools.rs:9-15,34-44` and `movie/handoff.rs:32-47` authorize strictly **one** clip
   or export per job and ban paths in settings. This blocks multi-clip inputs (`media-check`,
   `media-color`, `media-assemble`, `media-thumbs`), folder scans (`media-library`,
   `media-proxy`), persistent SQLite state (`media-library/src/store.rs:112-115`), and
   source-less procedural jobs (`media-codefilm`).
3. **Fragmented, competing schedulers [local]:** `tool_jobs.rs:474` (1 active + 10 waiting,
   persisted atomic `record.json`, Job Object limits), `movie.rs:522,733` (RAM-only serial
   thread, no limits), experimental `media-jobs` (**Windows-only `compile_error!`, priority
   queue, crash journal, SHA-256 cache, Win32 Job Object Freeze preemption during live
   recording** at `media-jobs/src/process.rs:20,128-167`), and experimental `media-flow`
   (16-engine human-gated DAG runner referencing 11+ unbundled binaries at
   `media-flow/src/engine.rs:42-120`).
4. **Inconsistent IPC / runtime assumptions [local]:** `media-check` shells out to `python` +
   `studio_movie.py` (blocked by `tool_jobs/run.rs:68`'s stripped `PATH`); `media-codefilm`
   needs Edge/Chrome + loopback HTTP; `media-thumbs` uses Windows WinRT + optional
   `media-matte`; `media-jobs` uses persistent NDJSON `serve` instead of
   `PRESET OUTPUT_DIR --json-result`.

## 2. Verified `studio-ui` rendering & scaling bottlenecks

**[local]** Producer's WebView2 UI mixes one excellent Worker/`OffscreenCanvas` component
(`studio-ui/levels.js:82-84,211-227`) with severe DOM/main-thread ceilings elsewhere:

| Surface | Bottleneck & exact ceiling **[local]** | Exact source **[local]** |
| --- | --- | --- |
| Movie timeline (`20k` clips, `128` tracks) | `drawTracks()` swaps entire `.movie-lanes` subtree (`existing.replaceWith(lanes)`) and ruler on every scroll/zoom/edit/strip arrival. Zoomed out, it renders up to **20,000 `<button>` nodes + synchronous `<canvas class="movie-wave">` draws up to `8192 px` wide** on the main thread | `studio-ui/movie.js:1894,1968-1990,2048-2085`; `movie-model.js:175-177,203` |
| Timeline drag / snapping | `gestureFrame()` scans all `seq.data.clips` (up to `20,000`) every frame; `timeStart()` allocates `~40,000` snap points scanned linearly by `snapPoint()` on every `pointermove` | `studio-ui/movie.js:1639-1646,2102-2110,2132-2133` |
| Movie preview playback | DOM-composited `<video>`/`<img>`/SVG `<feColorMatrix>`, capped at `16` simultaneous layers; `rAF` re-seeks whenever drift `> 88 ms`; ProRes/FFV1/reverse/keying fall back to IPC single-frame stills (`LRU 4`) | `studio-ui/movie.js:1430-1466,1615-1635,1666,1680-1683,1793-1805` |
| 3D stage (`stage3d.js`) | `Three.js` `WebGLRenderer` accepts `2.5M` verts / `3M` tris and runs unindexed CPU `ray.intersectObjects(pickable, false)` on pointer click; allocates `1536x256` `CanvasTexture` per 3D text object; `structuredClone` on drag start | `studio-ui/stage3d.js:18,87-103,250-262,307-315,353-355` |
| Video scopes (`scopes/`) | Untagged/HDR (`color === 'other'`) copies every full-res frame via 2D `<canvas>` `drawImage` -> `texImage2D`; polls WebGL2 PBO every `5 ms` (`setTimeout(pump, 5)`); rebuilds SVG graticule via `innerHTML` | `studio-ui/scopes/gpu.js:199-207,250-264`; `scopes.js:244,343` |
| Multiview board (`board.js`) | Blits single MJPEG `Image` across up to `16` 2D canvases every `84 ms`; `>16` scenes rotate every `1300 ms`, tearing down & rebuilding native `obs_view_t` each flip | `studio-ui/board.js:55-86` |
| Polling timer sprawl | **7 concurrent timers:** `250/500 ms` `poll()` (`studio.js`), `500 ms` `graphics.js`, `600 ms` `designer.js`, `420/240 ms` `crew.js`, `84 ms` `board.js`, `250 ms` `live-board.js`, `5 ms` `scopes.js` | `studio.js:1330`, `graphics.js:415`, `designer.js:1316`, `crew.js:505-506`, `board.js:85`, `live-board.js:354`, `scopes.js:343` |

## 3. Primary-source frontier evaluation

### A. Tiered workspace + unified DAG job engine

- **Grouped multi-command workspace binaries (replacing 35 disjoint workspaces):** Keep
  `producer.exe` small and isolated while consolidating graduated pure-Rust crates into 3–4
  feature-grouped sidecar binaries (`producer-media.exe`, `producer-ai.exe`,
  `producer-trust.exe`, `producer-live.exe`) sharing one Cargo workspace/lockfile, one
  `media-core` version, and one `cargo-deny` policy.
- **Content-addressed BLAKE3 DAG cache + Win32 Freeze preemption:** Merge `media-jobs`'s
  live-recording Job Object Freeze (`process.rs:20,128-167`), priority queue, crash journal,
  and cache into `tool_jobs` (plus POSIX `SIGSTOP`/cgroup equivalent for non-Windows ports),
  using **BLAKE3 (`CC0-1.0 OR Apache-2.0`)** cache keys over `(tool_id, preset, tool_ver,
  input_file_hashes, canonical_settings)` — Bazel/Salsa-style incremental memoization across
  `media-flow` DAG stages.
- **Capability-scoped `Takes` expansion:** Extend `tool_jobs/tools.rs` from single
  `Clip | Export` to typed grants (`ClipSet`, `ProjectSnapshot`, `CatalogDb`, `Procedural`)
  issued exclusively by Rust from validated project records — preserving zero raw paths in
  settings/results and `Caller::Person` gating on human-approval pauses.

### B. WebCodecs + WebGPU + `OffscreenCanvas` NLE UI (Chromium / WebView2)

| Component | Modern WebView2/Chromium primitive **[external]** | Scaling win **[modeled]** |
| --- | --- | --- |
| Timeline (`movie.js`) | Single Worker `OffscreenCanvas` (matching `studio-ui/levels.js`) + sorted interval tree for clip hit-testing & snap points | Replaces `20,000` DOM nodes & `O(N)` drag scans with `O(log N + K_visible)` `120 Hz` pan/zoom/drag & tiled cached waveform strips |
| Video preview compositor | **WebCodecs (`VideoDecoder`)** -> **WebGPU `importExternalTexture`** (`WGSL` blend/color/key/LUT shaders) inside a Web Worker + `OffscreenCanvas` | Replaces 16-`<video>` DOM re-seek stutter (`>88 ms` jitter) with frame-accurate shared playback/scrubbing; falls back cleanly to `media-proxy` H.264/HEVC or native IPC still for exotic codecs (ProRes/FFV1/EXR) |
| Waveform / Vectorscope | **WebGPU compute shaders** binning active `texture_external` directly in VRAM into small histogram/vectorscope buffers | Eliminates HDR 2D-`<canvas>` CPU readback copies and `5 ms` PBO polling (`scopes/gpu.js:199-207`) |
| 3D viewport raycasting | **`three-mesh-bvh`** (`MIT`) spatial BVH over Three.js `BufferGeometry` | Reduces `3M`-triangle click pick from multi-second main-thread stall to `< 1 ms` **[modeled]** |
| Polling consolidation | Single backend event push stream (`tauri::Emitter` / Server-Sent events on `control_server`) replacing 7 independent `setInterval` loops | Cuts idle IPC/owner-thread churn to near zero while keeping instant press/focus feedback |

## 4. Wave-3 adversarial critique & falsifiers

- **Reject — linking all 34 experimental crates into `producer.exe`:** Destroys compile times,
  expands crash/CVE blast radius inside the live broadcast process, and breaks `ENGINEERING-v1.md`
  process isolation. Always run offline media/ML/interchange tools in Job-Object-bounded
  sidecar worker binaries.
- **Reject — building a 35-binary distribution:** Packaging 35 separate Rust executables
  duplicates `std`/`serde`/`rusqlite`/`ort` code and explodes update/signing size. Group into
  3–4 sidecar multi-call binaries (`producer-media`, `producer-ai`, `producer-trust`).
- **Keep `media-flow` declarative, not Turing-complete:** Preserve finite acyclic DAG
  validation (`recipe.rs`), explicit `Caller::Person` approval pauses, and provenance traces.
- **WebGPU fallback discipline:** WebView2 hardware/VDI quirks still require graceful fallback
  to WebGL2/Canvas2D + `media-proxy` when `navigator.gpu` is unavailable or software-rasterized.
- **Falsifier:** Timeline virtualization fails acceptance if a synthetic `20,000`-clip /
  `128`-track project drops below `60 fps` (p95 frame time `> 16.6 ms`) during continuous zoom/
  drag in WebView2, or if `snapPoint` exceeds `1 ms` per pointer event. Unified DAG caching
  fails if a mutated input file ever produces a stale cache hit or if live OBS recording drops
  a single frame while a frozen offline job waits.

## 5. Verdicts

| Candidate | Verdict | Target files / crates |
| --- | --- | --- |
| Timeline interval tree (`O(log N)`) + Worker `OffscreenCanvas` virtualized lanes/waveforms | **Adopt** | `studio-ui/movie.js`, `movie-model.js` |
| `three-mesh-bvh` (`MIT`) for `stage3d.js` picking + replace 7 polling timers with event push | **Adopt** | `studio-ui/stage3d.js`, `studio.js`, `board.js`, `crew.js` |
| Merge `media-jobs` Job Object Freeze preemption, crash journal & BLAKE3 DAG cache into `tool_jobs`; expand `Takes` grants | **Prototype** | `tool_jobs/`, `crates/media-jobs`, `crates/media-flow` |
| Consolidate graduated experimental crates into 3–4 grouped sidecar binaries (keeping `producer.exe` isolated) | **Prototype** | `Cargo.toml`, `scripts/assemble_preview.py`, `crates/CONNECTED.md` |
| WebCodecs + WebGPU `importExternalTexture` preview compositor + compute-shader scopes (`OffscreenCanvas`) | **Prototype** | `studio-ui/movie.js`, `studio-ui/scopes/`, `media-proxy` |
| Linking all 34 experimental crates directly into `producer.exe` or shipping 35 separate exes | **Reject** | Violates isolation, binary-size, and update budgets |
| Unbounded dynamic DAG execution skipping human approval pauses | **Reject** | Violates `media-flow` & `AGENTS.md` human-control contract |
