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

## Verification & Claim Discipline

Hardware environment: Windows desktop (`AMD Radeon RX 7900 XTX` + `NVIDIA GeForce RTX 3080`), `OBS 33.0.3`, `Blender 5.2.1 LTS`, `FFmpeg 9.1` / `FFprobe 9.1`, `Python 3.12.10`.
Per `AGENTS.md`, raw quantitative receipts (timings, frame counts, byte sizes, handle deltas, and `ffprobe` outputs) are produced on stdout per run by the local verifier scripts rather than pinned as unarchived historical measurements in documentation.

Key invariants verified locally on this branch (`t3/merge-cleanup-rebuild-producer`):
- **Experimental Blood safety:** Non-overwriting recording paths (`allow_overwrite: false`, preflight existence check, collision-free allocator), OBS stop-timeout ownership retention (retaining active state for retry unless finalization is confirmed or teardown is forced), mode-aware MCP manifests (`mock` vs `--live-obs` `live`) with dynamically derived `89`-tool count, `rtmp-services` excluded, `win-capture` isolated in per-process `%TEMP%/producer-blood-obs-<pid>` (verified absent on exit), passive `obs_probe_runtime` read-only (`obs_initialized: false`), and Windows DPAPI credential vault (`crypt32.dll`, zero plaintext bytes on disk).
- **Shipped Rust/Tauri tooling safety:** Receipt + usable `.venv` verification for isolated Python installs with repair flow, external-repo (`external_env`) exclusion from bulk `update_all` with individual confirmation modal, local-only startup status check (upstream WinGet/GitHub/npm checks require explicit user click), and Windows `.cmd`/`.bat` executable discovery.
- **Verification commands:**
  - `python -B blood/design/verify_thorbis_sync.py` (`exact_match`, pinned SHA-256 `5C30FC40C969A2A32BB26373F2A59C413E3AE8C122F2550DD64024A2C4176A66`)
  - `blood check --all-errors` and `blood test --show-output` (run inside `blood/`)
  - `python -B blood/verify_parity.py` (`9/9` checks: 8 core engines + Rust/Blood 16-tool `tooling_catalog_parity`)
  - `python -B blood/verify_blood_slice.py` (`121/121` checks, 89 tools, 10 `mcp_eval.xml` QAs)
  - `python -B blood/verify_acceptance.py` (`6/6` suites, 26 headless D3D12 PNGs, `obs_initialized: false`)
  - `python -B blood/verify_obs_live.py` (overwrite refusal, 2-session restart non-overwrite check, live manifest, per-process temp dir cleanup, live OBS + 2-dest offline RTMP loopback + Instant Replay + MCP `--live-obs`)
  - `python -B blood/verify_live_window.py` (`4/4` live Win32 rooms)
  - `cargo check --workspace --tests`, `cargo test --locked -p producer-mcp`, `cargo test --locked -p studio-app --lib -- --test-threads=1 tooling security`, `python -B scripts/verify_tooling_ui.py`
  - `python -B -E -m unittest discover -s research -v` and `python -B -I -m unittest discover -s research/release -v`
  - Known Windows CRLF note: `node research/verify-evidence.mjs` reports a CRLF byte-length mismatch on untouched `research/protocol.json` due to `core.autocrlf=true`; the committed research record file was not altered.

## Open Gaps Before Any Product Promotion

1. Visual dot-masking during active text entry in Blood `ui.TextField` (masked at rest with `"••••••••••••••••"` and explicit `"Enter key"` / `"Lock & hide"` / `"Save to Vault"` / `"Clear"` flow), live external WHIP WebRTC ingest testing (`whip_output` / `whip_custom` are loaded and `whip_registered: true` is verified offline), and host OBS Virtual Camera driver registration check remain open. Hardware AMF/NVENC probing (`h264_texture_amf`), WASAPI/DirectShow/Windows Display Capture routing (`obs_volmeter` + `obs_source_set_volume`), simultaneous 2-destination verified (4-slot capable) offline custom RTMP loopback streaming (`producer_rtmp_custom`, zero `rtmp-services.dll`), Instant Replay Buffer (`replay_buffer`), Windows DPAPI OS credential vault (`crypt32.dll`, zero plaintext bytes on disk), and opt-in MCP `--live-obs` are all verified via `blood/verify_obs_live.py` (`rtmp-services` excluded; opt-in `win-capture` isolated in `%TEMP%/producer-blood-obs-<pid>`, removed on teardown, `rtmp_services_dir_absent: true`, `win_capture_dir_absent: true`); passive `obs_probe_runtime` stays `obs_initialized: false` and default MCP stays `"session_mode": "mock"`.
2. Full per-widget UIA automation tree beyond the Win32 MSAA root (`AccessibleObjectFromWindow`) and prolonged human pointer/IME/screen-reader testing.
3. Rust-hosted tooling/model manager parity, Blood `v0.0.28` pre-alpha maturity (remains **Experimental**, branch not pushed to `main`), and explicit engineering/release approval before promoting any Blood component.
