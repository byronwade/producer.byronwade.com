# Frontier 06: Interchange, HDR color science (ACES 2.0 / OCIO 2.5), and 3D pipelines

**Maturity:** Design

Domain monograph supporting the [2026 recursive technology frontier synthesis](../recursive-technology-frontier-2026.md).
Subordinate to [README.md](../../../README.md), [Animation.md](../../Animation.md),
[Movie-editor.md](../../Movie-editor.md), and [crates/CONNECTED.md](../../../crates/CONNECTED.md).
Labels: **[local]**, **[literature]**, **[external]**, **[modeled]**.

## 1. Fragmented color science, interchange split, and 3D limits

### A. Four contradictory color pipelines **[local]**

| Subsystem | White level / matrix / transfer | Defect / divergence | Exact source **[local]** |
| --- | --- | --- | --- |
| Live OBS (`obs-bridge`) | `obs_set_video_levels(300., 1000.)`, preview SDR `BGRA 709 full` | Hardcoded 300-nit SDR white (not BT.2408 `203` nit); direct YUV preview hardcodes BT.709 limited matrix | `native.rs:495`, `native_features.rs:250`, `preview_server.rs:1270-1273`, `libobs-sys/src/video.rs:174-262` |
| Movie export (`studio_movie.py`) | `pin=bt2020`, `npl=100`, `tonemap=hable` -> BT.709 SDR | Always strips HDR (`"HDR export is not available"`); skips `colr`/HDR container tags; `find_hdr()` blind to mislabeled BT.709 clips; `colorkey` truncates to 8-bit; EXR applies fake `pow(c,2.4)` on 10-bit int | `scripts/studio_movie.py:485-491,792-814,1036,1187-1194,1224-1235,1364` |
| Delivery (`media-deliver`) | `npl=203`, `tonemap=mobius` | Conflicts with `studio_movie.py` (`100` nit Hable) — exported masters shift brightness/chroma across tools | `crates/media-deliver/src/deliver.rs:129` |
| Mastering (`media-master`) & grading (`media-color`) | `media-master`: 16-bit/f32 linear-light, BT.2408 `203` nit, MaxCLL/MaxFALL; `media-color`: OKLab 5-slider + `.cube` LUT | `media-master` is CPU-only; `media-color` refuses HDR (`sample.rs:58`); `studio_movie.py:572-598` has no per-clip `.cube` LUT input | `crates/media-master/src/color.rs:200`, `crates/media-color/src/sample.rs:58`, `shot.rs:151` |

### B. Duplicate timeline interchange **[local]**

- `crates/studio-app/src/movie.rs:1066` routes `read`/`write` interchange through Python
  `scripts/studio_movie_exchange.py` (which writes SRT/VTT/XML/FCPXML non-atomically at lines
  `658,664`).
- Meanwhile, experimental `crates/media-interchange` (**3,731 src LOC, 100% pure Rust, zero
  FFmpeg/Python deps**) already implements exact `i128` rational `Time`/`Rate`, SMPTE DF/NDF
  timecode, bidirectional **OTIO, CMX 3600 EDL, FCP7 XML, FCPXML**, path relinking, and a
  lossless/lossy conversion ledger (`src/time.rs`, `otio.rs`, `edl.rs`, `fcp7.rs`, `fcpxml.rs`),
  refusing AAF explicitly (`src/lib.rs:48`). It is unused because it emits its own JSON schema
  instead of `producer.movie/1`.

### C. 3D animation, GLB set editor, and Codefilm limits **[local]**

- **Full-copy GLB versioning blowup:** `docs/Animation.md` documents a `256`-version / `512 MB`
  cap where each edit saves a full GLB copy — a `100 MB` asset exhausts history after `~4` edits,
  and unused sets are never garbage-collected. Native GLB reader excludes Draco, `meshopt`,
  skinning, sparse accessors, and PBR maps beyond base-color.
- **8-bit Blender intermediate frames:** `creative/render.rs:429-453` and
  `scripts/studio_blender.py:78-103` write 8-bit RGBA PNG frames (optional EXR passes only),
  preventing wide-gamut/HDR grading from Blender 5.x Cycles/EEVEE renders. Takes are capped at
  `1–15 s` / `1.3B px` (`docs/Animation.md`).
- **External Chrome/Edge requirement in `media-codefilm`:** `crates/media-codefilm/src/browser.rs:19-118`
  requires external Edge/Chrome + loopback HTTP to render `studio-ui/codefilm/*` Three.js
  compositions (plus compile-time `include_bytes!`).

## 2. Primary-source frontier evaluation

| Standard / Tool | Primary source & license | Architectural advance for Producer |
| --- | --- | --- |
| **OpenColorIO 2.5 + ACES 2.0** | ASWF OpenColorIO 2.5 (CY2026 VFX Reference Platform), built-in shader-based ACES 2.0 Studio/CG Output Transforms + Vulkan GPU renderer **[external]/[literature]** | Replaces fragmented `100`-nit Hable / `203`-nit Mobius / `300`-nit OBS hardcoding with one mathematically consistent scene-referred color pipeline (ACEScg / Linear Rec.2020) and exact shader-based SDR/HDR10/HLG/P3 views — no bulky discrete 3D LUTs required. |
| **ITU-R BT.2408 (203-nit ref white)** | ITU-R BT.2408 + CTA-861.3 MaxCLL/MaxFALL **[literature]** | Unifies SDR/HDR reference white at `203 cd/m²` across `obs-bridge`, `studio_movie`, `media-color`, `media-deliver`, and `media-master`, fixing brightness jumps when round-tripping. |
| **Pure-Rust `media-interchange` (OTIO 0.18.x parity)** | Local `crates/media-interchange` + OpenTimelineIO 0.18.x schema (color primitives, effect enable flags) **[local]/[external]** | Promotes Producer's own exact `i128` rational pure-Rust crate to replace `studio_movie_exchange.py` — **zero C++/Python linkage**, zero float rounding, and explicit lossless/lossy diff receipts (compare `otio-rs` which is `Apache-2.0`-only wrapping C++). |
| **Content-addressed GLB chunks + `EXT_meshopt_compression`** | Khronos glTF 2.0 `EXT_meshopt_compression` + BLAKE3 deduplication **[external]** | Stores unchanged mesh/texture bufferViews once across GLB revisions: a material/transform/keyframe edit stores `~KB` of JSON deltas instead of duplicating `100 MB` binaries, unlocking deep undo (256+ revisions) + ref-counted GC. |
| **16-bit half-float EXR + OpenUSD `.usda` bridge** | OpenEXR / OpenUSD (`media-camera/src/export.rs` already writes `.usda` **[local]**) | Feeds Blender 5.x linear half-float frames straight into `media-master`'s 16-bit/f32 pipeline without 8-bit PNG banding, and links `media-camera` SfM solves cleanly into Blender and external DCCs. |

## 3. Modeled GLB versioning savings

Assumptions **[modeled]**: `100 MB` animated GLB (`92 MB` textures/buffers, `8 MB` scene/animation JSON), `20` sequential lighting/transform/keyframe edits.

| Storage model | Disk used (20 edits) | Edits before `512 MB` cap | Unused GC |
| --- | ---: | ---: | --- |
| Current full-copy GLB versioning (`docs/Animation.md`) | `2,000 MB` *(refused at edit 5)* | `4`–`5` | None |
| Content-addressed bufferViews + versioned JSON manifest | `~100 MB + 20 * ~0.2 MB ≈ 104 MB` | `> 256` | Ref-counted mark/sweep |

## 4. Wave-3 adversarial critique & falsifiers

- **Avoid `otio-rs` (`Apache-2.0`-only C++ wrapper) and heavy `openusd` (`Tomorrow` license):**
  Producer already wrote `3,731` LOC of pure-Rust `media-interchange` and a standalone `.usda`
  exporter in `media-camera`. Wrapping C++ OTIO/OpenUSD blows up Windows build complexity
  and license risk with no benefit over native pure-Rust JSON/USDA emitters.
- **Staged HDR rollout:** Full OpenColorIO 2.5 C++ binding adds native build weight; Stage 1
  unifies `ITU-R BT.2408` `203`-nit PQ/HLG pass-through, `colr`/MDCV/CLLI tags, and `.cube`
  LUT support inside `studio_movie`/`media-master` (`media-deliver` HW encoders). Stage 2
  evaluates optional `OCIO 2.5` ACES 2.0 plugin/worker.
- **Falsifier:** Unified HDR color fails acceptance if a round-tripped PQ/HLG reference chart
  loses `colr`/transfer/primaries tags, shows `> 1.0 ΔE2000` shift relative to `media-master`'s
  f32 reference path, or clips diffuse white differently across live preview vs final export.
  `media-interchange` fails replacement if any `producer.movie/1 -> OTIO -> producer.movie/1`
  round-trip loses a single frame on `23.976`/`29.97` DF/NDF timelines.

## 5. Verdicts

| Candidate | Verdict | Target files / crates |
| --- | --- | --- |
| Unify `BT.2408` `203`-nit HDR white, emit `colr`/MDCV/CLLI tags, add per-clip `.cube` LUT support in export | **Adopt** | `studio_movie.py`, `obs-bridge`, `media-color`, `media-master` |
| Replace `studio_movie_exchange.py` with adapter over pure-Rust `media-interchange` (`i128` rational OTIO 0.18.x/FCPXML/EDL) | **Adopt** *(adapter + conformance tests)* | `movie.rs`, `crates/media-interchange` |
| Content-addressed GLB bufferView versioning + ref-counted GC | **Prototype** | `studio-app` GLB set editor |
| Optional `OpenColorIO 2.5` + `ACES 2.0` shader worker + 16-bit half-float EXR Blender path | **Prototype** | `creative/render.rs`, `media-master`, `studio_blender.py` |
| `EXT_meshopt_compression` & `.usda` bridge from `media-camera` to Blender sets | **Prototype** | `studio-app`, `media-camera` |
| `otio-rs` (`Apache-2.0`-only C++ wrapper) or bundled `openusd` C++ runtime | **Reject** | Redundant with pure-Rust `media-interchange` / `.usda` emitter |
| In-process Chromium/CEF inside `media-codefilm` (instead of existing WebView2 / headless Edge) | **Reject** | Massive binary bloat; share existing WebView2 or opt-in Edge |
