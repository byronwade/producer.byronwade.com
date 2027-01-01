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
| `blood/producer-blood.exe` | `producer_app.main` | **4,434,944** (4.23 MiB) | Unified desktop Producer app (Home, Live, Canvas, Edit, Film, 3D Studio, Scopes, Vector art, 7 Hubs, 13 Settings pages) — D3D12 + DirectWrite + DirectComposition + opt-in live OBS 33.0.3 session |
| `blood/producer-mcp-blood.exe` | `producer_mcp.main` | **2,063,360** (1.97 MiB) | Companion **89-tool** MCP (`2026-07-28` / `2025-11-25`) stdio server |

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
- `obs_native.c` / `media.blood` — strictly opt-in live OBS 33.0.3 D3D11 + 48 kHz stereo audio session (never invoked by passive `obs_probe_runtime`; refuses startup if `obs64.exe` is running; acquires `RTWorkQ.dll` lock; loads safe non-Qt core modules with `core/<m>/data` + legacy data paths; checks `obs_enum_encoder_types` before creating encoders so unavailable hardware encoders fall through to registered `obs_x264`; non-blocking `TryEnterCriticalSection` `640×360` raw RGBA preview callback computing real FPS/p99 frame times; `ffmpeg_muxer` H.264 + `ffmpeg_aac` 192 kbps MKV recording with retried temporary `obs-ffmpeg-mux.exe` cleanup on stop).
- `media.blood` — Win32 WIC/FFmpeg decode + cache wrapper, contained JobObject runner, safe wrappers for live OBS preview/recording, and `crop_rgba` quadrant slicing (`studio.webp` 2×2 sprite sheet → `cinema`/`crew`/`archive`/`desk`).
- `hardware.blood` / `store.blood` / `tooling.blood` / `scopes.blood` — bounded local probes, GPU/VRAM/WSL2/license warnings, shared studio store, and per-pixel `generate_horizon_scenery` (`640×360` GPU Dusk & Moonlight sky gradients, starfield, aspect-corrected Gaussian sun/moon halo, and multi-octave anti-aliased mountain ridges with masked `u64` `hz_hash`).
- `ffmpeg_bridge.blood` — validated subprocess wrapper (Win32 JobObject containment, shell metacharacter rejection, separate `escape_ffmpeg_concat_path` preserving Windows drive colons and `escape_ffmpeg_filter_path` for `lut3d`) supporting `probe_media`, synthetic green-screen take generation, `chromakey` + `despill` + contact shadow + `.cube` LUT compositing, proxy/thumbnail generation, PNG sequence encoding, and multi-segment `.mp4` concat export.
- `blender_bridge.blood` — parameterized headless Blender 5.2.1 LTS Cycles CPU bridge (zero arbitrary code execution) generating real `.blend`, OpenUSD `.usda`, `plate.png` virtual environments (`ancient_mountain_fortress`, `coastal_lighthouse`, `studio_cyclorama`), and articulated digital character PNG sequences driven by Bloodshot 12-viseme keyframes.

### 4. `blood/producer-mcp/` (`1.0.0`) — 89-Tool MCP Server
- Protocol `2026-07-28` / `2025-11-25` stdio JSON-RPC 2.0 (including batching, `logging/setLevel`, `completion/complete`, 9 resources, 6 resource URI templates, 10 prompts).
- Strict schemas (`additionalProperties: false`, `title`, `annotations`, `outputSchema` on v1.0.0 and core tools, guided error recovery codes).
- Adds **17 core tools** in `tools_core.blood` (`project_*`, `screenplay_compile`, `continuity_audit`, `studio_composite_greenscreen`, `studio_render_blender_scene`, `studio_retarget_character`, `edit_timeline_op`, `edit_export_sequence`, `render_queue_*`, `intelligence_plan_and_execute`), bringing total tools from 72 → **89**.

### 5. `blood/producer-studio/` — Rust-Parity UI + Thorbis Design System Tokens
- Token sync pinned in [design/thorbis-tokens.json](design/thorbis-tokens.json) and enforced by [design/verify_thorbis_sync.py](design/verify_thorbis_sync.py) (dark `#0A0A0A`/`#171717`/`#F7F4EE`/`#507CF0`, obsidian `#000000`/`#121212`, light `#F7F4EE`/`#FDFCFA`/`#2B251F`/`#325FD0`, quiet place marks, `240pt` sidebar matching Rust `--side: 240px`, `320pt` inspector, `44pt` titlebar, `40pt` docbar, sentence-case chrome, zero forbidden legacy Framer hexes, floating `14px` sheet, `inset_text_field_focused` electric-blue ring, zero blue row washes in nav rails or settings nav).
- Exact Rust shell geometry (`main.blood` + `chrome.blood`), verified side-by-side against live Rust `studio-ui/` screenshots (`target/rust-ui-ref/`):
  - **240pt Left Primary Sidebar** (collapsible to `56pt` mini rail): `24×24` Producer logo + collapse toggle, `Home` + `Studio tools` grid menu (`Live`, `Canvas`, `Edit`, `Film`, `3D Studio`, `Scopes`, `Vector art`, `Create | Direct | Pro` Experience Levels, `Ctrl+K`), primary nav (`New chat`, `Search`, `Activity` | `Productions`, `Library`, `Team`, `Automations`, `Workspaces`), `Recent conversations` + `Ask Producer` split-chat button, and pinned footer (`Teleprompter` toggle + `Local Studio` account + round `Connections` & `Settings` buttons).
  - **44pt Top Titlebar** on canvas: clean `+` button on Home and all 7 hubs, open-view tabs (`Record & live`, `Canvas`, `Edit`, `3D Studio`, `Video scopes`, `+`) on Settings only, clickable `<Project> v / <Document> v` breadcrumb on Workspace rooms, and fixed-width right-aligned `Mic` mute + `Record` (`100pt`) & `Go live` (`104pt`) pair (`Go live` uses ink commit fill on Home/Hubs/Live/SceneCanvas and subtle fill elsewhere).
  - **320pt Column-2 Docked Chat sheet** (between sidebar and main sheet, toggled via `Split` or `Ask Producer`), matching Rust's `#aiPanel` empty state, starter actions, message bubbles, undoable tool cards, and composer.
  - **40pt Docbar** inside the floating `14px` sheet on workspace rooms only (`Record & live`, `Canvas`, `Edit`, room tab, `+`, contextual room actions including `Live chat`/`Where to stream`/`Devices`/`+ Clip`/`Split clip`/`Scopes`/`Export` without duplicating Edit sub-tabs, `Split`, `Layout`, `Full`).
  - **25pt Statusbar** with amber `• N tool update(s)` pill and `?` button; **5-tab mobile bottom nav** (`Home`, `Productions`, `Library`, `Workspaces`, `More`) at `390×844`.
- **Rust-Matched Home, Rooms, Hubs & Settings:**
  - `views_home_chat.blood`: *"What are we making?"* centered composer with interactive context chip (`ToggleAttachedContext`), `All | Stream | Animate | Film | 3D Studio` mode tabs (4-up desktop cards, 4 horizontal split rows fitting on `390×844`, and 2-column focused studio spotlight on tab selection), and `active_thread_index`-routed Split Chat (`New chat` header action opens the empty starter view; switching threads in `Recent conversations` renders the selected thread).
  - `views_live_scopes.blood`: `250pt` numbered `Scenes` + `Sound` deck, full-width smooth `640×360` GPU Dusk/Moonlight horizon texture (`dusk_horizon` / `night_horizon`, canvas fallback only if headless without upload; honors `empty_monitor` and `monitor_guides`), 4 quick-cue cards (clock/layout/bookmark/sparkle icons), `Cut v` default transition transport strip, collapsible 6-track Audio Mixer drawer, and crisp thin broadcast Histogram spikes on Video Scopes.
  - `views_scene_editor.blood`: `250pt` `Scenes` expandable layer tree (`Lower Third Title` hidden by default), edge-to-edge dotted canvas grid, full-size centered `16:9` GPU Dusk/Moonlight/Black horizon with `1920 × 1080` / `Test session` captions, pointer cursor stem icon for Select, optional `Guides` / `Empty monitor` rendering, quiet default load selection chrome, and bottom toolbar (`Select | Hand | Cam | Text | Shape | Guides | − | Fit | + | Undo | USD | Inspector`).
  - `views_creative.blood` + `views_workflows.blood`: `250pt` `Media` deck (`Media file`, clickable `Processing preset` cycling `CrispVoice` / `Broadcast Loudness` / `Tighten Pauses` / `Auto Captions`, `Queue processing`, `▾ 21 connected media tools ready`) beside the **Edit** workspace (16:9 Program Video Monitor capped at `362×204` using `night_horizon` in Moonlight mode, SMPTE timecode `00:00:SS:FF / 00:00:20:00`, editorial bar `−1s/±0.5s/+1s/Split/Ripple/Speed/+ Clip`, `.otio/.edl/.srt/Export MP4`, multitrack timeline with 32-bar A1 audio waveforms, clickable contrast-safe clip title overlays across V1/V2/A1/Captions bars, and red triangular playhead cap); `250pt` `Stages` rail for 3D Studio workflows (clickable workflow-selector pill cycling `s.workflows`, single `Save stage` commit CTA, single-line `Production runs & checkpoints` header, visibly differentiated Quality A/B frames `agx_digital -0.65 EV` vs `kodak_2383_warm +0.45 EV`) and `Scenes`/`Shots` rail for Film Desk.
  - `views_hubs_settings.blood`: all 7 hubs (`Activity` with 6 category filter chips + `Back to chat`/`Refresh` + `Today` heading, `Productions` with Rust `03-productions-dark.png` `cinema` empty state + featured index-0 hero row with kind-aware secondary CTA + compact hairline shelf for older productions + 12-template `"Start from a template"` shelf, `Library` with `archive` zero-items empty state + quiet search border + interactive `All provenance v` + active `Find duplicates` toggle + 11 Rust filter chips with counts + clickable `290pt` **File details** inspector panel + filtered empty state, `Team` showing the coastal sunset film crew painting sliced from `studio.webp`, `Automations` dynamically rendering `s.workflows` with per-index `Use in chat`/`Duplicate`/`Edit` actions, amber `"3 license checks"`, and all 8 Editing/Finishing/Delivery tool rows, `Workspaces` with working `CreateWorkspace` button + `desk` zero-items empty state + status-gated `Approve`/`Reject` memory buttons, `Connections` 2-column Services/Studio patchbay wired directly to exact Settings tabs + expandable `21 connected media tools` list), `< Back to work` Settings sidebar (`240pt`) with live keyword-aware search filtering (hiding empty group headers + `"Nothing matches"` / `Clear search` empty state), and **all 13/13 dedicated Settings pages** (exhaustive `match`, `--settings-tab` supports all 13): `Look` (4 miniature window preview cards with straight diagonal `Match Windows` split, circular `Cobalt | Amber | Emerald | Rose` swatches, `Size`, `Stronger contrast`, `Less motion`, `Monitor` `Guide lines` & `Empty monitor` cards backed by smooth GPU Dusk/Moonlight horizon textures & `Monitor buttons: On hover | Always`, and `Reset`), `Layout` (5 panel toggles + Experience level), `Shortcuts` (14 global single-program room shortcuts including `Ctrl+1..4` -> `Home`/`Record & live`/`Scene canvas`/`Edit timeline`, `Esc` overlay/back stack, `Ctrl+\`, `Ctrl+N`, `Ctrl+/`, `Ctrl+M`), `Recording` (live slate `1080p · 30 fps · MKV · 12,000 kbps · ~5.4 GB/hr`, resolution/fps/detail/container, instant replay RAM estimator, encoder), `Streaming` (`YouTube | Twitch | Kick | Facebook | X | Other` RTMP info with zero plaintext keys, 3 countdown rows, soundboard toggle), `Devices` (read-only OBS 33.0.3 runtime & GPU status, `Reprobe`, camera reconnect toggle), `Account` (offline `Local Studio` profile), `Chat` (`Enter | Ctrl+Enter`, message size, folded/open steps + `Reset`), `Connected apps (MCP)` (`89 tools`, `MCP 2026-07-28`), `Tooling & updates` (**16-tool** parity with single top `Update all (N)` primary CTA and subtle per-row `Update`/`Install` buttons, Blender-bundled `Rigify` & `Blender Cycles`, `Blender Kiln` mock commit update, and `Connected media tools · 21 bundled`), `Files` (`state_dir`, `.producer` rev badge, `Reload disk`, `Export .cube` / `Export .usda`), `Privacy` (local-first guarantees, secret redaction notice, read-only OBS safety, live MCP sharing toggles), and `About` (hardware/runtime summary + open-source component licenses).
- `views_palette.blood`: `Ctrl+K` palette matching Thorbis `tw-d-cmd.png` / `tw-l-cmd.png` (translucent mix scrim — never blurred, `2px` electric-blue input focus ring, unified single-program `Places` room list, right-aligned mono shortcuts, instant zero-animation toggle).

## Verified Results (this build)

| Check | Result |
|---|---|
| `blood check --all-errors` | `ok: check` (exit 0) |
| `blood test --show-output` | **49/49 passed**, 0 failed, 0 skipped, 0 refused |
| `python -B blood/design/verify_thorbis_sync.py` | **PASS** (`source_status: "exact_match"`) |
| `python -B blood/verify_parity.py` | **8/8 match** |
| `python -B blood/verify_blood_slice.py` | **121/121** stdio E2E checks (89 tools, 10 `mcp_eval.xml` QAs, 16 core E2E checks) |
| `python -B blood/verify_acceptance.py` | **6/6 suites passed**: cross-app graph & selective rerender (`queued: 1`, `skipped_clean: 1`), real Blender 5.2 fortress plate (`640×360`, `.blend` 122,330 B, `.usda` 299,003 B) + FFmpeg green-screen/LUT composite + multi-segment concat `.mp4` (108,362 B, `3.96s`), real viseme digital character (12 keys, `.blend` 114,237 B, `.mp4` 9,724 B, `1.0s`), 10-step AI plan/execute/undo (`limitations: 4`, `rev 1 → 3 → 1`, `nodes_delta: 7`), **26 headless D3D12 PNGs** generated from the single `producer-blood.exe` (including `art`, `film-shots`, `film-dailies`, `edit-motion`, and `edit-lipsync`), reliability/corrupt JSON/missing asset/job lifecycle/OBS safety (`obs_initialized: false`) |
| `python -B blood/verify_obs_live.py` | **PASS** (`skipped: false`): opt-in live OBS 33.0.3 D3D11 + 48 kHz session via `producer-blood.exe --obs-live-smoke` (`frames_received: 118`, `non_black_pixels: 230,400`, `measured_fps: 30.0`, `p99_ms: 33.6`, `encoder_used: "obs_x264"`), `ffprobe` verified MKV (`827,529` B, `1.233s`, `h264 1280x720`, `aac 48000 Hz`), `blood_exes`: only `producer-blood.exe` & `producer-mcp-blood.exe` (zero leftover `obs-ffmpeg-mux.exe`) |
| `python -B blood/verify_live_window.py` | **PASS** (`rooms_verified: 4`, `class_name: BloodUiWindowClass`, `msaa_accessible_ok: true`, `hung: false`, `exit_code: 0`): `Home` (`23` pointer events, `19` ASCII+Unicode `WM_CHAR`, `VK_BACK`/`VK_TAB`/`VK_ESCAPE`, `4` resizes `390×844`→`1024×700`→`1440×900`→`1280×800`, handles `394`→`666` settled→`650` end [`-16` delta], WS `76.69`→`169.3`→`170.74` MB), `Live` (`302`→`425`→`425` [`0`], `93.01` MB), `Canvas` (`394`→`425`→`425` [`0`], `93.39` MB), `Edit` (`274`→`425`→`425` [`0`], `93.09` MB) |
| Rust `cargo check --workspace --tests --examples` | **PASS** (`49.34s`) |
| Rust `cargo test --locked -p producer-mcp` | **25 passed**, 0 failed, 1 ignored (`12` unit + `1` golden + `12` rpc) |
| Rust `cargo test --locked -p studio-app --lib -- tooling security` | **16 passed**, 0 failed |
| `python scripts/build_release.py` | **PASS**: Clean `target/release/producer.exe` (`39,137,280` B) and `target/release/producer-mcp.exe` (`6,469,120` B) with zero personal paths (embeds `studio-ui/` Settings-from-Home visibility fix) |
| `python -B -E -m unittest discover -s research -v` | **25/25 OK** (`61.451s`) |
| `python -B -I -m unittest discover -s research/release -v` | **10/10 OK** (`0.188s`) |
| Rust UI regression suites (7/7, release `producer.exe`) | **PASS**: `verify_tooling_ui.py` (`15` screens), `verify_review_ui.py` (`87` checks), `verify_harness_ui.py` (exit 0), `verify_comfort_ui.py` (`67` checks), `verify_workflow_ui.py` (`34` screens), `verify_film_ui.py` (`3` scenes × `3` views × `4` sizes), `verify_studio_mcp_ui.py` (native Connected apps) |
| `node research/verify-evidence.mjs` | Failed strictly due to Windows `core.autocrlf=true` expanding 18 LF bytes to CRLF on `research/protocol.json` (`1422` vs `1404`; record untouched) |

## Honest Remaining Gaps
1. **Live OBS parity scope:** Opt-in live OBS 33.0.3 D3D11 + 48 kHz audio startup, raw RGBA preview callback, and `ffmpeg_muxer` H.264/AAC MKV recording are now verified via `blood/verify_obs_live.py` (passive `obs_probe_runtime` stays read-only with `obs_initialized: false`). Hardware encoder probe helpers (`obs-nvenc-test.exe` / `obs-amf-test.exe`) are not copied into `blood/`, so live recording currently uses registered `obs_x264` + `ffmpeg_aac`; live RTMP streaming, hardware camera/WASAPI device routing inside Blood, and live MCP OBS tools (still labeled `"session_mode": "mock"`) remain in Rust (`crates/libobs-sys`, `crates/obs-bridge`).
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
