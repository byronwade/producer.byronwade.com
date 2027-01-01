# Producer & Experimental Blood Architecture

**Status:**
- **Current (shipped/active desktop product):** Rust + Tauri/WebView2 workspace (`Cargo.toml`, `crates/bloodshot-core`, `crates/libobs-sys`, `crates/obs-bridge`, `crates/producer-mcp`, `crates/studio-app`, `studio-ui/`).
- **Experimental (self-contained under `blood/`):** Blood `v0.0.28` unified native desktop app (`producer-blood.exe`) + companion headless stdio MCP server (`producer-mcp-blood.exe`) built with Direct3D 12 + DirectWrite + DirectComposition + zero WebView2 dependency.

Neither path replaces the other without a separate engineering proposal, full live-capture parity, and explicit release approval.

## System Topology

```mermaid
flowchart LR
    U["Creator (Create / Direct / Pro)"] --> APP["Producer Blood (producer-blood.exe)"]
    APP --> CORE["Producer Core (.producer package)"]
    AI["Producer Intelligence (16 roles, 10 steps)"] --> CORE
    MCP["producer-mcp-blood.exe (89 tools)"] --> CORE
    APP --> BL["Blender 5.2.1 LTS Bridge (.blend / .usda / PNG)"]
    APP --> FF["FFmpeg 9.1 / FFprobe 9.1 Bridge"]
    APP --> OBS["OBS 33.0.3 Read-Only Probe + Opt-In Live Engine (obs_native.c)"]
```

## Product Boundaries

1. **Portable `.producer` Core (`blood/producer-core/`):**
   - Stores `project.json`, `graph.json`, `assets.json`, `timeline.json`, `continuity.json`, `render_queue.json`, and immutable revision snapshots under `history/rev-N.json`.
   - Content-addresses media with pure SHA-256 (`sha256.blood`), keeping original camera/Live recordings immutable.
   - Propagates `stale_render` downstream from Studio scene mutations to `render_output` / `timeline_instance` nodes without altering editorial clip timings (`start_s`, `duration_s`) or clean unaffected shots.
2. **Single Unified Desktop Program:**
   - Blood `v0.0.28` requires `std.sys.Host` to be granted only inside a `pub fn main()` belonging to a package with zero workspace dependents.
   - `producer-studio` is therefore a shared library (no `entry`), wrapped by the single desktop program-root package `producer-app` → `blood/producer-blood.exe` (mirroring Rust's `producer.exe` + `producer-mcp.exe`). The 3 redundant split packages (`producer-live-app`, `producer-studio-app`, `producer-edit-app`) and unused `views_launcher.blood` were removed.
   - All rooms (Home, Record & live, Scene canvas, Edit, Film desk, 3D Studio, Video scopes, Vector art, 7 Hubs, 13 Settings pages) share the same `Producer Core`, `Ctrl+K` command palette, `Create | Direct | Pro` progressive-disclosure modes, and Thorbis Design tokens.
3. **Producer Intelligence & 89-Tool MCP:**
   - Exposes 89 strict-schema stdio JSON-RPC 2.0 tools (including 17 new `.producer`, screenplay/continuity, FFmpeg/Blender, render-queue, and 10-step planner tools).
   - Zero live paid API calls, zero unauthorized uploads, and explicit limitation reporting on every dry-run/executed plan.
4. **Rust Desktop App Preservation:**
   - Existing `crates/` and `studio-ui/` remain intact, including PR #24–#26 features and the merged Local Tooling Manager (`crates/studio-app/src/tooling.rs`, `studio-ui/tooling-manager.{js,css}`).
   - Connected standalone media tools (`crates/CONNECTED.md`, 20 `media-*` tools + `bloodshot-qa`) are never edited directly.

## Blood `v0.0.28` Capabilities & Pre-Alpha Limits

- **Verified working:** Native Windows x86_64 builds (`clang 22.1.8` + `lld-link`), D3D12 + DirectWrite headless PNG rendering (`~538–912 us` GPU submit on host RTX 3080), Win32 `LoadLibraryExW` OBS probing, Win32 JobObject-contained subprocess bridges for FFmpeg 9.1 and Blender 5.2, strict JSON codecs, and workspace-scoped native unit tests.
- **Deliberately avoided / limits:**
  - Pre-alpha language; no backward-compatibility guarantees prior to `1.0`.
  - Unaudited built-in networking/crypto (`http`, `tls`, `tls.io`, `crypto.awslc`, `tls.awslc`) are never imported.
  - `std.sys.Host` restricted to dependency-free program-root packages.
  - `std.parse.f32` unavailable (uses `std.json.decode<f32>`), bitwise NOT on `u32` uses `^ 0xffffffffu32`, `catch` applies to typed error enums/structs rather than `Result<T, str>`.

## `blooplabs-ai/rea-bloodshot` External Audit

- Inspected via `gh` metadata: Linux-targeted (Ubuntu 24.04) Blood + Bloodshot video rebuild / cel-redraw / frame-verifier prototype.
- **Licensing status:** `licenseInfo: null` (no explicit open-source license detected).
- **Decision:** Zero code copied from `rea-bloodshot`; only publicly documented concepts/design parity with this repo's own `crates/bloodshot-core/` were used.

## External Dependency & Licensing SBOM

| Component | Version / Source | License / Risk Notes |
|---|---|---|
| Producer desktop & workspace | This repository | GPL-2.0 (`CONTRIBUTING.md`) |
| Blood toolchain | `v0.0.28` (`096ab950...6aa0b`) | Pre-alpha; unaudited TLS/crypto excluded |
| Thorbis Design tokens | Local `C:/Dev/thorbis-design/src/styles/tokens.generated.css` (`5C30FC40...76A66`) | Local token sync verified by `blood/design/verify_thorbis_sync.py` (`exact_match`) |
| OBS Studio runtime | `33.0.3` (`obs.dll`, read-only probe + opt-in live `obs_native.c` in Blood) | GPL-2.0; passive probe keeps `initialized=false`; opt-in engine refuses startup if `obs64.exe` is running |
| Blender | `5.2.1 LTS` (external subprocess) | GPL-3.0+; invoked out-of-process with parameterized scripts |
| FFmpeg / FFprobe | `9.1` (external subprocess) | LGPL/GPL build-dependent; invoked out-of-process |
| Optional Hunyuan3D 2.1 (probe warning only) | External model (not bundled) | **Territorial commercial-use restrictions** — verify distribution region before enabling |
| `blooplabs-ai/rea-bloodshot` | Inspected externally only | `licenseInfo: null` — **no code copied** |

## Measured Verification Baselines

Hardware: `AMD Radeon RX 7900 XTX` (`24.0 GiB`, Adapter 0) + `NVIDIA GeForce RTX 3080` (`9.8 GiB`, Adapter 1), Windows, Python `3.12.10`, Node `v22.21.1`.
Key commits on branch `t3/merge-cleanup-rebuild-producer`: `138764e` (merged unmerged tooling/`blood/`/`scene_speed.rs`), `ab65dd5` (Thorbis sync + `producer-core` + FFmpeg/Blender bridges), `94f1ac7` (initial multi-app + Palette + 89-tool MCP), `d1870b8` (initial Thorbis UI + 6-suite acceptance), `0d957cd` (1:1 Rust-UI structural parity rebuild), `edf9f9d` (Settings-from-Home fix + Canvas/Look/Productions polish + `producer_core` secret boundary fix), `00497a9` (Edit Monitor/waveforms + Live guides + `obs_bridge.store` secret boundary fix + `verify_live_window.py`), `144221e` (16-tool catalog / 21-connected-media-tools / 89-tool MCP parity), `3277db7` (global shortcuts / Settings `Layout` & `Shortcuts` / interactive Win32 soak), `7e7766c` (13/13 Settings pages & keyword search), `57fdde4` (single unified `producer-blood.exe` + full Rust page-parity polish), `739521a` (GPU Dusk/Moonlight horizons, `studio.webp` quadrants, Quality A/B, active-thread routing, Edit clip labels), `e4aeba2` (hub empty states, dynamic Automations, single-CTA Tooling, 26-PNG verification), `35722d8` (opt-in OBS 33.0.3 live capture/recording + extended soak verifier), plus this zero-sidebar floating-island layout redesign (halftone dot-matrix desktop flanks, clean `#0A0A0A` `390×844` mobile, 44pt transparent top bar, floating 4-icon capsule + 2 bottom-left circles, centered editorial Home feed with vertical tick ruler & floating composer + micro-footer, top-right stacked Production & Studio Crew cards, compact horizontal pill bars replacing inner 250pt room decks & 240pt Settings sidebar), hardware AMF/NVENC encoder probing (`h264_texture_amf`, 26 encoders), WASAPI/DirectShow device routing with `obs_volmeter`, and opt-in `producer-mcp-blood.exe --live-obs` (silent `base_set_log_handler` for MCP stdio). All four `app/fast-scenes` (`1aeb67a`, `5f3b112`, `d2267b0`, `e2b2483`) Rust fixes are confirmed already present in `HEAD`.

- `blood/producer-blood.exe`: `4,382,208` bytes
- `blood/producer-mcp-blood.exe`: `2,096,640` bytes
- `target/release/producer.exe`: `39,137,280` bytes (clean, zero personal paths; embeds `studio-ui/harness.css` + `studio-ui/sidebar.js` Settings-from-Home fix)
- `target/release/producer-mcp.exe`: `6,469,120` bytes (clean, zero personal paths)
- `blood check --all-errors`: `ok: check` (exit 0)
- `blood test --show-output`: `50/50` passed, `0` failed, `0` skipped, `0` refused
- `blood/design/verify_thorbis_sync.py`: `PASS` (`exact_match`, SHA-256 `5C30FC40C969A2A32BB26373F2A59C413E3AE8C122F2550DD64024A2C4176A66`, `draw_floating_left_dock` + `draw_floating_right_cards` present, `draw_rust_sidebar` absent, `Ctrl+K` focus ring, zero nav blue washes)
- `blood/verify_parity.py`: `8/8` match (verified prior to mobile/Live polish; core engines unchanged since)
- `blood/verify_blood_slice.py`: `121/121` stdio E2E checks (16-tool `producer_tooling_status` verified, 89 tools, default `"session_mode": "mock"`; verified prior to mobile/Live polish; MCP unchanged since)
- `blood/verify_acceptance.py`: `6/6` suites passed, **26** headless D3D12 PNGs from the unified `producer-blood.exe` across Live, Canvas, Edit, Motion Graph, Lip-Sync, Film, Shot Pipeline, Dailies/QC, Vector art, Studio, Quality A/B, Scopes, Activity, Productions, Library, Team, Automations, Workspaces, Connections, Settings Look/Tooling, and Palette (including `home-dark-390.png` `149,487` B `780x1688`, `home-dark-1440.png` `1,424,076` B, `home-light-1440.png` `1,232,367` B, `home-obsidian-1440.png` `1,423,280` B, `live-dark-1440.png` `1,125,783` B; see [blood/MIGRATION.md](../blood/MIGRATION.md) for per-suite byte counts and durations)
- `blood/verify_obs_live.py`: `PASS` (`skipped: false`): app `--obs-live-smoke` (`encoder_used: "h264_texture_amf"`, `26` encoders, `camera_count: 2`, `mic_count: 5`, `mic_attached: true`, `output_count: 9`, `frames_received: 56`, `non_black_pixels: 230,400`, `measured_fps: 30.1`, `p99_ms: 33.8`, `ffprobe` MKV `929,062` B, `1.233s`, `h264 1280x720`, `aac 48000 Hz`); MCP `--live-obs` (`session_mode: "live"`, `encoder_used: "h264_texture_amf"`, `26` encoders, `2` cameras, `5` mics, `9` outputs, `ffprobe` MKV `851,217` B, `1.133s`, `h264 1280x720`, `aac 48000 Hz`); `blood_exes`: only `producer-blood.exe` & `producer-mcp-blood.exe` (zero leftover helper EXEs)
- `blood/verify_live_window.py`: `PASS` (`rooms_verified: 4`, `class_name: BloodUiWindowClass`, `msaa_accessible_ok: true`, `hung: false`, `exit_code: 0`: `Home` with `20` pointer events, `19` ASCII+Unicode `WM_CHAR`, `keys_posted: true`, `4` resizes, handles `396`→`670` settled→`651` end [`-19`], WS `77.42`→`173.31`→`169.69` MB; `Live` `405`→`425`→`425` [`0`] at `98.42` MB; `Canvas` `272`→`425`→`425` [`0`] at `97.88` MB; `Edit` `405`→`425`→`425` [`0`] at `98.44` MB)
- `cargo check --workspace --tests --examples`: `PASS` (`49.34s`)
- `cargo test --locked -p producer-mcp`: `25` passed, `0` failed, `1` ignored (`12` unit + `1` golden + `12` rpc)
- `cargo test --locked -p studio-app --lib -- tooling security`: `16` passed, `0` failed
- `python -B -E -m unittest discover -s research -v`: `25/25` OK (`61.451s`)
- `python -B -I -m unittest discover -s research/release -v`: `10/10` OK (`0.188s`)
- Rust UI regression suites (7/7, release `producer.exe`): `verify_tooling_ui.py` (`15` screens), `verify_review_ui.py` (`87` checks), `verify_harness_ui.py` (exit 0), `verify_comfort_ui.py` (`67` checks), `verify_workflow_ui.py` (`34` screens), `verify_film_ui.py` (`3` scenes × `3` views × `4` sizes), `verify_studio_mcp_ui.py` (native Connected apps) — all **PASS**.
- Known Windows CRLF note: `node research/verify-evidence.mjs` reports `1422 !== 1404` on `research/protocol.json` strictly due to `core.autocrlf=true` expanding 18 LF bytes to CRLF on checkout (`18` CRLF pairs, `0` LF-only); the committed research record file was not altered.

## Open Gaps Before Any Product Promotion

1. Live RTMP streaming output (`"rtmp-services"` intentionally excluded to avoid outbound network calls; hardware AMF/NVENC probing with `h264_texture_amf`, WASAPI/DirectShow device routing with `obs_volmeter`, and opt-in `producer-mcp-blood.exe --live-obs` are now verified via `blood/verify_obs_live.py`, while passive `obs_probe_runtime` stays `obs_initialized: false` and default MCP stays `"session_mode": "mock"`).
2. Full per-widget UIA automation tree beyond the Win32 MSAA root (`AccessibleObjectFromWindow`) and prolonged human pointer/IME/screen-reader testing.
3. Rust-hosted tooling/model manager parity, Blood `v0.0.28` pre-alpha maturity (remains **Experimental**, branch not pushed to `main`), and explicit engineering/release approval before promoting any Blood component.
