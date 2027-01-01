# Producer — Blood Implementation & Migration Assessment

**Maturity label:** **Experimental** (Blood `v0.0.28`, contained entirely under `blood/`).
The shipped/active Rust + WebView2 Producer desktop application (`Cargo.toml`, `Cargo.lock`, `crates/`, `studio-ui/`) remains preserved and is built independently via `python scripts/build_release.py`. See [docs/PRODUCER-BLOOD-ARCHITECTURE.md](../docs/PRODUCER-BLOOD-ARCHITECTURE.md) for the full unified architecture, dependency/licensing SBOM, and `rea-bloodshot` audit.

## Toolchain & Verification Environment

| Item | Verified Value |
|---|---|
| Language / compiler | `blood 0.0.28 (#905363dd, store vintage #b6a0044a)` |
| Archive | `blood-0.0.28-windows-x86_64.zip` |
| Archive SHA-256 | `096ab95093b94792736121437f43f5eed7a240d14030196c126db79dd1f6aa0b` |
| Install location | `%USERPROFILE%\.blood` (`bin\blood.exe`, `bin\bdev.exe`, `share\blood\`) |
| Native C / linker toolchain | `clang version 22.1.8`, `lld-link`, `llvm-ar` |
| Host hardware / media tools | `AMD Radeon RX 7900 XTX` (`24.0 GiB` Adapter 0) + `NVIDIA GeForce RTX 3080` (`9.8 GiB` Adapter 1), `OBS 33.0.3`, `Blender 5.2.1 LTS`, `FFmpeg 9.1` / `FFprobe 9.1`, `Python 3.12.10` |
| Thorbis Design sync source | `C:/Dev/thorbis-design/src/styles/tokens.generated.css` (SHA-256 `5C30FC40C969A2A32BB26373F2A59C413E3AE8C122F2550DD64024A2C4176A66`, `exact_match`) |
| Workspace isolation | `blood/` only (+ disposable screenshots in `target/blood-verify/`); zero edits to connected `crates/media-*` copies |

> **Pre-alpha & security note:** Blood `v0.0.28` is pre-alpha with no backward-compatibility guarantee before `1.0`. Its built-in crypto/TLS stack is unaudited; this implementation deliberately avoids Blood's `http`, `tls`, `tls.io`, `crypto.awslc`, and `tls.awslc` packages.

## Workspace Layout (`blood/workspace.blood`)

All **7** members share the `blood/` workspace root:
- Libraries: `bloodshot-core` (`caps: []`), `producer-core`, `obs-bridge`, `producer-studio` (shared UI/state library with no `entry` so the program root may grant `std.sys.Host` safely).
- Program roots (2 native executables built with `--release`): `producer-app` (unified desktop app), `producer-mcp` (companion headless stdio MCP server).
- Smoke probe: `windows-spike`.

The 3 redundant split desktop packages (`producer-live-app`, `producer-studio-app`, `producer-edit-app`) and unused `views_launcher.blood` were removed so Blood ships **one** unified desktop program alongside the MCP server (mirroring Rust's `producer.exe` + `producer-mcp.exe`). Built executables (`*.exe`) are ignored via [blood/.gitignore](.gitignore).

| Binary | Entry Point | Role |
|---|---|---|
| `blood/producer-blood.exe` | `producer_app.main` | Unified desktop Producer app (Home, Live, Canvas, Edit, Film, 3D Studio, Scopes, Vector art, 7 Hubs, 13 Settings pages) — Framer-refined zero-sidebar floating-island layout on clean solid Thorbis canvas, D3D12 + DirectWrite + DirectComposition + opt-in live OBS 33.0.3 full studio suite (multi-scene transitions, Studio Mode, desktop audio, display/window capture, GDI+ text, image/media sources, audio/video filters, pause/resume, video reconfig, 4-slot RTMP/WHIP, replay, Virtual Camera, Windows DPAPI vault, non-overwriting recordings, timeout ownership retention) |
| `blood/producer-mcp-blood.exe` | `producer_mcp.main` | Companion **89-tool** MCP (`2026-07-28` / `2025-11-25`) stdio server (default `"session_mode": "mock"`; opt-in `--live-obs` / `PRODUCER_BLOOD_LIVE_OBS=1` with mode-aware manifest descriptions and collision-free recording allocation) |

## Completed Modules

### 1. `blood/bloodshot-core/` — 12/12 Pure Engines (`caps: []`)
`rhythm.blood`, `ease.blood`, `verify.blood`, `cube.blood`, `cinema.blood` (6 film stocks + AgX), `landmarks.blood`, `sheet.blood`, `track.blood`, `audio_qa.blood`, `viseme.blood` (12-viseme Preston-Blair / Aardman lip-sync), `picture_qa.blood` (WCAG 2.3.1 flash + flicker pop), and `loudness.blood` (BS.1770-4 gated LUFS + 4× polyphase FIR true peak + mastering).

### 2. `blood/producer-core/` — Portable `.producer` Format & Shared Core
- `sha256.blood` — pure SHA-256 content-addressing helper (avoids unaudited Blood crypto packages).
- `project.blood` — portable `.producer` package format (`project.json`, `graph.json`, `assets.json`, `timeline.json`, `history/rev-N.json`), atomic temp+rename commits, undo/redo, live-take registration without manual export, Studio scene linking, and downstream `stale_render` invalidation preserving editorial clip timings and original media SHA-256.
- `screenplay.blood` — deterministic Fountain / brief compiler into typed `scene`, `shot`, `character`, `dialogue`, and `lighting` nodes + continuity ledger audit (`WARDROBE_JUMP`, `TIME_OF_DAY_DRIFT`, `AXIS_180_VIOLATION`, `PROP_MISSING`).
- `scheduler.blood` — priority-ordered render queue (`PRIO_LIVE_CAPTURE`..`PRIO_AI_GENERATION`), selective rerendering (skips clean shots), and `failed` → `retry` (`queued`) → `cancelled` / `completed` lifecycle.
- `intelligence.blood` — shared 16-role Producer Intelligence 10-step planner/executor supporting `dry_run`, honest capability limitations (zero fabricated paid cloud AI claims), editable `.producer` entities, and atomic undo.

### 3. `blood/obs-bridge/` — OBS 33.0.3 Probe + Opt-In Live Capture/Recording, Hardware Discovery, FFmpeg 9.1 & Blender 5.2 Bridges
- `obs_probe.c` / `obs.blood` — read-only dynamic loader resolving 24 OBS 33.0.3 symbols; confirmed `obs_initialized() == false`.
- `obs_native.c` / `media.blood` — strictly opt-in live OBS 33.0.3 D3D11 + 48 kHz stereo audio session (never invoked by passive `obs_probe_runtime`; refuses startup if `obs64.exe` is running; acquires `RTWorkQ.dll` lock; transiently stages `obs-amf-test.exe` and `obs-nvenc-test.exe` around safe module loading with 10×50ms `DeleteFileW` retry cleanup and removes `obs-ffmpeg-mux.exe` conditionally only when both recording and replay buffer are idle and unconditionally on teardown; `obs_startup` passes an isolated per-process temp `module_config_path` (`%TEMP%/producer-blood-obs-<pid>`, recursively removed on teardown after `obs_shutdown()` / `FreeLibrary`, matching Rust's `crates/libobs-sys/src/loader.rs`); loads `"image-source"`, `"obs-transitions"`, `"obs-filters"`, `"obs-ffmpeg"`, `"obs-x264"`, `"obs-nvenc"`, `"obs-outputs"`, `"obs-text"` (`text_gdiplus`), `"obs-webrtc"` (`whip_output` / `whip_custom`), `"win-wasapi"`, `"win-dshow"`, and opt-in `"win-capture"` (kept isolated inside that temp directory; never loaded by passive `obs_probe_runtime` or default mock mode) while deliberately excluding `"rtmp-services"` to prevent outbound service-catalog updates; registers a nested `g_media_scene` overlay stack across `MAX_LIVE_SCENES = 8` scenes with real OBS transitions (`producer_obs_scene_switch`: Cut/Fade/Swipe/Slide/Wipe/Fade to Color); adds WASAPI desktop audio loopback (`wasapi_output_capture` on output channel 2 with `obs_volmeter`), Windows Window Capture (`window_capture`), Image (`image_source`), Media (`ffmpeg_source`), GDI+ lower-third text (`text_gdiplus`), and `1920×1080`-mapped scene-item transforms (`obs_sceneitem_set_{pos,scale,crop,visible}`); adds real audio filters (`noise_suppress_filter` RNNoise, `noise_gate_filter`, `compressor_filter`, `limiter_filter`), advanced audio (`OBS_SOURCE_FLAG_FORCE_MONO`, sync offset ns, monitoring type), and video filters (`chroma_key_filter_v2`, `color_filter`, `sharpness_filter`, `crop_filter`); adds recording pause/resume (`obs_output_pause`), idle video reconfiguration (`obs_reset_video`), Virtual Camera (`virtualcam_output`), 4-slot RTMP **and** WHIP (`whip_output` / `whip_custom`), and live telemetry (`producer_obs_live_stats`: FPS, frame time, lagged/total frames, CPU %, registered source/filter/transition/output counts, `whip_registered`); registers in-process offline custom RTMP service `"producer_rtmp_custom"` (`_Static_assert(sizeof(obs_service_info_abi) == 216)`) with `SecureZeroMemory` key wiping and `[REDACTED]` error scrubbing; installs silent `obs_quiet_log_cb` via `base_set_log_handler` and restores on teardown so OBS never writes non-JSON bytes to MCP `stdout`; checks `obs_enum_encoder_types` before creating encoders and falls through `"auto"` candidates starting with `h264_texture_amf`, `amd_amf_h264`, `jim_nvenc`, `obs_nvenc_h264_tex`, `obs_nvenc_h264`, `obs_x264`; attaches real `obs_volmeter` (`OBS_FADER_LOG = 2`) mic metering, mute control, and `obs_source_set_volume` dB-to-linear gain control; enumerates/attaches Windows Display Capture (`monitor_capture` / `monitor_id`); non-blocking `TryEnterCriticalSection` `640×360` raw RGBA preview callback; `ffmpeg_muxer` MKV recording, **4-slot** simultaneous `rtmp_output` live H.264/AAC streaming (`MAX_STREAM_SLOTS = 4`, `producer_obs_stream_{start,stop,stats}_slot`, `producer_obs_stream_stop_all`, single-slot aliases delegate to slot `0`, `drop_threshold_ms: 700`, `pframe_drop_threshold_ms: 900`, `dyn_bitrate: false`, reconnect disabled), and `replay_buffer` + `proc_handler_call("save")` Instant Replay Buffer (`producer_obs_replay_{start,save,stop,is_active}`); plus Windows DPAPI OS credential vault via dynamic `crypt32.dll` (`CryptProtectData` / `CryptUnprotectData`, user-account scoped, entropy `"ProducerBloodVaultV1"`, `CRYPTPROTECT_UI_FORBIDDEN`, atomic `.dpapi.tmp` → `MoveFileExW` replace into `<state_dir>/vault/<name>.dpapi`, `SecureZeroMemory` plaintext, `LocalFree` Crypt* output, exports `producer_vault_{save,load,delete,exists}`)).
- `media.blood` — Win32 WIC/FFmpeg decode + cache wrapper, contained JobObject runner, safe wrappers for live OBS preview/recording/device routing/display capture/mic gain/4-slot RTMP streaming/Instant Replay/DPAPI vault (`LiveDevice`, `LiveDevicesReport` with `displays`, `LiveStreamStats`, `obs_live_list_devices`, `obs_live_attach_{mic,camera,display}`, `obs_live_set_mic_muted`, `obs_live_set_mic_db`, `obs_live_mic_db`, `obs_live_stream_{start,stop,stats}`, `obs_live_stream_{start_slot,stop_slot,stats_slot,stop_all}`, `obs_live_replay_{start,save,stop,is_active}`, `vault_{save,load,delete,exists}`), and `crop_rgba` quadrant slicing (`studio.webp` 2×2 sprite sheet → `cinema`/`crew`/`archive`/`desk`).
- `hardware.blood` / `store.blood` / `tooling.blood` / `scopes.blood` — bounded local probes, GPU/VRAM/WSL2/license warnings, shared studio store, and per-pixel `generate_horizon_scenery` (`640×360` GPU Dusk & Moonlight sky gradients, starfield, aspect-corrected Gaussian sun/moon halo, and multi-octave anti-aliased mountain ridges with masked `u64` `hz_hash`).
- `ffmpeg_bridge.blood` — validated subprocess wrapper (Win32 JobObject containment, shell metacharacter rejection, separate `escape_ffmpeg_concat_path` preserving Windows drive colons and `escape_ffmpeg_filter_path` for `lut3d`) supporting `probe_media`, synthetic green-screen take generation, `chromakey` + `despill` + contact shadow + `.cube` LUT compositing, proxy/thumbnail generation, PNG sequence encoding, and multi-segment `.mp4` concat export.
- `blender_bridge.blood` — parameterized headless Blender 5.2.1 LTS Cycles CPU bridge (zero arbitrary code execution) generating real `.blend`, OpenUSD `.usda`, `plate.png` virtual environments (`ancient_mountain_fortress`, `coastal_lighthouse`, `studio_cyclorama`), and articulated digital character PNG sequences driven by Bloodshot 12-viseme keyframes.

### 4. `blood/producer-mcp/` (`1.0.0`) — 89-Tool MCP Server
- Protocol `2026-07-28` / `2025-11-25` stdio JSON-RPC 2.0 (including batching, `logging/setLevel`, `completion/complete`, 9 resources, 6 resource URI templates, 10 prompts).
- Strict schemas (`additionalProperties: false`, `title`, `annotations`, `outputSchema` on v1.0.0 and core tools, guided error recovery codes).
- Adds **17 core tools** in `tools_core.blood` (`project_*`, `screenplay_compile`, `continuity_audit`, `studio_composite_greenscreen`, `studio_render_blender_scene`, `studio_retarget_character`, `edit_timeline_op`, `edit_export_sequence`, `render_queue_*`, `intelligence_plan_and_execute`), bringing total tools from 72 → **89**.
- Defaults to `"session_mode": "mock"`; opt-in `--live-obs` / `PRODUCER_BLOOD_LIVE_OBS=1` enables live OBS 33.0.3 tint switching, device reporting, and hardware H.264/AAC recording (`defer { srv.shutdown() }`).

### 5. `blood/producer-studio/` — Zero-Sidebar Floating-Island UI + Thorbis Design System Tokens
- Token sync pinned in [design/thorbis-tokens.json](design/thorbis-tokens.json) and enforced by [design/verify_thorbis_sync.py](design/verify_thorbis_sync.py) (dark `#0A0A0A`/`#171717`/`#F7F4EE`/`#507CF0`, obsidian `#000000`/`#121212`, light `#F7F4EE`/`#FDFCFA`/`#2B251F`/`#325FD0`, quiet place marks, `draw_floating_left_dock` and `draw_floating_right_cards` present, `draw_rust_sidebar` absent, `bg_halftone`/`generate_halftone_backdrop`/`backdrop_dark` absent, no all-caps `"ACTIONS"`, no raw hexes `0xECE7DD`/`0x1D1F28` in Home, Home inside `work_sheet`, inset `p.field` composer well, `44pt` titlebar, `40pt` docbar, sentence-case chrome, zero forbidden legacy Framer hexes, floating `14px` sheet, `inset_text_field_focused` electric-blue ring, zero blue row washes in nav rails or settings nav).
- Zero-sidebar floating-island shell (`main.blood` + `chrome.blood`):
  - **Clean solid Thorbis `p.canvas` backdrop** (`#0A0A0A` Dark, `#000000` Obsidian, `#F7F4EE` Light) — removed the halftone dot-matrix backdrop entirely across all viewports.
  - **44pt transparent top bar**: left back/forward navigation pill (`p.sheet` + `1px` `p.sheet_border`, + current room pill off-Home); right icon-only Record, Broadcast, Grid (Studio tools overlay listing all rooms, all 7 hubs, and Settings at `top: 48, left: 66`), and Cards toggle.
  - **Floating left dock**: upper-left `42pt` floating 4-icon capsule + 2 bottom-left circular icons using quiet Thorbis `p.sheet` + `1px` `p.sheet_border`, whisper elevation, and `p.selected`/`p.fg` active state (no filled orange square or full-height sidebar).
  - **Floating top-right cards** (Home/Activity, toggleable): stacked Production and Studio Crew cards with whisper elevation, sentence-case `"Actions"`, and quiet `"Live"` / `"Ready"` / `"Done"` status words.
  - **40pt Docbar** inside workspace rooms; **5-tab mobile bottom nav** at `390×844`.
- **Rooms, Hubs & Settings (Framer-refined zero-sidebar layout, velvet tonal wells, flat hairline rows):**
  - `theme.blood`: adds Thorbis-derived Framer tonal helpers (`input_well_bg`, `seg_track_bg`, `seg_track_style`, `surface_well`, `keycap_pill`) via `ui.Color.mix_srgb`, softens input wells (eliminating pitch-black `#080808` cutouts), refines `commit_btn_style`/`subtle_btn_style`/`quiet_btn_style`/`quiet_tab_style`/`segmented_pill_style`/`toggle_pill` (`32×18` switch), and preserves all 24 exact `palette_full` hexes.
  - `views_home_chat.blood`: centered editorial stream inside the `14px` floating `p.sheet` work surface (no raw-hex emblem wash, `40×40` `radius: 12` `p.panel_raised` emblem & sleek context pill, `14pt` body prose / `13pt` report headers / `11.5pt` micro-footer, `340pt` whisper tick ruler, hairline dividers between reports, ghost-link `↗` pills, and `p.field` inset `13px`-radius bottom `"Message…"` composer well with always-visible circular send button).
  - `views_live_scopes.blood`: scene tabs grouped in a `seg_track_style` pill, `10px` rounded Program Monitor bezel with attached `30px` header bar (`● Main Cam + Green Screen` / `1080p · 30 fps`) over clean GPU Dusk/Moonlight horizon, 4 single-row quick-cue cards with `keycap_pill` shortcuts (`^⇧1`, `^⇧B`, `^⇧2`, `^⇧H`), grouped `Next | Cut ⌄ | 300ms` hairline transport strip, collapsible 6-track Audio Mixer drawer, and Video Scopes.
  - `views_scene_editor.blood` + `views_agent_inspector.blood`: dot grid removed in favor of clean recessed stage, single Framer-style attached `28px` Frame Header Bar (`▶ Main Cam + Green Screen · 1920 × 1080` + non-truncated layer pills + `+`), ultra-compact `36px` floating bottom dock pill, and velvet tonal Inspector wells with segmented `[ Agent | Inspector ]` switcher.
  - `views_creative.blood` + `views_workflows.blood`: single merged **Edit** header row with segmented `[ Timeline | Motion Graph | Lip-Sync ]`, rounded `8px` Program Monitor bezel, grouped scrub buttons, dark translucent-feel tinted timeline clips with `3px` accent bars (zero neon solids or pure-white Captions bar) and dense dynamic A1 waveform (`12–120` bars); centered editorial **Film** desk (`max 840pt`) with paired 2-column `Slugline`/`Framing & camera` fields; symmetrically centered **3D Studio** (`max 900pt`) with segmented sub-tabs and `1..8` stage pills.
  - `views_hubs_settings.blood`: **Productions** 3-column Framer project gallery grid with baseline-aligned metadata and flat 4-column template tiles; **Settings** centered `760pt` flat hairline editorial rows across all 13/13 pages (zero nested box-in-box cards), `seg_track_style` pickers, `keycap_pill` shortcuts, and flattened **Streaming** page with labeled `Enabled`/`Off` slot toggle and pixel-aligned paired 2-column `Server URL` + masked `Stream key` inputs (`36pt`).
- `views_palette.blood`: `520pt` Framer Quick Actions overlay with `2px` cobalt focus ring, `31pt` rows, `keycap_pill` shortcuts, `340pt` clean scroll boundary (zero half-clipped rows), and `28pt` bottom shortcut footer (`↑↓ Navigate · ↵ Open · Esc Close`).

## Verification Matrix (run locally per revision)

Raw quantitative receipts (timings, frame counts, byte sizes, handle deltas, and `ffprobe` outputs) are emitted as structured JSON on stdout by each verifier script per run; this document records only structural invariants and pass/fail checks without pinning ephemeral unarchived measurements.

| Check | Scope |
|---|---|
| `blood check --all-errors` | Exit `0` (`ok: check`) |
| `blood test --show-output` | All unit tests pass, `0` failed (includes DPAPI canary scan, `stop_timeout_retains_ownership_until_confirmed_or_forced`, and `allocate_recording_path_skips_existing_files`) |
| `python -B blood/design/verify_thorbis_sync.py` | `PASS` (`exact_match`, pinned SHA-256 `5C30FC40C969A2A32BB26373F2A59C413E3AE8C122F2550DD64024A2C4176A66`) |
| `python -B blood/verify_parity.py` | `9/9` checks pass (8 Bloodshot Core engines + Rust/Blood 16-tool `tooling_catalog_parity`) |
| `python -B blood/verify_blood_slice.py` | `121/121` stdio E2E checks (89 tools, 10 `mcp_eval.xml` QAs, mode-aware mock manifest, dynamically derived `89 AI-first` instructions) |
| `python -B blood/verify_acceptance.py` | `6/6` suites pass (cross-app graph, Blender/FFmpeg home filmmaking, viseme digital character, 10-step AI plan/execute/undo, 26 headless D3D12 PNGs, reliability/OBS read-only safety with `obs_initialized: false`) |
| `python -B blood/verify_obs_live.py` | `PASS` (refuses overwriting existing sentinel file, live OBS 33.0.3 recording/filters/transitions/reconfig/pause/WHIP registration, 2-dest offline custom RTMP loopback with canary leak check, Instant Replay MKV, mode-aware live MCP manifest, 2-session restart non-overwrite byte-identical check, per-process temp `obs_config_dir` cleanup check, `rtmp-services` & `win-capture` dir absence, only 2 EXEs in `blood/`) |
| `python -B blood/verify_live_window.py` | `PASS` (`4/4` rooms: Home, Live, Canvas, Edit; `msaa_accessible_ok: true`, `hung: false`) |
| `cargo check --workspace --tests` | `PASS` |
| `cargo test --locked -p producer-mcp` | `25` passed, `0` failed, `1` ignored |
| `cargo test --locked -p studio-app --lib -- --test-threads=1 tooling security` | All tooling & security unit tests pass (includes `.cmd` discovery, incomplete git-venv receipt checks, external-repo bulk-update exclusion, and local-only startup status check; serial execution avoids pre-existing stdin-swap test race in `storage_is_protected_when_the_launcher_left_a_stale_input_handle`) |
| `python -B scripts/verify_tooling_ui.py` | `PASS` (browser read-only preview + native Tauri WebView2 main window against built `producer.exe`) |
| `python -B -E -m unittest discover -s research -v` | `25/25 OK` |
| `python -B -I -m unittest discover -s research/release -v` | `10/10 OK` |
| `node research/verify-evidence.mjs` | Known Windows `core.autocrlf=true` CRLF line-ending mismatch on untouched `research/protocol.json` (committed research record unmodified) |

## Honest Remaining Gaps
1. **Live OBS parity scope:** Opt-in live OBS 33.0.3 D3D11 + 48 kHz audio startup, hardware AMF/NVENC test-helper staging (`h264_texture_amf`, `26` encoders registered on host), WASAPI/DirectShow/Windows Display Capture enumeration and `obs_volmeter` + `obs_source_set_volume` mic metering/gain (`2` cameras, `5` mics with `mic_attached: true`, `9` outputs, `3` displays), raw RGBA preview callback, `ffmpeg_muxer` H.264/AAC MKV recording, simultaneous **2-destination** verified (4-slot capable) offline custom RTMP loopback streaming (`producer_rtmp_custom`, zero `rtmp-services.dll`, zero canary key leaks), `replay_buffer` + `proc_handler_call("save")` Instant Replay MKV saving, Windows DPAPI credential vault (`crypt32.dll`, zero plaintext bytes on disk), and opt-in `producer-mcp-blood.exe --live-obs` (`"session_mode": "live"`) are verified via `blood/verify_obs_live.py` (passive `obs_probe_runtime` stays read-only with `obs_initialized: false`; default MCP stays `"session_mode": "mock"`; zero leftover helper EXEs or `rtmp-services/` / `win-capture/` cache directories in the repo root or `blood/` (`obs_startup` isolates module config in `%TEMP%/producer-blood-obs-<pid>`, removed on teardown). Remaining gaps: visual dot-masking during active text entry inside Blood `ui.TextField` (masked at rest with `"••••••••••••••••"` and explicit `"Enter key"` / `"Lock & hide"` / `"Save to Vault"` / `"Clear"` flow), Virtual Camera start depends on OBS's host virtual-camera driver registration, and live WHIP endpoint E2E ingest testing (`whip_output` / `whip_custom` are loaded and `whip_registered: true` is verified, no live external WebRTC endpoint was contacted).
2. **External AI/3D installer & local generative inference:** ComfyUI, TRELLIS Studio/2, Hunyuan3D 2.1 downloads/installs remain in Rust (`crates/studio-app/src/tooling.rs`). `blood/` never runs paid cloud APIs or external installers.
3. **Connected standalone media tools:** The 21 connected executables listed in `crates/CONNECTED.md` remain Rust binaries.
4. **Windows CRLF check note:** `node research/verify-evidence.mjs` reports `1422 !== 1404` on `research/protocol.json` strictly from Windows `core.autocrlf=true` CRLF expansion; the committed research record file was not altered.
5. **Prolonged interactive & accessibility soak:** The unified `producer-blood.exe` passes visible-window launch, MSAA root probing (`AccessibleObjectFromWindow` `OBJID_CLIENT`), non-focus-stealing pointer/wheel/Unicode `WM_CHAR`/key/4-breakpoint resize sweeps, steady-state handle/working-set stability checks, and clean `WM_CLOSE` shutdown across 4 rooms (`Home`, `Live`, `Canvas`, `Edit`) via `blood/verify_live_window.py`, alongside headless `ui.Scene` and 26 D3D12 `--headless-render` PNGs. Full per-widget UIA tree exposure beyond the Win32 MSAA root and prolonged human pointer/IME/screen-reader testing remain open.
6. **Pre-alpha compiler/crypto status:** Blood `v0.0.28` is pre-alpha; built-in crypto/TLS packages remain deliberately unused.

## Run & Verification Commands

```powershell
.\blood\producer-blood.exe
.\blood\producer-mcp-blood.exe

$blood = Join-Path $env:USERPROFILE '.blood\bin\blood.exe'
Push-Location blood
& $blood check --all-errors
& $blood test --show-output
Pop-Location

python -B blood/design/verify_thorbis_sync.py
python -B blood/verify_parity.py
python -B blood/verify_blood_slice.py
python -B blood/verify_acceptance.py
python -B blood/verify_obs_live.py
python -B blood/verify_live_window.py
```
