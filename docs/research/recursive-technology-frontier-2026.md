# Recursive technology frontier synthesis (2026)

**Maturity:** Design

This synthesis consolidates a three-wave, read-only architecture and primary-source
evaluation of Producer (`producer.byronwade.com`) at baseline commit
`8246d10714d217f84e4279e4edac379392379574` (`1.1.0-preview.2` working tree on `main`,
published `1.0.1`, Windows x64, `libobs 33.0.3`, Tauri v2 / WebView2, `rustc 1.91.1`,
`GPL-2.0-or-later`). It is strictly subordinate to [README.md](../../README.md),
[ENGINEERING-v1.md](../ENGINEERING-v1.md), [crates/CONNECTED.md](../../crates/CONNECTED.md),
[CONTRIBUTING.md](../../CONTRIBUTING.md), and [RESEARCH.md](../../RESEARCH.md). Nothing in
this document changes product maturity, shipped capabilities, or live execution authority.

## Method and evidence labels

1. **Wave 1 (local audit & primary survey):** Four parallel read-only audits inspected
   `crates/libobs-sys`, `crates/obs-bridge`, `crates/producer-mcp`, `crates/studio-app`,
   all 6 connected crates, key experimental crates (28+ inspected across 34 standalone
   crates), `scripts/`, and `studio-ui/` alongside primary literature, RFCs, standards, and
   crates.io metadata.
2. **Wave 2 (domain deep-dives):** Eight monographs resolved technical interactions, modeled
   scaling/latency/storage ceilings, checked exact `path:line` citations, and separated
   implemented local assets from unimplemented capabilities.
3. **Wave 3 (adversarial gate audit):** Every candidate proposal was stress-tested against
   Producer's `GPL-2.0-or-later` vs `GPL-2.0` license rules, `libobs 33.0.3` real-time
   callback invariants, Windows x64 / WebView2 / single-owner-thread constraints, offline-first
   privacy, human-in-the-loop approval rules, and maintenance complexity.

Labels used across this synthesis and all eight monographs:

- **[local]** — verified directly in this checkout with exact `path:line` citations (not a published benchmark).
- **[literature]** — peer-reviewed paper, arXiv preprint, IETF RFC, ITU/SMPTE/C2PA/Khronos spec claim (not reproduced by Producer).
- **[external]** — third-party crate, SDK, or OS documentation (not verified by Producer runtime tests).
- **[modeled]** — arithmetic derived from stated assumptions (not a measurement or product claim).

## Top 12 verified local bottlenecks and defects

| # | Area | Finding at `8246d107` **[local]** | Exact source **[local]** | Monograph |
| --- | --- | --- | --- | --- |
| 1 | Unwired preview scaling & keepalive | `api('preview')` passes `{}` and `design_view` omits `place`, defeating viewport downscaling (`1080p` Q95 4:4:4 always) and leaving `Awake.seen` dead | `studio-ui/studio.js:6,84`; `designer.js:1229`; `lib.rs:600-630`; `phase6.rs:914-916`; `camera_awake.rs:319-326` | [01](frontier/01-zero-copy-preview-capture-and-obs-runtime.md) |
| 2 | 6-copy MJPEG preview + lock contention | `encode()` runs up to `11.06 MB` `memcmp` inside `s.staging.lock()`, per-frame WIC `HGLOBAL`/COM allocs, hardcoded BT.709 limited matrix on direct YUV taps, and unnecessary teardown on every `obs_start_recording` | `preview_server.rs:364-417,880-889`; `windows_jpeg.rs:36,73-140`; `video.rs:174-262`; `lib.rs:426-448` | [01](frontier/01-zero-copy-preview-capture-and-obs-runtime.md) |
| 3 | Real-time owner & callback hazards | Up to `15 s` blocking `thread::sleep` loops freeze `"producer-obs-owner"`; `delay.rs` has no byte cap on `15 min` delay; `native_delay` locks mutex in encoder callback; `native.rs` mutates `PATH` UB; `native_lines` skips `catch_unwind` and spawns uncapped `65 s` threads | `native_features.rs:382-401`; `native_recording.rs:272-300`; `delay.rs:16,294-332`; `native_delay.rs:88,114`; `native.rs:324-350,1010-1019`; `native_lines.rs:21-31,108-145` | [01](frontier/01-zero-copy-preview-capture-and-obs-runtime.md) |
| 4 | CPU-only export & chunk defects | All 54 `studio_movie.py` profiles use CPU encoders (`-threads:v 2`), 4K reversed clips explode to `100` FFmpeg passes/10 s **[modeled]**, `96 kHz` audio silently downsamples to `48 kHz` and back, chunk boundaries jump dynamics, `colr`/HDR tags omitted | `scripts/studio_movie.py:31,304-358,435,485-491,792-814,845-859,1036,1106,1145-1155,1187-1194,1218-1247` | [02](frontier/02-rust-media-engine-and-gpu-export.md) |
| 5 | Float drift & silent export failures | `Fraction` coerced to IEEE-754 `float` in seek/overlay/concat; `movie.rs` discards `stderr` to `Stdio::null()`, misattributes FFmpeg errors as AI-chat login errors, lacks disk/stall/RAM caps, leaks `palette.png`, caches `SHELF`/`READY` forever | `studio_movie.py:76,904,1077-1078,1309`; `movie.rs:329,522,598,604,628,688-706`; `ai_chat.rs:330`; `movie/exports.rs:12,94-103` | [02](frontier/02-rust-media-engine-and-gpu-export.md) |
| 6 | Prompt injection & unconfirmed live actions | `own/turn.rs` concatenates `Catalog`/`Studio`/`User` into one string; AI `scene:cut`/`studio:record` execute with zero confirmation; raw `/` bypasses allowlists; `copilot.js` leaks partial steps and drops undo on mixed steps; `producer-mcp` lacks `initialized` check, stdin cap, and `--` arg guard | `ai_chat/own/turn.rs:64-72`; `studio-actions.js:441-447,603-615`; `phase6.rs:508,549-586`; `copilot.js:244-275`; `producer-mcp/src/{lib,main,runner}.rs` | [03](frontier/03-deterministic-agentic-editing-and-mcp.md) |
| 7 | Zero neural ML in 10 vision/audio crates | All 10 experimental vision/audio crates are pure-Rust classical CV/DSP (`media-speakers`: `11.2%` DER on *synthetic* TTS; `media-matte` GrabCut; `media-reframe` no face detector; `media-voice` stationary MMSE-LSA) | `media-matte/src/object.rs:310`; `media-reframe/src/interest.rs:1`; `media-speakers/src/reliability.rs:109-114`; `media-restore/src/upscale.rs:288` | [04](frontier/04-local-multimodal-vision-speech-and-audio.md) |
| 8 | 4-crate FFmpeg pipe deadlock + pitch bug | `stdin` piped without draining `stderr` deadlocks 4 KB Windows pipe buffer across 4 crates; `media-music` `asetrate` shifts pitch up to `±51` cents | `media-sync/src/render.rs:58-100`; `media-matte/src/video.rs:484-504`; `media-reframe/src/render.rs:171-225`; `media-music/src/audio.rs:172-186` | [04](frontier/04-local-multimodal-vision-speech-and-audio.md) |
| 9 | Lighting & `camera-link` sync limits | Elgato HTTP sends 12 sequential requests/step (`9–40 s` fades **[modeled]**), rejects `.0`/`.255` host IPs, trips `held` on 1-unit mismatch; `camera-link` blocks Tokio on `std::sync::Mutex` `fs`, drops WS via `try_send`, lacks NTP/WHIP/SRT; `media-sync` rejects BWF `0` & caps drift at `±1000 ppm` | `lighting/adapter.rs:86-91,240-245`; `lighting.rs:28,451,617-620`; `camera-link/src/server.rs:341,638-703,753-812`; `media-sync/src/sync.rs:22`; `timecode.rs:12` | [05](frontier/05-multicam-sync-network-video-and-reality-engine.md) |
| 10 | Fragmented color & duplicate interchange | Four conflicting white levels/tonemaps (`100` Hable, `203` Mobius, `203` BT.2408, `300` OBS); Python `studio_movie_exchange.py` duplicates unused pure-Rust `media-interchange`; full-copy GLB hits `512 MB` after `~4` edits on `100 MB` model | `studio_movie.py:485-491`; `media-deliver/src/deliver.rs:129`; `media-master/src/color.rs:200`; `movie.rs:1066`; `docs/Animation.md` | [06](frontier/06-interchange-hdr-color-science-and-3d.md) |
| 11 | SSRF & license mismatch | `ai_chat/own.rs` skips public-IP pinning already solved in `media-models/src/net.rs`; `destination_test` probes LAN ports; `validate_paths` skips `"path"`/`"folder"`; `Originals` uses `DefaultHasher`; `CONTRIBUTING.md` says `GPL-2.0` vs `Cargo.toml` `GPL-2.0-or-later` | `ai_chat/own.rs:84-103`; `media-models/src/net.rs:102-117,183-194`; `phase6.rs:249-280`; `security.rs:124-184`; `media-core/src/originals.rs:13-29`; `CONTRIBUTING.md:3,10,44`; `Cargo.toml:7` | [07](frontier/07-provenance-c2pa-updates-and-supply-chain.md) |
| 12 | DOM timeline & crate-wiring wall | `.movie-lanes` swaps DOM up to `20,000` blocks + `8192 px` waveforms with `O(N)` drag/snap scans; `stage3d.js` runs unindexed CPU raycast on `3M` tris; 7 concurrent polling timers; `Takes::Clip\|Export` blocks multi-clip/DB/procedural tools | `studio-ui/movie.js:1639-1646,1968-1990,2048-2133`; `stage3d.js:18,313`; `tool_jobs/tools.rs:9-15,34-44`; `media-jobs/src/process.rs:20,128-167` | [08](frontier/08-crate-integration-dag-jobs-and-webgpu-studio-ui.md) |

## Hidden local assets inventory

**[local]** Contrary to assuming the experimental crates are stubs, every audited standalone
crate under `crates/` contains substantial tested Rust code waiting for clean integration:

| Tier | Crates | Key verified capability already written **[local]** |
| --- | --- | --- |
| **Connected (6)** | `media-{core,tools,deliver,transcript,captions,textedit}` | PSNR≥35 dB `nvenc`/`amf`/`qsv` selector (`media-deliver`); chunked resumable ASR (`media-transcript`); HDR caption fitter (`media-captions`); frame/sample-exact edit solver (`media-textedit`) |
| **High-leverage experimental** | `media-{interchange,check,color,master,proxy,library,index,find,notes}` | Pure-Rust `i128` rational OTIO/FCPXML/EDL (`media-interchange`); pre-render SSIM/story checker (`media-check`); 16-bit/f32 BT.2408 HDR master (`media-master`); OKLab 5-slider + `.cube` (`media-color`); SQLite FTS5 + redacted context packs (`media-index`); `ort` CLIP visual search (`media-find`); deterministic rule-based note diff (`media-notes`) |
| **Security, ops & orchestration** | `media-{trust,update,jobs,flow,models}` | Real `c2pa = "0.90"` + SHA-256 consent ledger (`media-trust`); Ed25519 updater + trial/rollback `studio-launcher` (`media-update`); Win32 Job Object Freeze preemption (`media-jobs`); human-gated DAG (`media-flow`); DNS-pinned SSRF-safe cloud bridge (`media-models`) |
| **Reality, sync & classical CV/DSP** | `camera-link`, `studio-room`, `media-{sync,matte,plate,reframe,restore,steady,speakers,voice,foley,music,camera,codefilm,thumbs,script,preprod,read,assemble}` | Browser WebRTC+OPFS mobile camera (`camera-link`); pure-data spatial constraint store (`studio-room`); GCC-PHAT drift sync (`media-sync`); GrabCut/clean-plate/3D-DCT/IC-LK/MMSE-LSA+WPE/5-pt SfM BA (classical only, 0 ML) |

## Wave-3 adversarial gate corrections

1. **License-string reconciliation (CRITICAL):** `Cargo.toml:7` and
   `THIRD_PARTY_NOTICES.md:3` declare `GPL-2.0-or-later`, whereas `CONTRIBUTING.md:3,10,44`
   states `GPL-2.0`. Reconcile `CONTRIBUTING.md` via maintainer sign-off before admitting any
   `Apache-2.0`-only crate, and prefer `MIT OR Apache-2.0` dual-licensed crates (`ort`,
   `c2pa`, `sqlite-vec`, `sacn`, `tough`, `moq-transport`, `blake3`, `rsmpeg`).
2. **Downgrade `usearch` & `otio-rs`:** Both are `Apache-2.0`-only (`otio-rs` also wraps C++).
   Use `sqlite-vec` (`MIT OR Apache-2.0`) alongside `media-index` SQLite FTS5 and promote
   Producer's own pure-Rust `media-interchange`.
3. **Downgrade `ICoreWebView2ExperimentalTextureStream` (`Prototype`, NOT `Adopt`):** Remains
   prerelease with documented HDR-resize and VDI software-fallback quirks **[external]**. Ship
   viewport scaling + reused WIC `IStream` + optional `obs_display_create` HWND first.
4. **Downgrade Vulkan Video (`VK_KHR_video_encode_av1`) (`Prototype`, NOT `Adopt`):** Driver
   GOP/P-frame maturity varies across GPUs and omits ProRes/DNxHD/FFV1/EXR. Keep FFmpeg
   NVENC/AMF/QSV as primary export encoders.
5. **Reject proprietary NDI SDK:** Incompatible with clean `GPL-2.0-or-later` bundling; use
   open standards (`WHIP RFC 9725`, `SRT`, `Enhanced RTMP v2`, `MOQT`).
6. **Reject in-process FFmpeg demuxing & 34-crate monolith linking:** Keep untrusted media
   parsers, ML runtimes, and offline jobs isolated inside Job-Object-bounded sidecar binaries
   grouped into 3–4 multi-call executables (never 35 duplicate binaries).
7. **Reject bundled multi-GB generative weights, autonomous on-air AI, and autonomous closed-loop
   lighting:** Preserve compact installer, `AGENTS.md` human-in-the-loop approval, and
   `Scene-lighting.md` safety contracts.
8. **Reject replacing `media-update` with `tauri-plugin-updater`:** Loses broadcast
   busy-holds and 2-start trial rollback (`studio-launcher`). Add TUF (`tough`) + delta
   fallback directly onto `media-update`.

## Master decision matrix

| Candidate | Verdict | Priority | License | Monograph | Key falsifier / gate |
| --- | --- | --- | --- | --- | --- |
| Wire `place` preview scaling + `live: true` heartbeat | **Adopt** | P0 | Existing | [01](frontier/01-zero-copy-preview-capture-and-obs-runtime.md) | 1080p pane drops encode cost `>= 4x` |
| Fix `encoder_id` preset, `PATH` UB, `native_lines` `catch_unwind`/cap, `obs_start_recording` teardown | **Adopt** | P0 | Existing | [01](frontier/01-zero-copy-preview-capture-and-obs-runtime.md) | Zero owner-thread panics/blackouts |
| Fix 4-crate FFmpeg pipe deadlock + `media-music` `asetrate` pitch bug | **Adopt** | P0 | Existing | [04](frontier/04-local-multimodal-vision-speech-and-audio.md) | Zero hangs on 4 KB+ stderr; `0` cent drift |
| Fix Elgato `.0`/`.255`, tolerance readback, preview return-fade guard, parallel HTTP | **Adopt** | P0 | Existing | [05](frontier/05-multicam-sync-network-video-and-reality-engine.md) | 3-panel fade matches requested duration |
| Fix `own/turn.rs` prompt concat, confirm `scene:cut`/`studio:record`, `producer-mcp` guards, `assistant_notes` opt-in | **Adopt** | P0 | Existing | [03](frontier/03-deterministic-agentic-editing-and-mcp.md) | Spoofed `\nUser:` cannot fire live op |
| Reuse `media-models/src/net.rs` SSRF guard, fix `validate_paths`, `Originals` BLAKE3, reconcile `CONTRIBUTING.md` + `cargo-deny` | **Adopt** | P0 | `CC0/Apache-2.0` | [07](frontier/07-provenance-c2pa-updates-and-supply-chain.md) | Rebound `169.254.169.254` rejected |
| Fix `movie.rs` `stderr`/errors/disk/stall/Job Object, `96 kHz` & chunk audio seams, `colr`/HDR tags, `i128` time | **Adopt** | P1 | Existing | [02](frontier/02-rust-media-engine-and-gpu-export.md) | `0` frame drift @ `30000/1001` 2h |
| Unlock QSV/NVENC-HEVC/AV1 + Hybrid MP4 & wire `media-deliver` HW selection into export/master | **Adopt** | P1 | Existing | [01](frontier/01-zero-copy-preview-capture-and-obs-runtime.md), [02](frontier/02-rust-media-engine-and-gpu-export.md) | `PSNR >= 35 dB` vs SW reference |
| Non-blocking owner drain + byte-capped lock-free delay ring + HTTP deadlines + WIC stream reuse | **Adopt** | P1 | Existing | [01](frontier/01-zero-copy-preview-capture-and-obs-runtime.md) | `0` >16 ms owner stalls during stop |
| Transactional shadow dry-run (`guarded` pass) & rollback/multi-turn undo | **Adopt** | P1 | Existing | [03](frontier/03-deterministic-agentic-editing-and-mcp.md) | `PROD-INV-0001..0004` pass |
| Replace `studio_movie_exchange.py` with pure-Rust `media-interchange` + `BT.2408` `203`-nit HDR + `.cube` LUT | **Adopt** | P1 | Existing | [06](frontier/06-interchange-hdr-color-science-and-3d.md) | `0` dropped frames on OTIO round-trip |
| Virtualized `OffscreenCanvas` timeline + interval tree + `three-mesh-bvh` + event push | **Adopt** | P1 | `MIT` | [08](frontier/08-crate-integration-dag-jobs-and-webgpu-studio-ui.md) | `>= 60 fps` @ `20k` clips, `< 1 ms` snap |
| Fix `camera-link` Tokio I/O, WS `try_send`, `cut_test`, 4-ts NTP ping, `media-sync` TC/drift | **Adopt** | P1 | Existing | [05](frontier/05-multicam-sync-network-video-and-reality-engine.md) | `< 1` frame skew @ 60-min Wi-Fi test |
| `obs_display_create` HWND + `ICoreWebView2ExperimentalTextureStream` | **Prototype** | P2 | `GPL-2.0+` / SDK | [01](frontier/01-zero-copy-preview-capture-and-obs-runtime.md) | `>= 50%` p99 lag cut vs scaled MJPEG |
| Out-of-process `rsmpeg` worker + `Vulkan Video` AV1 + `media-proxy` conform | **Prototype** | P2 | `MIT` | [02](frontier/02-rust-media-engine-and-gpu-export.md) | No demux crash leaks into `producer.exe` |
| CaMeL taint/capability gate, MCP `resources/*` / Elicitation / Tasks, `SigLIP 2` + `sqlite-vec` + `XGrammar` | **Prototype** | P2 | `MIT/Apache-2.0` | [03](frontier/03-deterministic-agentic-editing-and-mcp.md) | `+10 pp` Recall@10 vs FTS5/CLIP |
| Shared `ort` DirectML + `whisper.cpp` Vulkan + `Parakeet TDT` / `CrisperWhisper` + `DeepFilterNet3` + `SAM 2.1` / `MatAnyone` | **Prototype** | P2 | `MIT/Apache-2.0` *(audit weights)* | [04](frontier/04-local-multimodal-vision-speech-and-audio.md) | `>= 40%` DER cut, `<= 50 ms` word MAE |
| `sACN` (`sacn`), `WHIP` (`RFC 9725`), `SRT`, `MOQT`, `studio-room` 3D collisions | **Prototype** | P2–P3 | `MIT/Apache-2.0` | [05](frontier/05-multicam-sync-network-video-and-reality-engine.md) | `< 23 ms` wired sACN skew |
| `OCIO 2.5` + `ACES 2.0`, 16-bit EXR Blender path, delta GLB + `meshopt` + `.usda` bridge | **Prototype** | P3 | Open/ASWF | [06](frontier/06-interchange-hdr-color-science-and-3d.md) | `<= 1.0 ΔE2000` vs f32 reference |
| `media-trust` C2PA 2.2 + RFC 3161 TSA; `media-update` TUF (`tough`) + zstd deltas | **Prototype** | P2–P3 | `MIT/Apache-2.0` | [07](frontier/07-provenance-c2pa-updates-and-supply-chain.md) | `PROD-INV` Rank #9 survival verified |
| Grouped sidecar binaries + `tool_jobs` Freeze preemption & BLAKE3 DAG cache + `Takes` grants | **Prototype** | P2 | `CC0/Apache-2.0` | [08](frontier/08-crate-integration-dag-jobs-and-webgpu-studio-ui.md) | `0` OBS drops during frozen job |
| WebCodecs + WebGPU `importExternalTexture` preview & compute scopes | **Prototype** | P3 | Web Std | [08](frontier/08-crate-integration-dag-jobs-and-webgpu-studio-ui.md) | Graceful WebGL2 fallback on VDI |
| `usearch`, `SMPTE ST 2059-2` hardware PTP, `ICoreWebView2SharedBuffer`-only path | **Defer** | Post-P3 | — | [01](frontier/01-zero-copy-preview-capture-and-obs-runtime.md), [03](frontier/03-deterministic-agentic-editing-and-mcp.md), [05](frontier/05-multicam-sync-network-video-and-reality-engine.md) | Revisit only if scale requires |
| NDI SDK, `otio-rs`, `openusd` C++, `tauri-plugin-updater`, in-process FFmpeg/34-crate link, bundled diffusion weights, autonomous live AI/lighting, remote C2PA auto-fetch | **Reject** | — | — | All | Violates license, isolation, safety, or bloat gates |

## Phased execution roadmap & research-engine linkage

- **P0 (Immediate correctness & security — zero new features):** Wire `place` & `live: true`,
  fix live-capture/FFmpeg-pipe/Elgato/SSRF/`own/turn.rs`/`producer-mcp` bugs, confirm live
  on-air AI actions, reconcile `CONTRIBUTING.md` to `GPL-2.0-or-later`, add `cargo-deny`.
- **P1 (Core performance, durability & determinism):** Ship transactional dry-run/undo
  (evaluating `PROD-INV-0001..0004` through the V1 research engine first), unlock
  AV1/HEVC/QSV + Hybrid MP4, unify `media-deliver` HW export + `i128` rational time +
  `BT.2408` 203-nit color + `media-interchange`, non-blocking owner drain + HTTP deadlines,
  virtualized `OffscreenCanvas` timeline + `three-mesh-bvh`, and `camera-link`/`media-sync`
  hardening.
- **P2 (Sidecar consolidation & local neural leapfrog):** Consolidate graduated crates into
  3–4 sidecar binaries behind `tool_jobs` + Win32 Freeze preemption + BLAKE3 DAG cache;
  prototype shared `ort` DirectML runtime (`whisper.cpp` Vulkan, `Parakeet TDT`,
  `CrisperWhisper`, `DeepFilterNet3`, `SAM 2.1` + `MatAnyone`, `SigLIP 2` + `sqlite-vec`);
  wire `media-trust` C2PA 2.2 + `media-update` + `sACN` + `WHIP`/`SRT`.
- **P3 (Next-gen open standards & zero-copy WebGPU):** Prototype `obs_display_create` /
  WebView2 texture stream, WebCodecs+WebGPU compositor/scopes, `rsmpeg` worker + Vulkan
  Video, `OCIO 2.5`/`ACES 2.0`, delta GLB/`meshopt`, `MOQT`, and TUF delta updates.

## Domain monographs

1. [01 — Zero-copy preview, capture, and OBS 33 runtime](frontier/01-zero-copy-preview-capture-and-obs-runtime.md)
2. [02 — Rust-native media engine and GPU export pipeline](frontier/02-rust-media-engine-and-gpu-export.md)
3. [03 — Deterministic agentic editing, MCP evolution, and hybrid retrieval](frontier/03-deterministic-agentic-editing-and-mcp.md)
4. [04 — Local-first multimodal vision, speech, and audio intelligence](frontier/04-local-multimodal-vision-speech-and-audio.md)
5. [05 — Multi-camera sync, network video, and the Reality Engine](frontier/05-multicam-sync-network-video-and-reality-engine.md)
6. [06 — Interchange, HDR color science (ACES 2.0 / OCIO 2.5), and 3D pipelines](frontier/06-interchange-hdr-color-science-and-3d.md)
7. [07 — Cryptographic provenance (C2PA 2.2), updates, and supply-chain security](frontier/07-provenance-c2pa-updates-and-supply-chain.md)
8. [08 — Connecting the 34 experimental crates, DAG job orchestration, and WebGPU Studio UI](frontier/08-crate-integration-dag-jobs-and-webgpu-studio-ui.md)
