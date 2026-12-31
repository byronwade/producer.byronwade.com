# Producer — Blood Implementation & Migration Assessment

**Maturity label:** **Experimental** (Blood `v0.0.28`, contained entirely under `blood/`).
The shipped/active Rust + WebView2 Producer desktop application (`Cargo.toml`, `Cargo.lock`, `crates/`, `studio-ui/`, and the 52 pre-existing uncommitted files) remains completely untouched.

## Toolchain & Verification Environment

| Item | Verified Value |
|---|---|
| Language / compiler | `blood 0.0.28 (#905363dd, store vintage #b6a0044a)` |
| Archive | `blood-0.0.28-windows-x86_64.zip` |
| Archive SHA-256 | `096ab95093b94792736121437f43f5eed7a240d14030196c126db79dd1f6aa0b` (verified exact match) |
| Install location | `C:\Users\bcw19\.blood` (`bin\blood.exe`, `bin\bdev.exe`, `share\blood\`) |
| Native C / linker toolchain | `clang version 22.1.8`, `lld-link`, `llvm-ar` |
| Host hardware detected live | `NVIDIA GeForce RTX 3080` (`10,240 MiB` VRAM), `OBS 33.0.3`, `Blender 5.2.1 LTS`, `FFmpeg 9.1`, `Python 3.12.10` |
| Workspace isolation | `blood/` only (+ disposable screenshots in `target/blood-verify/`); zero edits to `Cargo.toml`, `Cargo.lock`, `crates/`, or `studio-ui/` |

> **Pre-alpha & security note:** Blood `v0.0.28` is pre-alpha with no backward-compatibility guarantee before `1.0`. Its built-in crypto/TLS stack is unaudited; this implementation deliberately avoids Blood's `http`, `tls`, and `tls.io` packages.

## Workspace Layout (`blood/workspace.blood`)

All 5 members share the `blood/` workspace root (Blood requires `.Path` dependencies such as `bloodshot_core` and `obs_bridge` to be declared in a common-ancestor `workspace.blood`). External UI dependencies (`ui`, `ui.app`, `motion`, `ui.tokens`) are declared only on `producer-studio` and pinned via `blood/package.lock`. Built executables (`*.exe`) are ignored via [blood/.gitignore](.gitignore).

Total Blood implementation: **9,058 lines across 34 code files** (`.blood`, `.c`, `.py`), producing two standalone native Windows binaries with zero external DLLs and zero WebView2 dependency:

| Binary | Size | Role |
|---|---:|---|
| `blood/producer-mcp-blood.exe` | **943,104 bytes** (921 KiB) | Standalone 27-tool MCP `2025-11-25` stdio server |
| `blood/producer-blood.exe` | **2,334,720 bytes** (2.23 MiB) | Native Windows Direct3D 12 + DirectWrite + DirectComposition + UIA desktop app |

## Completed Waves & Module Inventory

### 1. `blood/bloodshot-core/` — 12/12 Engines (100% Module Coverage)
Pure capability-free (`caps: []`) Blood implementations matching `crates/bloodshot-core/src/`:
- `rhythm.blood` (135 lines) — `BeatGrid` tempo/frame timing
- `ease.blood` (421 lines) — Analytic easing curves, Bezier solver, `anticipate_and_snap`, 11 `SpringSpec` presets
- `verify.blood` (276 lines) — WCAG 2.1 contrast ratio & CPU `lint_motion` kinematics checker
- `cube.blood` (351 lines) — Bounded `.cube` 1D/3D LUT parser & trilinear/tetrahedral sampler
- `cinema.blood` (380 lines) — 6 film stocks (`kodak_5219`, `kodak_5247`, `kodak_2383_warm`, `kodak_2383_cool`, `super16`, `agx_digital`), Blender 5.2 OCIO `AgX Base Rec.1886`, subtractive dye, print chemistry, `.cube` generator
- `landmarks.blood` (215 lines) — Audio silence boundary, peak, and beat onset extractor
- `sheet.blood` (233 lines) — Labeled RGB24 contact-sheet compositor with 5×7 bitmap font + `encode_ppm_p6`
- `track.blood` (350 lines) — Coarse-to-fine 2D ROI zero-mean NCC tracker with parabolic sub-pixel refinement
- `audio_qa.blood` (505 lines) — DC offset, click discontinuity, L/R correlation, `<120 Hz` side energy, SOF/EOF chop, HF noise-floor step
- `viseme.blood` (656 lines) — 12-viseme Preston-Blair / Aardman lip-sync, blinks, and Studio face keyframes
- `picture_qa.blood` (829 lines) — Streaming WCAG 2.3.1 photosensitivity flash scanner & 3-frame flicker pop detector
- `loudness.blood` (772 lines) — ITU-R BS.1770-4 gated LUFS, LRA, 4× polyphase FIR true peak, lookahead limiter, mastering, lookahead voice ducking

Verified: `27/27` Blood unit tests + `8/8` cross-language parity checks via [verify_parity.py](verify_parity.py).

### 2. `blood/obs-bridge/` — Real OBS 33.0.3 Probe, Hardware Discovery & Shared Disk Store
- [obs_probe.c](obs-bridge/obs_probe.c) (155 lines) & [obs.blood](obs-bridge/obs.blood) (144 lines): Read-only `AddDllDirectory` + `LoadLibraryExW(LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS)` + `GetProcAddress` + `FreeLibrary` across 24 core OBS 33 symbols. Never invokes `obs_startup` / `obs_shutdown`. Uses `bool` C ABI return typedef for `obs_initialized()`. Confirmed live: **OBS `33.0.3`, `24/24` symbols resolved, `obs_initialized() == false`**.
- [hardware.blood](obs-bridge/hardware.blood) (252 lines): Bounded read-only probes (`nvidia-smi`, Blender 5.2/5.0, `ffmpeg`, `python`, `wsl --status`, OBS) + 8-tool Core & Local Cinematic 3D Studio readiness matrix (zero paid APIs, Hunyuan3D territorial commercial-license warning).
- [store.blood](obs-bridge/store.blood) (586 lines): Single canonical schema shared by `producer_mcp` and `producer_studio` — 4 built-in workflows (defaulting to the 8-stage `Local Cinematic 3D Studio`), secret/path guards, unified Film Desk (`film_doc.json`) with optimistic `expected_version` concurrency, atomic temp+rename disk writes (`PRODUCER_BLOOD_STATE_DIR` or `%LOCALAPPDATA%\ProducerBlood`), and real `.cube` LUT + P6 `.ppm` contact-sheet exporters.

### 3. `blood/producer-mcp/` (`0.2.0`) — 27-Tool AI-Native MCP Server
- Protocol `2025-11-25`, bounded 1 MB stdio JSON-RPC loop, `title` + `annotations` + `additionalProperties: false` on all **27 tools**, **4 resources** (`producer://workflows`, `producer://film/document`, `producer://bloodshot/film-stocks`, `producer://hardware/report`), and **3 prompts** (`direct_film_from_brief`, `review_3d_character`, `master_audio_and_picture_qa`).
- Tool groups: OBS & Hardware (`8`: real `obs_probe_runtime`, real `studio_hardware_report`, plus `6` clearly labeled `"session_mode": "mock"` scene/recording tools), AI Workflows (`6`), Unified Film Desk (`3`), and Bloodshot Core media/QA/export suite (`10`).
- Verified by [verify_blood_slice.py](verify_blood_slice.py): **41/41** stdio assertions including subprocess restart disk persistence, secret rejection, optimistic version conflict, undo, real OBS `33.0.3` (`24/24`), live `NVIDIA GeForce RTX 3080` (`10,240 MiB`), and real `.cube` + `.ppm` files written on disk.

### 4. `blood/producer-studio/` — Native Windows Direct3D 12 + DirectWrite Desktop App
- Zero-external-DLL Windows native backend (`d3d12`, `dxgi`, `dwrite`, `dcomp`, `dwmapi`, `imm32`, `ole32`, `oleaut32`, `dxguid`, `user32`, `gdi32`).
- 5 rooms styled in a restrained Dark/Light palette (`ui.tokens`, `1 px` hairlines, Blood-coral accent, `tabular_digits` telemetry):
  - **Director Home:** Centered command composer executing real local studio actions (add scene, export Kodak 5219 LUT, run Audio + Picture QA, export contact sheet, probe OBS/GPU), 4-studio launcher cards, live readiness strip, activity log.
  - **Film Desk:** Single unified `film_doc.json` powering `Script`, `Storyboard`, and `Shots` views, inline `ui.TextField` editing, dirty tracking, save/undo, add/2-step delete scene, live 12-viseme lip-sync sequence, and `.ppm` contact sheet export.
  - **AI Workflows:** Master-detail editor over 4 workflows (defaulting to 8-stage `Local Cinematic 3D Studio`), stage enable switch, live secret/path validation banner, save/undo, and real GPU/WSL2/license audit.
  - **Color, Motion & QA Lab:** Full-width GPU `v.canvas` RGB-separated AgX tone curves + 12-swatch photochemical ramp, GPU easing curve visualizer (`snap`, `smooth`, `silk`, `bounce`, `elastic`, `anticipate_and_snap`), BeatGrid BPM controls, live WCAG 2.1 contrast, BS.1770-4 Audio QA, WCAG 2.3.1 Flash/Flicker Picture QA, and `17³` `.cube` LUT export.
  - **System, OBS & MCP:** Real OBS `33.0.3` dynamic loader card, 8-tool Core & 3D Studio readiness matrix, 27-tool MCP status card, hardware re-probe, disk reload, and Reduced Motion toggle.
- Keyboard shortcuts: `Ctrl+1..5` rooms, `Ctrl+T` theme, `Ctrl+S` save, `Ctrl+Z` undo, `Ctrl+R` reload disk.
- Responsive collapse: slim sidebar on desktop, centered compact top tab bar at `< 720 px` (`420×760` verified).

### 5. Real D3D12 Headless Render Verification (`target/blood-verify/`)
Rendered with `producer-blood.exe --headless-render <png> --frames 2` on Windows D3D12 + DirectWrite R8 glyph atlas and inspected visually:
- `home-dark-1440.png` (`1440×900@2x`) — `1,463 us` GPU submit
- `home-light-1440.png` (`1440×900@2x`) — `774 us` GPU submit
- `film-dark-1440.png` (`1440×900@2x`) — `1,148 us` GPU submit
- `workflows-dark-1440.png` (`1440×900@2x`) — `625 us` GPU submit
- `lab-dark-1440.png` (`1440×900@2x`, 133 vector GPU strokes) — `722 us` GPU submit
- `system-dark-1440.png` (`1440×900@2x`) — `910 us` GPU submit
- `home-dark-420.png` (`420×760@2x`) — `918 us` GPU submit

### 6. `blood/windows-spike/`
Preserved Win32 `LoadLibraryW` / `GetProcAddress` / `FreeLibrary` smoke probe (`1` test + runnable `windows_spike.main`).

## Honest Remaining Gaps vs Shipped Rust + WebView2 App
1. **Live OBS capture/encoding session:** `obs-bridge` proves read-only `obs.dll` loading and `24/24` symbol resolution (`obs_initialized() == false`), while scene/recording MCP tools remain explicitly labeled `"session_mode": "mock"`. Full live capture, audio mixing, encoders, and crash recovery stay in Rust (`crates/libobs-sys`, `crates/obs-bridge`).
2. **External AI/3D execution & installer manager:** ComfyUI, TRELLIS Studio, TRELLIS.2, Hunyuan3D 2.1, Blender job execution, and click-to-install/update remain in the Rust desktop app (`crates/studio-app/src/tooling.rs`); `blood/` only probes readiness and never downloads or runs installers or paid APIs.
3. **Standalone connected media tools:** The 21 connected executables (`crates/CONNECTED.md`: 20 `media-*` tools + `bloodshot-qa`) remain Rust binaries invoked out-of-process.
4. **Interactive desktop input/IME/UIA soak:** Automated verification covers headless `ui.Scene` interactions and D3D12 `--headless-render` PNG output; prolonged interactive pointer/IME/screen-reader testing on a visible live window has not been executed yet.
5. **Pre-alpha language/crypto status:** Blood `v0.0.28` is pre-alpha with unaudited crypto/TLS (deliberately unused).

## Run & Verification Commands

Launch the native Blood desktop app or MCP server:
```powershell
.\blood\producer-blood.exe
.\blood\producer-blood.exe --room lab --theme dark --width 1440 --height 900
.\blood\producer-mcp-blood.exe
```

Verify the full Blood workspace and parity suites:
```powershell
$blood = Join-Path $env:USERPROFILE '.blood\bin\blood.exe'
Push-Location blood
& $blood check --all-errors
& $blood test --show-output
& $blood run windows_spike.main
Pop-Location

python -B blood/verify_blood_slice.py
python -B blood/verify_parity.py
git diff --stat Cargo.toml Cargo.lock
git check-ignore -v blood/producer-mcp-blood.exe blood/producer-blood.exe
```
