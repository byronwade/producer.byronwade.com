# Frontier 02: Rust-native media engine and GPU export pipeline

**Maturity:** Design

Domain monograph supporting the [2026 recursive technology frontier synthesis](../recursive-technology-frontier-2026.md).
Subordinate to [README.md](../../../README.md), [Movie-editor.md](../../Movie-editor.md),
[ENGINEERING-v1.md](../../ENGINEERING-v1.md), and [crates/CONNECTED.md](../../../crates/CONNECTED.md).
Labels: **[local]**, **[literature]**, **[external]**, **[modeled]**.

## 1. Current offline export architecture and verified defects

**[local]** Producer operates four disconnected offline execution paths (`movie.rs` ->
`scripts/studio_movie.py`, `tool_jobs.rs` -> connected Rust CLIs, `producer_bridge.rs` ->
`scripts/producer_worker.py`, and `creative/render.rs` -> `scripts/studio_blender.py`). None
shares a scheduler, disk guard, or color/time math library.

### Verified local bottlenecks, precision bugs, and durability failures

| # | Defect / ceiling | Impact | Exact source **[local]** |
| --- | --- | --- | --- |
| 1 | Software-only encoding across all 54 export profiles | CPU `libx264`/`libx265`/`libsvtav1`/`prores_ks`/`ffv1` capped at `-threads:v 2`, `-threads 1`/input, `-filter_threads 2` — even though connected `media-deliver` already implements PSNR≥35 dB `nvenc`/`amf`/`qsv` auto-selection | `scripts/studio_movie.py:110,304-358,439-442,1228,1247`; `crates/media-deliver/src/encoder.rs:19,45-65,134-166` |
| 2 | 4K reversed-clip chunk explosion | `MAX_REVERSE_STORAGE = 224 MiB` with `aligned_w*h*8` (~66.4 MB/frame @ 4K) yields **3 frames/chunk**: 10 s 4K30 reversed footage spawns **100 sequential FFmpeg passes** + 100 `part-N.nut` FFV1 files + concat **[modeled]** | `scripts/studio_movie.py:31,845-859,1309-1333` |
| 3 | Silent 96 kHz -> 48 kHz -> 96 kHz destruction | `SAMPLES` advertises `96000 Hz`, `Graph.audio()` downsamples to `48000`, `output_filters()` upsamples back — silently erasing `> 24 kHz` | `scripts/studio_movie.py:435,1106,1139,1218-1220` |
| 4 | Chunk-boundary audio dynamics seams | `sidechaincompress` and `alimiter` run per chunk with zero state carry-over or lookahead overlap, causing audible gain jumps at chunk boundaries | `scripts/studio_movie.py:1145-1155,1293-1307` |
| 5 | Color-tag omission & HDR blind spot | `encode_args()` omits `-colorspace`, `-color_primaries`, `-color_trc`, `-color_range`, `-movflags +write_colr`; `find_hdr()` skips assets labeled `bt709`/`smpte170m`/`bt470bg`; `to_standard()` hardcodes `pin=bt2020:npl=100` (diverging from `media-deliver`'s `npl=203` Mobius); `colorkey` truncates to 8-bit `rgba`; EXR runs fake `pow(c,2.4)` on 10-bit integer output | `scripts/studio_movie.py:485-491,792-814,1036,1187-1194,1224-1235,1314`; `crates/media-deliver/src/deliver.rs:129` |
| 6 | IEEE-754 `float` coercion defeating `Fraction` | `source + shift * rate / self.t.fps` coerces to `float`; `stamp()` truncates `30000/1001` to 10 digits; `overlay` `enable` and `parts.txt` durations emit floats. Same float rounding appears in `media-textedit` and `media-deliver` (contrast exact `i128` rational math in `media-interchange`) | `scripts/studio_movie.py:76,775,904,915-916,1004,1077-1078,1117,1309`; `crates/media-textedit/src/timeline.rs:106`; `crates/media-deliver/src/deliver.rs:88`; `crates/media-interchange/src/time.rs:212` |
| 7 | Silent `stderr` drop & misattributed error text | `run_job()` sets `.stderr(Stdio::null())` discarding Python/FFmpeg tails; `inspect()` delegates to `ai_chat::bounded_output`, showing `"Local runtime rejected the request. Check sign-in..."` on local FFmpeg failures | `crates/studio-app/src/movie.rs:329,598`; `crates/studio-app/src/ai_chat.rs:330` |
| 8 | Missing disk/RAM/process/stall guards & crash recovery | `movie.rs` enforces a flat `86400 s` timeout with **no** stall check, **no** memory/process cap, **no** pre-flight disk check (Python checks only multi-chunk video); queue is RAM-only; `palette.png` leaks on cancel | `crates/studio-app/src/movie.rs:522,604,628,688-706`; `scripts/studio_movie.py:1286-1289,1321` |
| 9 | Global `ANALYSIS: Mutex<()>` + Python spawn per call | Serializes `formats`, `inspect`, `wave`, `strip`, `read`, spawning a fresh Python interpreter + FFmpeg per UI request | `crates/studio-app/src/movie.rs:273-335` |
| 10 | Non-atomic writes & stale caches | Direct writes without `fsync`/rename in `progress.json`, `studio_movie_exchange.py`, `producer_worker.py`, `media-deliver`, `media-core`; `SHELF` and `producer_bridge::READY` cache forever per process | `scripts/studio_movie.py:1242,1358`; `studio_movie_exchange.py:658,664`; `producer_worker.py:201,214,345,349`; `movie/exports.rs:12,94-103`; `producer_bridge.rs:46-61` |
| 11 | Non-Windows safety no-ops & disconnected proxy engine | `storage::free()` returns `None` and `ProcessJob` is a no-op outside Windows, disabling disk/hang checks; `media-proxy` sits disconnected with `d3d11va` decode off by default and CPU `libx264` encode | `crates/studio-app/src/storage.rs:640-644`; `process_job.rs:88-92,114-125`; `crates/media-proxy/src/proxy.rs:53-55,191` |

## 2. Hidden local assets already implemented

**[local]** All 6 connected crates (`media-core`, `media-tools`, `media-deliver`,
`media-transcript`, `media-captions`, `media-textedit`) and the experimental pipeline crates
(`media-check`, `media-interchange`, `media-color`, `media-master`, `media-proxy`,
`media-library`) are **complete Rust implementations** (not stubs):

- `crates/media-deliver/src/encoder.rs` (~4,080 src LOC crate): benchmarks `nvenc`/`amf`/`qsv`
  against a PSNR ≥ 35 dB gate with automatic fallback to software encoders.
- `crates/media-interchange/src/time.rs` (3,731 src LOC crate, 0 Python/FFmpeg deps): exact
  `i128` rational `Time`/`Rate` + SMPTE drop-frame/non-drop-frame timecode.
- `crates/media-proxy` (1,295 src LOC): frame-exact PTS tick verifier (`same_times`),
  OneDrive-safe relink scanner, and packet readback verification.
- `crates/media-master` (3,593 src LOC): full 16-bit/f32 linear-light pipeline + CTA-861.3
  MaxCLL/MaxFALL measurement + EXR/DPX writers (currently CPU-only `libx265`/`libsvtav1`).

## 3. Primary-source frontier evaluation

| Technology | Primary source & license | Fit & trade-offs |
| --- | --- | --- |
| **Rust FFmpeg driver (`rsmpeg` / `ffmpeg-next`)** | `rsmpeg` (`MIT`, FFmpeg 6–8 `AVHWDeviceContext`/`AVHWFramesContext`), `ffmpeg-next` (FFmpeg 8.0) **[external]** | Replaces CPython `studio_movie.py` + `producer_worker.py` startup overhead and global `ANALYSIS` mutex with persistent Rust demux/decode/probe/filtergraph orchestration and direct D3D11VA/NVENC hardware frame contexts. Keeps FFmpeg's unmatched codec/container breadth (ProRes, DNxHD, FFV1, EXR, DPX, MKV, Hybrid MP4). |
| **Shared `media-deliver` HW encoder selector + FFmpeg subprocess graph** | Local `crates/media-deliver/src/encoder.rs` + FFmpeg 8/9 `nvenc`/`amf`/`qsv` **[local]/[external]** | Near-term lower-risk bridge: keeps subprocess crash isolation (matching `tool_jobs`'s Job Object model) while unifying GPU encoder selection, PSNR≥35 dB verification, `stderr` capture, and disk/stall limits across `movie.rs` and `media-master`. |
| **Vulkan Video (`VK_KHR_video_encode_av1` / `gpu-video` / `vk-video`)** | Khronos `VK_KHR_video_decode_av1` & `VK_KHR_video_encode_av1`, FFmpeg `av1_vulkan`, Rust `gpu-video`/`vk-video` + `wgpu` **[external]** | Vendor-neutral zero-copy GPU NV12 `wgpu::Texture` decode/encode. Eliminates NVENC/AMF/QSV SDK divergence long-term, **but** driver GOP/P-frame stability remains uneven across consumer GPUs **[external]**, and Vulkan Video covers only H.264/HEVC/AV1 (no ProRes/DNxHD/FFV1/EXR). |
| **Two-pass global audio DSP + exact `i128` rational graph** | `ITU-R BS.1770-5` / `EBU R128` **[literature]** + local `media-interchange/src/time.rs` **[local]** | Separates audio mastering from video chunks completely (1 full continuous pass at native 48/96 kHz sample rate) and eliminates all `float` drift across `30000/1001` NDF/DF timelines. |
| **Dual-path proxy playback + original conform** | Standard NLE architecture + local `media-proxy` **[local]/[external]** | Generates low-GOP/all-intra hardware-encoded proxies for real-time scrubbing while exporting strictly from verified originals with `same_times` PTS identity check. |

## 4. Modeled export speedup & durability impact

Assumptions **[modeled]**: 10-minute `4K30` H.264/HEVC/AV1 timeline on a mid-range RTX/Radeon/Arc GPU vs current `studio_movie.py` (`-threads:v 2` CPU `libx264`).

| Pipeline | Video encode throughput | 10 s 4K30 reversed clip | Crash safety | Audio seam risk |
| --- | ---: | --- | --- | --- |
| Current `studio_movie.py` (CPU, 2 threads) | `~0.15–0.4x` realtime | `100` FFmpeg passes + `~100` FFV1 files | RAM queue; no resume | High (per-chunk dynamics) |
| Fixed subprocess graph + `media-deliver` HW + chunk-free audio | `~2–8x` realtime (HW-bound) | `<= 4` passes (streamed reverse buffer or HW GOP seek) | Atomic journal + stall/RAM/disk Job Object | None (single continuous audio pass) |
| Rust `rsmpeg` + `AVHWFramesContext` D3D11VA/NVENC | `~3–10x` realtime (zero-copy GPU filter) | In-memory ring / HW decode cache | Same + zero Python cold-start | None |

## 5. Wave-3 adversarial critique & falsifiers

- **Downgrade — Vulkan Video (`Prototype`, NOT `Adopt`):** Early `av1_vulkan` driver bugs on GOP structures and P-frame references plus zero ProRes/DNxHD/FFV1/EXR coverage mean Vulkan Video cannot replace FFmpeg NVENC/AMF/QSV today **[external]**. Prototype as an optional backend inside `media-deliver` / `wgpu` preview decode only.
- **Process-isolation rule:** Moving FFmpeg *in-process* via `rsmpeg` puts untrusted malformed media demuxers inside `producer.exe`'s address space — violating Producer's sandboxing stance (`CONNECTING.md`, `ENGINEERING-v1.md`). Run `rsmpeg` inside a dedicated worker binary (`producer-media-worker.exe`) bounded by Windows Job Objects (RAM/proc/disk/idle limits) and strict `-format_whitelist`.
- **License trap:** Bundling GPL FFmpeg (`libx264`/`libx265`) invokes GPL-3.0 obligations; 6 experimental crates hardcode `libx264`/`libx265` with zero LGPL/hardware fallback (see [Frontier 07](07-provenance-c2pa-updates-and-supply-chain.md)).
- **Falsifier:** A hardware-accelerated export backend fails acceptance if (a) PSNR drops below `35 dB` vs reference software encode at matching bitrate, (b) `96 kHz` audio loses spectrum `> 24 kHz` or exhibits chunk-seam impulses `> -70 dBFS`, or (c) `30000/1001` 2-hour timeline drift exceeds `0` frames relative to `media-interchange`'s `i128` rational ground truth.

## 6. Verdicts

| Candidate | Verdict | Target files / crates |
| --- | --- | --- |
| Fix `movie.rs` `stderr` capture, error attribution, disk/stall/RAM Job Object, `palette.png`, atomic writes, `SHELF`/`READY` invalidation | **Adopt** | `movie.rs`, `movie/exports.rs`, `producer_bridge.rs`, `studio_movie.py`, `media-core` |
| Fix `96 kHz` audio path, single-pass audio dynamics outside chunks, `colr`/HDR tags, `find_hdr()` blind spot, `colorkey` bit depth, EXR linear float | **Adopt** | `scripts/studio_movie.py` |
| Unify exact `i128` rational math from `media-interchange/src/time.rs` across export/captions/textedit | **Adopt** | `media-interchange`, `media-deliver`, `media-textedit`, `studio_movie.py` |
| Wire `media-deliver` PSNR-gated `nvenc`/`amf`/`qsv` encoder selection + raise/stream reverse clip buffer | **Adopt** | `studio_movie.py`, `media-master`, `media-proxy` |
| Wire `media-proxy` dual-path proxy playback + original conform | **Prototype** | `studio-app`, `crates/media-proxy` |
| Out-of-process `rsmpeg` (`MIT`) worker eliminating CPython from `movie.rs` & `producer_bridge.rs` | **Prototype** | New `producer-media` worker binary (Job Object isolated) |
| Vulkan Video (`VK_KHR_video_encode_av1` / `gpu-video` / `vk-video`) | **Prototype** *(Wave-3 downgrade)* | Optional backend behind `media-deliver` / `wgpu` |
| In-process FFmpeg demuxing inside `producer.exe` | **Reject** | Crashes/CVEs in demuxers must not take down live broadcast |
| Cross-platform `storage::free()` / `ProcessJob` no-ops left unfixed | **Reject** *(must replace with POSIX `statvfs`/`rlimit` when porting)* | `storage.rs`, `process_job.rs` |
