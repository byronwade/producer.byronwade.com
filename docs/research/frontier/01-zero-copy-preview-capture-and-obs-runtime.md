# Frontier 01: Zero-copy preview, capture, and OBS 33 runtime

**Maturity:** Design

Domain monograph supporting the [2026 recursive technology frontier synthesis](../recursive-technology-frontier-2026.md).
Subordinate to [README.md](../../../README.md), [ENGINEERING-v1.md](../../ENGINEERING-v1.md),
[Production-scale.md](../../Production-scale.md), and [Separate-feeds.md](../../Separate-feeds.md).
Labels: **[local]**, **[literature]**, **[external]**, **[modeled]**.

## 1. Current preview pipeline: 6-copy CPU/HTTP bottleneck

**[local]** Producer renders its Program, Scene, Design, and Camera-Wall monitors via a private
`obs_view_t` (`ScenePreview::build`), scaled to `PW = 2560, PH = 1440` with `OBS_SCALE_AREA`
into `VIDEO_FORMAT_BGRA` (`gpu_conversion = false`, `VIDEO_CS_709`, `VIDEO_RANGE_FULL`),
activated by `producer_preview_raw` and tapped via `video_output_connect`
(`crates/studio-app/src/preview_server.rs:19-20,39-71,902-923,1265-1335,1612-1677`). Frames
are pushed as HTTP/1.1 `multipart/x-mixed-replace` MJPEG on `127.0.0.1:0/preview.mjpg`
into `<img id="livePreviewImg">`, `<img id="scenePreviewImg">`, and `<img id="designStream">`
(`preview_server.rs:689-755,864-868`; `studio-ui/studio.js:211-225`; `studio-ui/designer.js:1221-1225`).

| Copy | Thread / Boundary | Work performed per frame | 1080p / 1440p size **[modeled]** | Exact source **[local]** |
| --- | --- | --- | ---: | --- |
| 1 | libobs graphics -> video | Internal `gs_stagesurface` GPU->CPU BGRA readback | `8.29 MB` / `14.75 MB` | `preview_server.rs:1265-1335` |
| 2 | OBS video thread | `video_frame_to_bgr_into` / SSSE3 `pack_bgra` into `Staging.rgb` | `6.22 MB` / `11.06 MB` | `preview_server.rs:365-378`; `crates/libobs-sys/src/video.rs:297-363` |
| — | `preview-jpeg` thread | Full-frame `rgb == slot.rgb` `memcmp` **while holding `s.staging.lock()`** | up to `11.06 MB` cmp | `preview_server.rs:395-417` |
| 3 | `preview-jpeg` thread | WIC `CreateStreamOnHGlobal`, `CreateEncoder`, `CreateNewFrame`, `WritePixels` (Q95, `4:4:4` for monitor) | fresh COM + `HGLOBAL` / frame | `crates/libobs-sys/src/windows_jpeg.rs:36,73-140` |
| 4 | `preview-jpeg` thread | `stream.Read` copy from `HGLOBAL` into `Vec<u8>` | `~150–600 KiB` JPEG | `windows_jpeg.rs:73-140` |
| 5 | `preview-jpeg` thread | `Arc::new(mem::take(&mut scratch))` (reallocates `128 KiB+` when HTTP holds old ref) | `~128–600 KiB` | `preview_server.rs:492-493` |
| 6 | Loopback TCP -> WebView2 | Write MJPEG to up to `MAX_HTTP_CLIENTS = 6` -> Chromium decode -> GPU upload | `8.29–14.75 MB` decoded | `preview_server.rs:16,752` |

### Verified local defects in preview and live capture

1. **Unwired dynamic preview scaling and camera-awake heartbeat [local]:** Backend implements
   viewport-matched downscaling (`place_monitor`/`place_pictures` at
   `crates/studio-app/src/lib.rs:600-630`; `shown()` at `preview_server.rs:51-59`) and live
   camera keepalive (`crates/studio-app/src/phase6.rs:914-916` checks
   `op == "preview" && args["live"] == true`; `camera_awake.rs:319-326`). Yet
   `studio-ui/studio.js:6,84` invokes `api('preview')` with `{}` and
   `studio-ui/designer.js:1229` omits `place`. Impact: small panes always read back and
   4:4:4-Q95-encode `USUAL = [1920, 1080]`, and `Awake.seen` is never updated on idle Live
   views (`camera_awake.rs:96-99`).
2. **Stale `memcmp` under lock & scalar shrink on encoder thread [local]:** `encode()` holds
   `s.staging.lock()` across up to `11.06 MB` byte comparison (`preview_server.rs:395-417`),
   forcing OBS video callback `try_lock()` (`preview_server.rs:364`) to drop frames.
   Collaborator `shrink()` (`preview_server.rs:73-97`) runs triple-nested scalar loops on
   the same `"preview-jpeg"` thread.
3. **Color-matrix mismatch on direct YUV tap [local]:** `crates/libobs-sys/src/video.rs:174-262`
   hardcodes BT.709 limited-range math (`(l-16)*298`, `459*v`), while `start_video()`
   (`preview_server.rs:880-889`) enables `native = true` for `NV12`/`I420`/`YUY2`/`UYVY`
   even when `obs_configure_video` sets `601` or `full` range.
4. **Full preview teardown on every `obs_start_recording` [local]:**
   `crates/studio-app/src/lib.rs:426-448` unconditionally drops `camera_wall`, `design_view`,
   `board_view`, `scene_preview`, `retired`, and `preview_server` on `"obs_start_recording"`
   and discards reconnect errors (`let _ = reconnect(self);` at line `447`).
5. **Up to 15 s blocking sleeps on `"producer-obs-owner"` [local]:** `stop_feature_output`
   (`crates/obs-bridge/src/native_features.rs:382-401`, `15 s`), `drain_by`
   (`native_recording.rs:272-300`, `15 s`), `delay_begin` (`native_delay.rs:524-531`, `3 s`),
   and `delay_close` (`native_delay.rs:660-666`, `3 s`) freeze scene cuts, hotkeys,
   `layer_motion`, and preview polls across the entire single owner thread.
6. **Unbounded stream delay RAM & blocking encoder callback lock [local]:**
   `crates/obs-bridge/src/delay.rs:16,88-107,294-332` allows `MOST = 15 * 60 * 1_000_000`
   (15 min) with **no byte cap** (`self.bytes` is tracked, never enforced) and prunes only
   on `stamp.key`; schema `bitrate_kbps` max is `1_000_000` (`features.rs:692`), enabling
   multi-GB OOM **[modeled]**. `native_delay.rs:88,114` takes blocking `shared.show.lock()`
   inside OBS encoder/output callbacks, violating `ENGINEERING-v1.md` real-time invariants.
7. **Dead Intel QSV, missing AV1/NVENC-HEVC, stale preset bug [local]:** `native.rs:467` and
   `native_features.rs:187-189` defer/load `obs-qsv11`, but `features.rs:668-674` and
   `feature_controller.rs:1114` restrict encoders to 4 IDs (`jim_nvenc`, `amd_amf_h264`,
   `amd_amf_hevc`, `obs_x264`). `native.rs:1010-1019` checks
   `self.features.encoder.encoder_id == "obs_x264"` instead of the resolved `encoder_id`,
   passing `"veryfast"`/`"CRF"` to NVENC/AMF when `encoder_configured == false`.
8. **UB `env::set_var`, FFI gaps, unbounded threads [local]:** `native.rs:324-350` writes
   `obs-ffmpeg-mux.exe` non-atomically into `current_exe().parent()` (fails in read-only
   `Program Files`) and mutates process `PATH` via `std::env::set_var` while threads run.
   `native_lines.rs:21-31` omits null checks and `catch_unwind` in `extern "C"` callbacks,
   and `Leaving::take` (`native_lines.rs:108-145`) spawns uncapped `65 s` `"leaving"` threads
   (unlike `native_places.rs:12` `LETTING_GO = 16`).
9. **7x software `obs_x264` ISO encoders [local]:** `isolation/views.rs:49,149-165`
   hardcodes software `obs_x264` (`CRF=18, ultrafast, threads=2, bframes=0`) + 7
   `obs-ffmpeg-mux.exe` processes for separate-feed capture, saturating CPU before GPU.
10. **Local HTTP DoS & blocking-pool exhaustion [local]:** `preview_server.rs:623-650` lacks
    a total header deadline across `MAX_HTTP_CLIENTS = 6` (6 slowloris sockets stall preview
    ~1 h). `level_server.rs:144-169,200-204` joins threads without closing client sockets
    on drop. `control_server.rs:9-48,180-204` uses 4 worker threads; 4 concurrent SSE
    `/api/chat/stream` calls starve all `/api` requests. `scene_designer.rs:201-215`
    accepts `33.18 MB` raw graphic frames onto Tokio's 6-thread blocking pool (`main.rs:181`).
11. **Heavy 250 ms owner polling [local]:** `studio.js:1330` polls `Inner::preview()`
    (`lib.rs:632-740`), rebuilding `feature_status()` JSON, cloning `camera_inventory`, and
    sorting 120 `intervals_ns` + 120 `encode_us` (`preview_server.rs:512-554`) every 250 ms.

## 2. Primary-source frontier evaluation

| Technology | Primary source & license | Architectural fit for Producer (Windows x64, `libobs 33.0.3`, WebView2) |
| --- | --- | --- |
| **Native `obs_display_create` child HWND** | OBS Studio `libobs` core API (`GPL-2.0-or-later`) **[external]** | Renders directly onto a Win32 child `HWND` via D3D11 swapchain with **0 CPU copies, 0 JPEG encode, 0 loopback HTTP**, preserving HDR/10-bit monitor fidelity. Trade-off: WebView2 DOM overlays cannot float natively over a child HWND without DirectComposition / layered overlay window. |
| **WebView2 `ICoreWebView2SharedBuffer`** | Microsoft WebView2 SDK (GA, Windows SDK) **[external]** | Replaces loopback HTTP multipart framing for fallback CPU frames or audio/meter payloads without TCP/HTTP parsing or slowloris exposure. Still CPU-mapped (`ArrayBuffer`), not a GPU texture. |
| **WebView2 `ICoreWebView2ExperimentalTextureStream`** | Microsoft WebView2 prerelease SDK (`get_Handle()`, `OpenSharedResource1`, `PresentTexture`) **[external]** | True zero-copy D3D11 `ID3D11Texture2D` injection into WebView2 HTML/JS `VideoFrame` / WebGPU `importExternalTexture` **[external]**. Paired with `gs_texture_get_shared_handle` from `libobs`. Keyed mutex sync required; prerelease API stability and VDI/HDR resolution-change quirks remain unresolved. |
| **AV1 / HEVC NVENC + AMF + QSV + Hybrid MP4** | OBS Studio 30.2–33.0 `mp4_output` (`Hybrid MP4`/`MOV`), NVIDIA NVENC SDK, Intel QSV, AMD AMF **[external]** | Unlocks hardware AV1/HEVC local recording with crash-resilient soft-remuxed MP4/MOV (`mp4_output` already bound at `native.rs:940-945`), plus hardware-encoded ISO separate-feed capture pooling (subject to consumer GPU simultaneous NVENC session limits — e.g., fall back cleanly above session cap). |
| **Enhanced RTMP v2** | Veovera Software Organization spec (AV1/HEVC/VP9 + HDR + Opus/FLAC + multitrack + reconnect) **[external]** | Modernizes existing `rtmp_output` without breaking legacy RTMP destinations; pairs directly with `libobs` 33.x streaming modules. |
| **Async state-machine drain + lock-free delay ring** | Standard RT audio/video lock-free SPSC/ring pattern (`ENGINEERING-v1.md`) **[literature]** | Replaces `15 s` blocking `thread::sleep` loops on `"producer-obs-owner"` with non-blocking polled drain states and enforces a hard `max_delay_bytes` ring eviction + lock-free snapshot counter in `delay.rs`/`native_delay.rs`. |

## 3. Modeled preview bandwidth & latency comparison

Assumptions **[modeled]**: `1920x1080` at `60 fps`, single active Program monitor, Windows x64 discrete GPU.

| Path | CPU copy / frame | Total throughput | Encode overhead | End-to-end display lag |
| --- | ---: | ---: | ---: | ---: |
| Current WIC `4:4:4` Q95 MJPEG (unscaled 1080p) | `~14.5 MB` (staging+BGR+HGlobal) | `~870 MB/s` mem + `~18–36 MB/s` TCP | High (COM alloc + 4:4:4 DCT) | `~2–4` frames (`33–66 ms`) |
| Fixed viewport scaling (`640x360` pane) + reused WIC stream + `memcmp` hash | `~1.6 MB` | `~96 MB/s` mem + `~3–6 MB/s` TCP | Low-medium (~9x fewer px) | `~1–2` frames (`17–33 ms`) |
| `obs_display_create` D3D11 child HWND | `0 B` | `0 MB/s` CPU | `0 ms` | `< 1` frame (vsync-bound) |
| `gs_texture_get_shared_handle` -> `ICoreWebView2ExperimentalTextureStream` | `0 B` | `0 MB/s` CPU | `0 ms` | `~1` frame (keyed-mutex paced) |

## 4. Wave-3 adversarial critique & falsifiers

- **Downgrade — `ICoreWebView2ExperimentalTextureStream` (`Prototype`, NOT `Adopt`):** Microsoft ships this under `ICoreWebView2Experimental*` (prerelease SDK); Chromium/Dawn HDR mid-stream resize flicker and VDI software-fallback stalls are documented **[external]**. Ship `obs_display_create` (optional pop-out/docked native viewport) + fixed dynamic scaling & reused WIC `IStream` first, and keep texture streaming behind an opt-in feature flag with automatic MJPEG fallback.
- **License gate:** `libobs` is `GPL-2.0-or-later`; avoid proprietary SDK headers in core crates unless loaded as optional vendor runtime modules shipped by OBS itself (`obs-nvenc`, `enc-amf`, `obs-qsv11`).
- **Session-limit trap on ISO capture:** Consumer GPUs cap concurrent hardware encode sessions; hardware ISO pooling must probe/fallback per feed cleanly without ever dropping the Program recorder (`Separate-feeds.md`).
- **Falsifier:** A zero-copy preview prototype is rejected if (a) p99 frame-to-glass latency fails to beat scaled/reused-WIC MJPEG by `>= 50%` at `1080p60` on a test Windows GPU, (b) `obs_video_thread` exhibits any blocking wait or dropped Program frame during a 10-minute stress capture, or (c) WebView2 overlays/DPI scaling/multi-monitor moves lose hit-test alignment.

## 5. Verdicts

| Candidate | Verdict | Target files / crates |
| --- | --- | --- |
| Wire `place` viewport scaling + `live: true` heartbeat | **Adopt** | `studio-ui/studio.js`, `studio-ui/designer.js` |
| Fix `encoder_id` preset check, `PATH` mutation UB, `native_lines` `catch_unwind`/cap, preview teardown | **Adopt** | `crates/obs-bridge/src/native.rs`, `native_lines.rs`, `crates/studio-app/src/lib.rs` |
| Replace 15 s sleeps with non-blocking owner drain + byte-capped lock-free delay ring | **Adopt** | `native_features.rs`, `native_recording.rs`, `native_delay.rs`, `delay.rs` |
| Fix HTTP total header deadlines, `LevelServer::drop`, `control_server` SSE separation, reuse WIC `IStream` + move `memcmp` out of lock | **Adopt** | `preview_server.rs`, `level_server.rs`, `control_server.rs`, `windows_jpeg.rs` |
| Unlock Intel QSV, NVENC HEVC, AV1 (`mp4_output` Hybrid MP4/MOV) & hardware ISO session fallback | **Adopt** *(behind encoder probe)* | `features.rs`, `feature_controller.rs`, `native_features.rs`, `isolation/views.rs` |
| Enhanced RTMP v2 (`veovera`) | **Prototype** | `obs-bridge` streaming config |
| `obs_display_create` D3D11 native child HWND viewport | **Prototype** | `libobs-sys`, `obs-bridge`, `studio-app` |
| `ICoreWebView2ExperimentalTextureStream` + `gs_texture_get_shared_handle` | **Prototype** *(Wave-3 downgrade from Adopt)* | `studio-app` Windows WebView2 plugin |
| Replace MJPEG completely with `ICoreWebView2SharedBuffer` before GPU path | **Defer** | Low incremental ceiling vs fixing viewport scaling + native display |
