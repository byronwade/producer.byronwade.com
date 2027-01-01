# Producer — Blood Implementation & Migration Assessment

**Maturity label:** **Experimental** (Blood `v0.0.28`, contained entirely under `blood/`).
The shipped/active Rust + WebView2 Producer desktop application (`Cargo.toml`, `Cargo.lock`, `crates/`, `studio-ui/`) remains preserved and is built independently via `python scripts/build_release.py`. See [docs/PRODUCER-BLOOD-ARCHITECTURE.md](../docs/PRODUCER-BLOOD-ARCHITECTURE.md) for the full unified architecture, dependency/licensing SBOM, and `rea-bloodshot` audit.

## Toolchain & Verification Environment

| Item | Verified Value |
|---|---|
| Language / compiler | `blood 0.0.28 (#905363dd, store vintage #b6a0044a)` |
| Archive | `blood-0.0.28-windows-x86_64.zip` |
| Archive SHA-256 | `096ab95093b94792736121437f43f5eed7a240d14030196c126db79dd1f6aa0b` |
| Install location | `C:\Users\bcw19\.blood` (`bin\blood.exe`, `bin\bdev.exe`, `share\blood\`) |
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

| Binary | Entry Point | Exact Size (bytes) | Role |
|---|---|---:|---|
| `blood/producer-blood.exe` | `producer_app.main` | **4,439,040** (4.23 MiB) | Unified desktop Producer app (Home, Live, Canvas, Edit, Film, 3D Studio, Scopes, Vector art, 7 Hubs, 13 Settings pages) — clean solid-canvas zero-sidebar floating-island layout, D3D12 + DirectWrite + DirectComposition + opt-in live OBS 33.0.3 capture/recording/4-slot RTMP/replay/display capture/mic gain + Windows DPAPI vault |
| `blood/producer-mcp-blood.exe` | `producer_mcp.main` | **2,117,120** (2.02 MiB) | Companion **89-tool** MCP (`2026-07-28` / `2025-11-25`) stdio server (default `"session_mode": "mock"`; opt-in `--live-obs` / `PRODUCER_BLOOD_LIVE_OBS=1`) |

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
- `obs_native.c` / `media.blood` — strictly opt-in live OBS 33.0.3 D3D11 + 48 kHz stereo audio session (never invoked by passive `obs_probe_runtime`; refuses startup if `obs64.exe` is running; acquires `RTWorkQ.dll` lock; transiently stages `obs-amf-test.exe` and `obs-nvenc-test.exe` around safe module loading with 10×50ms `DeleteFileW` retry cleanup and removes `obs-ffmpeg-mux.exe` conditionally only when both recording and replay buffer are idle and unconditionally on teardown; `obs_startup` passes an isolated per-process temp `module_config_path` (`%TEMP%/producer-blood-obs-<pid>`, recursively removed on teardown after `obs_shutdown()` / `FreeLibrary`, matching Rust's `crates/libobs-sys/src/loader.rs`); loads `"win-wasapi"`, `"win-dshow"`, and opt-in `"win-capture"` (kept isolated inside that temp directory; never loaded by passive `obs_probe_runtime` or default mock mode) while deliberately excluding `"rtmp-services"` to prevent outbound service-catalog updates; registers in-process offline custom RTMP service `"producer_rtmp_custom"` (`_Static_assert(sizeof(obs_service_info_abi) == 216)`) with `SecureZeroMemory` key wiping and `[REDACTED]` error scrubbing; installs silent `obs_quiet_log_cb` via `base_set_log_handler` and restores on teardown so OBS never writes non-JSON bytes to MCP `stdout`; checks `obs_enum_encoder_types` before creating encoders and falls through `"auto"` candidates starting with `h264_texture_amf`, `amd_amf_h264`, `jim_nvenc`, `obs_nvenc_h264_tex`, `obs_nvenc_h264`, `obs_x264`; attaches real `obs_volmeter` (`OBS_FADER_LOG = 2`) mic metering, mute control, and `obs_source_set_volume` dB-to-linear gain control; enumerates/attaches Windows Display Capture (`monitor_capture` / `monitor_id`); non-blocking `TryEnterCriticalSection` `640×360` raw RGBA preview callback; `ffmpeg_muxer` MKV recording, **4-slot** simultaneous `rtmp_output` live H.264/AAC streaming (`MAX_STREAM_SLOTS = 4`, `producer_obs_stream_{start,stop,stats}_slot`, `producer_obs_stream_stop_all`, single-slot aliases delegate to slot `0`, `drop_threshold_ms: 700`, `pframe_drop_threshold_ms: 900`, `dyn_bitrate: false`, reconnect disabled), and `replay_buffer` + `proc_handler_call("save")` Instant Replay Buffer (`producer_obs_replay_{start,save,stop,is_active}`); plus Windows DPAPI OS credential vault via dynamic `crypt32.dll` (`CryptProtectData` / `CryptUnprotectData`, user-account scoped, entropy `"ProducerBloodVaultV1"`, `CRYPTPROTECT_UI_FORBIDDEN`, atomic `.dpapi.tmp` → `MoveFileExW` replace into `<state_dir>/vault/<name>.dpapi`, `SecureZeroMemory` plaintext, `LocalFree` Crypt* output, exports `producer_vault_{save,load,delete,exists}`)).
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
  - **40pt Docbar** inside workspace rooms; **25pt Statusbar** helper with amber `• N tool update(s)` pill and `?` button; **5-tab mobile bottom nav** at `390×844`.
- **Rooms, Hubs & Settings (compact horizontal pill bars replace inner `250pt` decks and `240pt` Settings sidebar):**
  - `views_home_chat.blood`: centered editorial stream inside the `14px` floating `p.sheet` work surface (no raw-hex emblem wash, `p.panel_raised` emblem & context pill, `14pt` body prose / `13pt` report headers / `11.5pt` micro-footer, whisper `p.border` vertical tick ruler, and `p.field` inset `12px`-radius bottom `"Message…"` composer well).
  - `views_live_scopes.blood`: compact horizontal scene-pill bar at top (duplicate top `Mixer` button removed), full-width smooth `640×360` GPU Dusk/Moonlight horizon texture (`dusk_horizon` / `night_horizon`), 4 quick-cue cards, `Cut v` default transition transport strip, collapsible 6-track Audio Mixer drawer using live `s.obs_live_mic_db` on track 0 when live, and crisp thin broadcast Histogram spikes on Video Scopes.
  - `views_scene_editor.blood`: compact horizontal layer-toggle pill strip above `1920 × 1080` caption, edge-to-edge dotted canvas grid, full-size centered `16:9` GPU Dusk/Moonlight/Black horizon, optional `Guides` / `Empty monitor` rendering, quiet default load selection chrome, and bottom toolbar (`Select | Hand | Cam | Text | Shape | Guides | − | Fit | + | Undo | USD | Inspector`).
  - `views_creative.blood` + `views_workflows.blood`: compact horizontal media preset/queue bar in **Edit** (`16:9` Program Video Monitor capped at `362×204`, SMPTE timecode, editorial bar, `.otio/.edl/.srt/Export MP4`, multitrack timeline with 32-bar A1 audio waveforms, clickable contrast-safe clip labels, red triangular playhead cap), horizontal scene selector pills in **Film**, and compact horizontal stage selector pill bar (`1..8`) in **3D Studio** workflows (single `Save stage` commit CTA, single-line `Production runs & checkpoints` header, visibly differentiated Quality A/B frames `agx_digital -0.65 EV` vs `kodak_2383_warm +0.45 EV`).
  - `views_hubs_settings.blood`: all 7 hubs (`Activity`, `Productions`, `Library`, `Team`, `Automations`, `Workspaces`, `Connections`), sleek horizontal Settings header (`← Back`, `Settings`, keyword search) + 2-row 13/13 filterable pill tabs (with `"Nothing matches"` + `Clear search`), and **all 13/13 dedicated Settings pages** (including visually masked stream-key controls backed by Windows DPAPI Vault in `SettingsTab.Streaming` — `"••••••••••••••••"` or `"No stream key set"` at rest with `"Enter key"` / `"Replace key"`, `"Lock & hide"`, `"Save to Vault"`, `"Clear"`, and `"Windows DPAPI Vault"` / `"In memory"` / `"Empty"` badges — plus Live hardware routing card in `SettingsTab.Devices` exposing enumerated DirectShow cameras, WASAPI mics/outputs, and Windows Display Capture monitors).
- `views_palette.blood`: `Ctrl+K` palette matching Thorbis `tw-d-cmd.png` / `tw-l-cmd.png` (translucent mix scrim — never blurred, `2px` electric-blue input focus ring, unified single-program `Places` room list, right-aligned mono shortcuts, instant zero-animation toggle).

## Verified Results (this build)

| Check | Result |
|---|---|
| `blood check --all-errors` | `ok: check` (exit 0) |
| `blood test --show-output` | **50/50 passed**, 0 failed, 0 skipped, 0 refused (includes `vault_dpapi_roundtrip_and_zero_plaintext_on_disk` raw-byte canary scan) |
| `python -B blood/design/verify_thorbis_sync.py` | **PASS** (`source_status: "exact_match"`, SHA-256 `5C30FC40C969A2A32BB26373F2A59C413E3AE8C122F2550DD64024A2C4176A66`) |
| `python -B blood/verify_parity.py` | **8/8 match** (verified prior to UI/RTMP passes; core engines unchanged since) |
| `python -B blood/verify_blood_slice.py` | **121/121** stdio E2E checks (89 tools, 10 `mcp_eval.xml` QAs, 16 core E2E checks, default `"session_mode": "mock"`) |
| `python -B blood/verify_acceptance.py` | **6/6 suites passed**: cross-app graph & selective rerender (`queued: 1`, `skipped_clean: 1`), real Blender 5.2 fortress plate (`640x360`, `.blend` `122,628` B, `.usd` `299,003` B) + FFmpeg green-screen/LUT composite + multi-segment concat `.mp4` (`108,399` B, `3.96s`), real viseme digital character (`12` keys, `.blend` `114,278` B, `.mp4` `9,724` B, `1.0s`), 10-step AI plan/execute/undo (`limitations: 4`, `rev 1 → 3 → 1`, `nodes_delta: 7`), **26 headless D3D12 PNGs** generated from the single `producer-blood.exe` (including `home-dark-1440.png` `423,225` B, `home-light-1440.png` `422,184` B, `home-obsidian-1440.png` `415,265` B, `home-dark-390.png` `144,967` B `780x1688` single-line headers, `live-dark-1440.png` `843,068` B, plus standalone `settings-streaming-dark-1440.png` `414,219` B), reliability/corrupt JSON/missing asset/job lifecycle/OBS safety (`obs_found: true`, `obs_initialized: false`) |
| `python -B blood/verify_obs_live.py` | **PASS** (`skipped: false`): app `--obs-live-smoke` MKV recording (`encoder_used: "h264_texture_amf"`, `26` encoders, `2` cameras, `5` mics/`mic_attached: true`, `9` outputs, `3` displays, `184` frames, `230,400` non-black px, `30.0` fps, `33.6` ms p99, `ffprobe` MKV `928,894` B, `1.233s`, `h264 1280x720`, `aac 48000 Hz`); simultaneous **2-destination** offline custom RTMP loopback (`stream_passed: true`, `h264_texture_amf`, `564,027` B / `37` frames / `0` dropped, `ffprobe` FLV A `641,596` B, `1.533s`, `h264 1280x720`, `aac 48000 Hz`; `stream2_passed: true`, `h264_texture_amf`, `548,661` B / `36` frames / `0` dropped, `ffprobe` FLV B `764,343` B, `1.833s`, `h264 1280x720`, `aac 48000 Hz`); Instant Replay Buffer (`replay_passed: true`, `replay_encoder: "h264_texture_amf"`, `ffprobe` MKV `953,629` B, `1.233s`, `h264 1280x720`, `aac 48000 Hz`); `canary_keys_leaked: false`, `rtmp_services_dir_absent: true`, `win_capture_dir_absent: true`; MCP `--live-obs` (`session_mode: "live"`, `display_count: 3`, `h264_texture_amf`, `ffprobe` MKV `851,414` B, `1.133s`, `h264 1280x720`, `aac 48000 Hz`); `blood_exes`: only `producer-blood.exe` & `producer-mcp-blood.exe` |
| `python -B blood/verify_live_window.py` | **PASS** (`rooms_verified: 4`, `class_name: BloodUiWindowClass`, `msaa_accessible_ok: true`, `hung: false`, `exit_code: 0`): `Home` (`20` pointer events, `19` ASCII+Unicode `WM_CHAR`, `keys_posted: true`, `4` resizes, handles `396`→`668` settled→`649` end [`-19` delta], WS `77.42`→`169.37`→`169.80` MB), `Live` (`394`→`425`→`425` [`0`], `93.03` MB), `Canvas` (`272`→`425`→`425` [`0`], `93.48` MB), `Edit` (`396`→`425`→`425` [`0`], `92.38` MB) |
| Rust `cargo check --workspace --tests --examples` | **PASS** (`49.34s`) |
| Rust `cargo test --locked -p producer-mcp` | **25 passed**, 0 failed, 1 ignored (`12` unit + `1` golden + `12` rpc) |
| Rust `cargo test --locked -p studio-app --lib -- tooling security` | **16 passed**, 0 failed |
| `python scripts/build_release.py` | **PASS**: Clean `target/release/producer.exe` (`39,137,280` B) and `target/release/producer-mcp.exe` (`6,469,120` B) with zero personal paths (embeds `studio-ui/` Settings-from-Home visibility fix) |
| `python -B -E -m unittest discover -s research -v` | **25/25 OK** (`61.451s`) |
| `python -B -I -m unittest discover -s research/release -v` | **10/10 OK** (`0.188s`) |
| Rust UI regression suites (7/7, release `producer.exe`) | **PASS**: `verify_tooling_ui.py` (`15` screens), `verify_review_ui.py` (`87` checks), `verify_harness_ui.py` (exit 0), `verify_comfort_ui.py` (`67` checks), `verify_workflow_ui.py` (`34` screens), `verify_film_ui.py` (`3` scenes × `3` views × `4` sizes), `verify_studio_mcp_ui.py` (native Connected apps) |
| `node research/verify-evidence.mjs` | Failed strictly due to Windows `core.autocrlf=true` expanding 18 LF bytes to CRLF on `research/protocol.json` (`1422` vs `1404`; record untouched) |

## Honest Remaining Gaps
1. **Live OBS parity scope:** Opt-in live OBS 33.0.3 D3D11 + 48 kHz audio startup, hardware AMF/NVENC test-helper staging (`h264_texture_amf`, `26` encoders registered on host), WASAPI/DirectShow/Windows Display Capture enumeration and `obs_volmeter` + `obs_source_set_volume` mic metering/gain (`2` cameras, `5` mics with `mic_attached: true`, `9` outputs, `3` displays), raw RGBA preview callback, `ffmpeg_muxer` H.264/AAC MKV recording, simultaneous **2-destination** verified (4-slot capable) offline custom RTMP loopback streaming (`producer_rtmp_custom`, zero `rtmp-services.dll`, zero canary key leaks), `replay_buffer` + `proc_handler_call("save")` Instant Replay MKV saving, Windows DPAPI credential vault (`crypt32.dll`, zero plaintext bytes on disk), and opt-in `producer-mcp-blood.exe --live-obs` (`"session_mode": "live"`) are verified via `blood/verify_obs_live.py` (passive `obs_probe_runtime` stays read-only with `obs_initialized: false`; default MCP stays `"session_mode": "mock"`; zero leftover helper EXEs or `rtmp-services/` / `win-capture/` cache directories in the repo root or `blood/` (`obs_startup` isolates module config in `%TEMP%/producer-blood-obs-<pid>`, removed on teardown). Remaining gaps: visual dot-masking during active text entry inside Blood `ui.TextField` (masked at rest with `"••••••••••••••••"` and explicit `"Enter key"` / `"Lock & hide"` / `"Save to Vault"` / `"Clear"` flow) and WHIP output remain open.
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
