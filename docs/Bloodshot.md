# Bloodshot Integration

Producer integrates clean native Rust ports and original media engines inspired by [`anomalyco/bloodshot`](https://github.com/anomalyco/bloodshot) (MIT license, pinned reference commit `e914365c7c15bedd3f9b03055cba5e965ccdf1c1`). No upstream source tree is vendored into git.

## What Is Always On (100% Native Rust — Zero External Toolchain Needed)

| Feature | Implementation | Where Used |
| --- | --- | --- |
| **CinemaGrade AgX film stocks** (6 stocks: `kodak_5219`, `kodak_5247`, `kodak_2383_warm`, `kodak_2383_cool`, `super16`, `agx_digital`) | `crates/bloodshot-core/src/{cinema,cube}.rs`, mirrored in `scripts/studio_movie.py:look_filter` | Color room `#gradeLook`, `studio-ui/color.js`, `studio-ui/movie.js`, `phase7.rs`, `assistant.rs`, `studio_mcp/catalog.rs` |
| **Analytic easing curves, springs, BeatGrid & motion lint** (11 curves/springs: `snap`, `whip`, `glide`, `crisp`, `exit`, `expo_out`, `back_out`, `anticipate`, `spring_settle`, `spring_tactile`, `spring_jelly`) | `crates/bloodshot-core/src/{ease,rhythm,verify}.rs` | `crates/obs-bridge/src/layer_motion.rs`, `studio-app/src/creative/{motion,recipe}.rs`, `studio-ui/layer-motion.js` |
| **Offline broadcast flash & signal QA + BS.1770-4 loudness** (WCAG 2.3.1 general + saturated-red flashes, single-frame flicker pops, DC offset, click spikes, stereo phase correlation, sub-bass side energy, loop seam, SOF/EOF chop, HF noise-floor steps, ITU-R BS.1770-4 gated LUFS, LRA, 4x polyphase FIR true peak) | `crates/bloodshot-core/src/{picture_qa,audio_qa,loudness}.rs`, standalone `crates/bloodshot-qa/` (`bloodshot-qa.exe`) | Registered as `broadcast_qa` in `crates/studio-app/src/tool_jobs/tools.rs`, shipped in `scripts/assemble_preview.py` `TOOLS`, UI in `studio-ui/tool-jobs.js` |
| **Original procedural soundboard cues** (all 12 built-in 48 kHz stereo cues synthesized natively in Rust) | `crates/studio-app/src/soundboard.rs` | `studio-ui/streamer.js` built-in sound picker |
| **Custom `.cube` LUT import** (validated & sampled via `bloodshot_core::cube::CubeLut::parse`, stored under `<artifact_dir>/looks/custom_<slug>-v1.cube`) | `crates/studio-app/src/{phase7,media_picker,movie}.rs`, `scripts/studio_movie.py:look_filter` | Color room `#importLut`, `#customLutGroup`, `studio-ui/color.js`, `studio-ui/movie.js` |
| **Live WCAG 2.1 contrast guard** (matching `bloodshot_core::verify::wcag_contrast_ratio` + one-click legible ink suggestion) | `studio-ui/graphic-style.js` | Overlays (`studio-ui/graphics.js`), caption style presets (`studio-ui/captions.js`), Movie title/caption inspector (`studio-ui/movie.js`) |
| **Pre-record readiness check** (disk space via `storage::free`, visible scene picture, microphone presence/mute with inline fixes) | `crates/studio-app/src/phase7.rs` (`record_preflight`) | `studio-ui/live.js` before starting a recording |
| **2D ROI subject tracking, labeled contact sheets, audio landmarks, top thumbnails, shot color match, procedural motion plates, audio mastering/ducking & 12-viseme lip-sync** | `crates/bloodshot-core/src/{track,sheet,landmarks,cinema,loudness,viseme}.rs`, `crates/studio-app/src/{bloodshot,bloodshot_tools}.rs`, `crates/studio-app/src/creative/recipe.rs` | Tabbed **Bloodshot Studio** panel (`studio-ui/bloodshot.js`), Color room `#matchShotColor`, Command Search, Animation `dialogue` lip-sync recipes |

Note on AgX display-referred grading: `apply_stock_srgb` evaluates the exact AgX delta `agx_ocio_forward(dyed, log_contrast) - agx_ocio_forward(scene, 1.0)` added to display-linear input before print chemistry so in-gamut tones match Blender 5.2 OCIO AgX while saturated Rec.709 camera primaries stay vivid without gamut-clamp desaturation.

## Optional External Bloodshot 3D CLI Bridge

Only the optional GPU demo films (`celadon`, `copper_relay`) and external `project` verbs (`schema`, `validate`, `init`) use an external `bloodshot.exe` binary.

- **Backend:** `crates/studio-app/src/bloodshot.rs` (`studio_bloodshot` Tauri command, main window only, **never** on `control_server.rs`).
- **Binary lookup order:** `PRODUCER_BLOODSHOT_BIN` (legacy fallback: `LOGICCUT_BLOODSHOT_BIN`, absolute file path), `<app_root>/bin/bloodshot.exe`, `<app_root>/bloodshot.exe`, `.cache/bloodshot/target/bloodshot.exe`, then `programs::find("bloodshot")`.
- **On-demand fetch & build on Windows (gitignored `.cache/bloodshot/`):**

```sh
python scripts/setup_bloodshot.py
```

## Attribution & License

- **Bloodshot & Blood (`anomalyco`):** Created and maintained by **Kit Langton** (`@kitlangton`), **Luke Parker** (`@Hona`), **Dax Raad** (`@thdxr`), **Rafał Krzyważnia** (`@ribelo`), **Tony (Gijung) Kim** (`@GijungKim`), **erKam** (`@erkamyaman`), and the **Anomaly** contributors ([`anomalyco/bloodshot`](https://github.com/anomalyco/bloodshot), [`anomalyco/blood`](https://github.com/anomalyco/blood)).
- **AgX Color Transform:** Originated by **Troy James Sobotka**, with OpenColorIO/Blender development by **Eary Chow / Zijun Eary Zhou**.
- Ported algorithms in `crates/bloodshot-core/` remain licensed under the **MIT License** (see [THIRD_PARTY_NOTICES.md](../THIRD_PARTY_NOTICES.md) and [CREDITS.md](../CREDITS.md)).
- `crates/bloodshot-qa/` and existing Producer crates remain **GPL-2.0-or-later**.
- Existing SHA-256-tracked crates (`media-core`, `media-tools`, `media-deliver`, `media-transcript`, `media-captions`) were not modified.
