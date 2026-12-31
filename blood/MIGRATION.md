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
| Host hardware / media tools | `NVIDIA GeForce RTX 3080` (`10,240 MiB` VRAM), `OBS 33.0.3`, `Blender 5.2.1 LTS`, `FFmpeg 9.1` / `FFprobe 9.1`, `Python 3.12.10` |
| Thorbis Design sync source | `C:/Dev/thorbis-design/src/styles/tokens.generated.css` (SHA-256 `5C30FC40C969A2A32BB26373F2A59C413E3AE8C122F2550DD64024A2C4176A66`, `exact_match`) |
| Workspace isolation | `blood/` only (+ disposable screenshots in `target/blood-verify/`); zero edits to connected `crates/media-*` copies |

> **Pre-alpha & security note:** Blood `v0.0.28` is pre-alpha with no backward-compatibility guarantee before `1.0`. Its built-in crypto/TLS stack is unaudited; this implementation deliberately avoids Blood's `http`, `tls`, `tls.io`, `crypto.awslc`, and `tls.awslc` packages.

## Workspace Layout (`blood/workspace.blood`)

All **10** members share the `blood/` workspace root:
- Libraries: `bloodshot-core` (`caps: []`), `producer-core`, `obs-bridge`, `producer-studio` (shared UI/state library with no `entry` so program roots may grant `std.sys.Host` safely).
- Program roots (5 native executables built with `--release`): `producer-app`, `producer-live-app`, `producer-studio-app`, `producer-edit-app`, `producer-mcp`.
- Smoke probe: `windows-spike`.

Built executables (`*.exe`) are ignored via [blood/.gitignore](.gitignore).

| Binary | Entry Point | Exact Size (bytes) | Role |
|---|---|---:|---|
| `blood/producer-blood.exe` | `producer_app.main` | **3,984,896** (3.80 MiB) | Unified Launcher + Live + Studio + Edit desktop app (D3D12 + DirectWrite + DirectComposition) |
| `blood/producer-live.exe` | `producer_live_app.main` | **3,980,800** (3.80 MiB) | Standalone Producer Live window (`--app live` default) |
| `blood/producer-studio.exe` | `producer_studio_app.main` | **3,972,096** (3.79 MiB) | Standalone Producer Studio window (`--app studio` default) |
| `blood/producer-edit.exe` | `producer_edit_app.main` | **3,992,576** (3.81 MiB) | Standalone Producer Edit window (`--app edit` default) |
| `blood/producer-mcp-blood.exe` | `producer_mcp.main` | **2,046,976** (1.95 MiB) | Standalone **89-tool** MCP (`2026-07-28` / `2025-11-25`) stdio server |

## Completed Modules

### 1. `blood/bloodshot-core/` — 12/12 Pure Engines (`caps: []`)
`rhythm.blood`, `ease.blood`, `verify.blood`, `cube.blood`, `cinema.blood` (6 film stocks + AgX), `landmarks.blood`, `sheet.blood`, `track.blood`, `audio_qa.blood`, `viseme.blood` (12-viseme Preston-Blair / Aardman lip-sync), `picture_qa.blood` (WCAG 2.3.1 flash + flicker pop), and `loudness.blood` (BS.1770-4 gated LUFS + 4× polyphase FIR true peak + mastering).

### 2. `blood/producer-core/` — Portable `.producer` Format & Shared Core
- `sha256.blood` — pure SHA-256 content-addressing helper (avoids unaudited Blood crypto packages).
- `project.blood` — portable `.producer` package format (`project.json`, `graph.json`, `assets.json`, `timeline.json`, `history/rev-N.json`), atomic temp+rename commits, undo/redo, live-take registration without manual export, Studio scene linking, and downstream `stale_render` invalidation preserving editorial clip timings and original media SHA-256.
- `screenplay.blood` — deterministic Fountain / brief compiler into typed `scene`, `shot`, `character`, `dialogue`, and `lighting` nodes + continuity ledger audit (`WARDROBE_JUMP`, `TIME_OF_DAY_DRIFT`, `AXIS_180_VIOLATION`, `PROP_MISSING`).
- `scheduler.blood` — priority-ordered render queue (`PRIO_LIVE_CAPTURE`..`PRIO_AI_GENERATION`), selective rerendering (skips clean shots), and `failed` → `retry` (`queued`) → `cancelled` / `completed` lifecycle.
- `intelligence.blood` — shared 16-role Producer Intelligence 10-step planner/executor supporting `dry_run`, honest capability limitations (zero fabricated paid cloud AI claims), editable `.producer` entities, and atomic undo.

### 3. `blood/obs-bridge/` — OBS 33.0.3 Probe, Hardware Discovery, FFmpeg 9.1 & Blender 5.2 Bridges
- `obs_probe.c` / `obs.blood` — read-only dynamic loader resolving 24 OBS 33.0.3 symbols; confirmed `obs_initialized() == false`.
- `hardware.blood` / `store.blood` / `tooling.blood` / `scopes.blood` — bounded local probes, GPU/VRAM/WSL2/license warnings, and shared studio store.
- `ffmpeg_bridge.blood` — validated subprocess wrapper (Win32 JobObject containment, shell metacharacter rejection, separate `escape_ffmpeg_concat_path` preserving Windows drive colons and `escape_ffmpeg_filter_path` for `lut3d`) supporting `probe_media`, synthetic green-screen take generation, `chromakey` + `despill` + contact shadow + `.cube` LUT compositing, proxy/thumbnail generation, PNG sequence encoding, and multi-segment `.mp4` concat export.
- `blender_bridge.blood` — parameterized headless Blender 5.2.1 LTS Cycles CPU bridge (zero arbitrary code execution) generating real `.blend`, OpenUSD `.usda`, `plate.png` virtual environments (`ancient_mountain_fortress`, `coastal_lighthouse`, `studio_cyclorama`), and articulated digital character PNG sequences driven by Bloodshot 12-viseme keyframes.

### 4. `blood/producer-mcp/` (`1.0.0`) — 89-Tool MCP Server
- Protocol `2026-07-28` / `2025-11-25` stdio JSON-RPC 2.0 (including batching, `logging/setLevel`, `completion/complete`, 9 resources, 6 resource URI templates, 10 prompts).
- Strict schemas (`additionalProperties: false`, `title`, `annotations`, `outputSchema` on v1.0.0 and core tools, guided error recovery codes).
- Adds **17 core tools** in `tools_core.blood` (`project_*`, `screenplay_compile`, `continuity_audit`, `studio_composite_greenscreen`, `studio_render_blender_scene`, `studio_retarget_character`, `edit_timeline_op`, `edit_export_sequence`, `render_queue_*`, `intelligence_plan_and_execute`), bringing total tools from 72 → **89**.

### 5. `blood/producer-studio/` — Thorbis Design System UI (Launcher, Live, Studio, Edit, `Ctrl+K`)
- Token sync pinned in [design/thorbis-tokens.json](design/thorbis-tokens.json) and enforced by [design/verify_thorbis_sync.py](design/verify_thorbis_sync.py) (dark `#0A0A0A`/`#171717`/`#F7F4EE`/`#507CF0`, obsidian `#000000`/`#121212`, light `#F7F4EE`/`#FDFCFA`/`#2B251F`/`#325FD0`, quiet place marks, `232pt` sidebar, `320pt` inspector, `44pt` location bar, `36pt` view bar, sentence-case chrome, zero forbidden legacy Framer hexes, floating `14px` sheet, `inset_text_field_focused` electric-blue ring, zero blue row washes in nav rails or settings nav).
- Typography & primitives (`theme.blood`): `ui.FACE_MEDIUM` (500 weight) for headings/rows/chrome/commits, `ui.FACE_TABULAR_MONO` for numbers/timecodes/shortcuts, ink bevel-lift `commit_btn_style`, `floating_sheet_style` (`radius: 14.0`), `circle_icon_btn_style`, calm `status_word`, electric-blue toggle track, neutral `selected` fill for active rows.
- True inverted-L shell (`main.blood` + `chrome.blood`): full-height `232pt` sidebar on canvas with quiet place marks (`Launcher`/`Live`/`Studio`/`Edit`), contextual middle rail, and pinned footer (`Settings` hidden inside Settings + circular Theme toggle); quiet `44pt` breadcrumb Location Bar with zero bottom divider and Live-only transport buttons; floating `14px` sheet holding the `36pt` View Bar flush with the `320pt` `Agent | Inspector` header; quiet `24pt` statusbar; clean `390px` mobile nav.
- `views_palette.blood`: `Ctrl+K` palette matching Thorbis `tw-d-cmd.png` / `tw-l-cmd.png` (translucent mix scrim — never blurred, `2px` electric-blue input focus ring, grouped rows, right-aligned mono shortcuts, instant zero-animation toggle).
- `views_launcher.blood`: calm `32px` editorial heading (*"What are we creating?"*), single ink commit brief composer, 3 clean app cards, `Harbor Signal` record strip, and all 12 intent templates across desktop and mobile.
- Workbench polish (`views_agent_inspector.blood`, `views_creative.blood`, `views_live_scopes.blood`, `views_workflows.blood`, `views_scene_editor.blood`, `views_hubs_settings.blood`): neutral F-pattern clip rows, `390px` timeline ruler clipping resolved (full `00:00  00:06  00:12  00:20` visible), crisp `#4A433B` Light-mode `Captions` clip bar/dot, `status_word` badges, `1px` Program Monitor rim, `< Back to studio` row in Settings.

## Verified Results (this build)

| Check | Result |
|---|---|
| `blood check --all-errors` | `ok: check` (exit 0) |
| `blood test --show-output` | **46/46 passed**, 0 failed, 0 skipped, 0 refused |
| `python -B blood/design/verify_thorbis_sync.py` | **PASS** (`source_status: "exact_match"`) |
| `python -B blood/verify_parity.py` | **8/8 match** |
| `python -B blood/verify_blood_slice.py` | **121/121** stdio E2E checks (89 tools, 10 `mcp_eval.xml` QAs, 16 core E2E checks) |
| `python -B blood/verify_acceptance.py` | **6/6 suites passed**: cross-app graph & selective rerender (`queued: 1`, `skipped_clean: 1`), real Blender 5.2 fortress plate (`640×360`, `.blend` 122,530 B, `.usda` 299,003 B) + FFmpeg green-screen/LUT composite + multi-segment concat `.mp4` (108,440 B, `3.96s`), real viseme digital character (12 keys, `.blend` 114,312 B, `.mp4` 9,724 B, `1.0s`), 10-step AI plan/execute/undo (`limitations: 4`, `rev 1 → 3 → 1`, `nodes_delta: 7`), **12 headless D3D12 PNGs** visually inspected (`launcher-{dark,light,obsidian}-1440`, `live-dark-1440`, `studio-{dark,light}-1440`, `edit-{dark,light}-1440`, `edit-dark-390`, `palette-{dark,light}-1440`, `settings-dark-1440`), reliability/corrupt JSON/missing asset/job lifecycle/OBS safety (`obs_initialized: false`) |
| Final polish re-render GPU submit telemetry | `settings-dark-1440.png`: `724 us` (`1440×900@2x`); `edit-light-1440.png`: `761 us` (`1440×900@2x`) |
| Rust `cargo check --workspace --tests --examples` | **PASS** (`17.83s`) |
| Rust `cargo test --locked -p producer-mcp` | **25 passed**, 0 failed, 1 ignored (`12` unit + `1` golden + `12` rpc) |
| Rust `cargo test --locked -p studio-app --lib -- tooling security` | **16 passed**, 0 failed |
| `python scripts/build_release.py` | **PASS**: Clean `target/release/producer.exe` (`39,137,280` B) and `target/release/producer-mcp.exe` (`6,469,120` B) with zero personal paths |
| `python -B -E -m unittest discover -s research -v` | **25/25 OK** |
| `python -B -I -m unittest discover -s research/release -v` | **10/10 OK** |
| `python -B scripts/verify_tooling_ui.py` (release `producer.exe`) | Timed out (`20s`) waiting for `.tm-panel` to become visible after clicking `#toolingMarker` in `--serve-ui` browser read-only preview (open item in merged `studio-ui/`) |
| `node research/verify-evidence.mjs` | Failed strictly due to Windows `core.autocrlf=true` expanding 18 LF bytes to CRLF on `research/protocol.json` (`1422` vs `1404`; record untouched) |

## Honest Remaining Gaps
1. **Live OBS capture/encoding session:** `obs-bridge` remains read-only (`obs_initialized() == false`), and OBS scene/recording MCP tools stay explicitly labeled `"session_mode": "mock"`. Production live capture/encoding remains in Rust (`crates/libobs-sys`, `crates/obs-bridge`).
2. **External AI/3D installer & local generative inference:** ComfyUI, TRELLIS Studio/2, Hunyuan3D 2.1 downloads/installs remain in Rust (`crates/studio-app/src/tooling.rs`). `blood/` never runs paid cloud APIs or external installers.
3. **Connected standalone media tools:** The 21 connected executables listed in `crates/CONNECTED.md` remain Rust binaries.
4. **Known heuristic / verification items:**
   - `producer_core.project.looks_like_secret` uses substring matching (`"sk_"`, `"sk-"`), which can flag benign underscore identifiers such as `"dusk_fill"`.
   - `scripts/verify_tooling_ui.py` timed out waiting for `.tm-panel` to become visible after clicking `#toolingMarker` in `--serve-ui` browser read-only preview (merged Rust `studio-ui/` harness; not modified in this UI pass).
   - `node research/verify-evidence.mjs` reports `1422 !== 1404` on `research/protocol.json` strictly from Windows `core.autocrlf=true` CRLF expansion.
5. **Interactive live-window soak:** Automated UI checks exercise headless `ui.Scene` stepping and D3D12 `--headless-render` PNGs; prolonged interactive pointer/IME/screen-reader testing on a visible live window is pending.
6. **Pre-alpha compiler/crypto status:** Blood `v0.0.28` is pre-alpha; built-in crypto/TLS packages remain deliberately unused.

## Run & Verification Commands

```powershell
.\blood\producer-blood.exe
.\blood\producer-live.exe
.\blood\producer-studio.exe
.\blood\producer-edit.exe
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
```
