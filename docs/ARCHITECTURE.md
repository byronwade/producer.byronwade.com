# Creative Intelligence Harness Architecture

This document defines the architecture, repository boundaries, verified capability classification, and dependency-aware roadmap for evolving **Producer** (`producer.byronwade.com`, v`1.1.0-preview.2`, GPL-2.0-or-later) into a unified, conversation-first **Creative Intelligence Harness** for film, animation, illustration, spatial scene editing, and live production.

> **Honesty invariant:** Every capability status below reflects what is verified in this repository as of December 2026. No unverified hardware, external API, benchmark, or standalone experimental crate is claimed as production-shipped.

---

## 1. Repository & Ecosystem Boundaries

The user's creative toolchain spans separate, independent repositories. **Do not merge independent repositories** without an explicit architectural migration plan.

| Repository / Location | Role | License / Stack | Integration Boundary |
| --- | --- | --- | --- |
| `byronwade/producer.byronwade.com` (this repo) | Primary desktop studio app (live capture, timeline editing, 3D/animation, dynamic artifact shell, AI command bar, local MCP) | GPL-2.0-or-later · Rust + Tauri v2 + zero-bundler vanilla HTML/CSS/ES2022 + dynamic `libobs` 33.0.3 | Host application and Creative Intelligence Harness runtime |
| `C:\Users\bcw19\Documents\Codex\logiccut-studio` | Historical v1.0.0 ancestor of Producer (renamed to Producer in commit `fb4d8e0`) | Rust | Read-only historical reference; do not merge |
| `D:\Dev\logiccut-motion` | Narration-led automated explainer engine (v1.67.0, Remotion/Python/Electron/Whisper) | Python + Node/Remotion + Electron | Optional external worker invoked via `PRODUCER_PROCESSING_FOLDER` (`producer_bridge.rs`) or stdio MCP — never embedded into the Rust build |
| `C:\Users\bcw19\agent-tools\logiccut` | Workstation CLI/MCP launcher pointing to the external LogicCut motion working copy | Shell / JSON | External tool launcher |
| `byronwade/dits.byronwade.com` (`C:\Dev\dits`) | Local-first chunked binary version control for cinema/virtual production assets | Separate repo | Future Phase 4/7 media VCS interop via CLI/provenance hooks; kept independent |

---

## 2. Core Product & Architectural Principles

1. **Conversation is the default entry surface.** Producer launches to a calm, centered conversation view (`data-harness-view="chat"`) scoped to an active **Production** and **Workspace**. Opening or creating any creative artifact docks the conversation beside the artifact stage so context stays intact.
2. **Capabilities & artifacts, not tool silos.** Primary sidebar navigation follows a ChatGPT-inspired structure (`New chat`, `Search`, `Activity`, `Productions`, `Library`, `Team`, `Automations`, `Workspaces`, `Recent conversations`, `Connections`, `Settings`). Timeline editing, 3D modeling, illustration, animation, color grading, audio mixing, camera control, compositing, scripting, storyboarding, rendering, live streaming, effects, and model selection are **dynamic artifacts and capabilities**, never permanent sidebar destinations.
3. **Productions vs. Workspaces are distinct entities.**
   - A **Production** (`.lcs` encrypted bundle in `productions/<uuid>/`) is a persistent creative project (feature film, short film, documentary, commercial, animated film, illustration collection, YouTube video, livestream, podcast, virtual production, game cinematic, music video, educational production, episodic series) owning scenes, timelines, media links, revisions, scene graph, and deliverables.
   - A **Workspace** (`workspaces/<uuid>.json`) is a persistent AI context spanning zero or more productions, holding instructions, agent profiles, references, and **Production Memory** with explicit `draft` / `approved` / `rejected` gates. AI suggestions always enter as `draft`; only explicitly `approved` entries are injected into model prompts.
4. **Unified temporal-spatial creative scene graph (API foundation).** `harness::scene_graph` provides a persistent non-destructive graph API (`harness/scene-graphs/<production-uuid>.json`, `producer-scene-graph/1`) capable of representing scenes, shots, sequences, timelines, tracks, clips, cameras (intrinsics + transforms), lights, geometry, materials, textures, characters, rigs, animation curves, drawing layers, vector paths, compositing layers, masks, effects, audio sources, events, and render settings using stable IDs, provenance chains, cycle validation, and undoable deltas. Automatic production lifecycle projection and removed-scene reconciliation are planned for Phase 4 (**Unified spatial scenes**). Native 2D and timeline workflows stay native — media is never forced into 3D. Every geometry node declares its origin honestly: `Measured`, `Reconstructed`, `Inferred`, or `Generated` (with optional confidence score).
5. **Deterministic real-time boundary for live production.** The `producer-obs-owner` single-owner thread (`lib.rs`) isolates `libobs` handles from UI and AI threads, using an `Ahead` priority queue so scene cuts and hotkeys preempt polls. Cloud/local LLM calls never sit in the live video frame path. Going live, stopping a stream, or publishing requires explicit operator review and countdown authorization.
6. **Provider-independent AI orchestration.** `ai_chat` supports ChatGPT/Codex app-server sessions, direct BYOK HTTPS providers (OpenAI, Anthropic, Google, xAI, OpenRouter, Custom OpenAI-compatible), local Ollama, and local Claude Code CLI. Fast deterministic local actions execute instantaneously in-browser before contacting any model, using the exact same typed, undoable action contract (`studio-actions/v1`). Remote AI contexts redact local folders, raw device names, and credentials.
7. **Local-first storage, provenance & rights.** All library directories under `artifact_dir(&root)` reject symlinks/junctions/reparse points, write atomically (temp + sync + rename), keep originals untouched, and distinguish `real`, `synthetic`, and `altered` media. Secret-like strings are rejected from workspace instructions, memory, and notes.

---

## 3. Verified Capability Classification Matrix

Classification categories: **Production ready**, **Working but incomplete**, **Experimental**, **Research only**, **Missing**, **Replaced or obsolete**.

### 3.1 Root Cargo Workspace (4 Crates — Built & Checked Together)

| Crate | Classification | Verified Scope | Limits / Notes |
| --- | --- | --- | --- |
| `crates/libobs-sys` | **Production ready** | Dynamic `libloading` loader for OBS 33.0.3 headers, BGR/RGB conversion, WIC JPEG preview encoder, `stand-in` test feature | Windows x64 runtime DLLs bundled externally in `obs-runtime/` |
| `crates/obs-bridge` | **Production ready** | `ObsController<B>`, `MockBackend` + `LibObsBackend`, 31 typed feature ops, redaction, isolated multi-track recording engine, scene history, layer motion, sound level blocks | Real hardware capture/RTMP requires Windows + physical devices |
| `crates/producer-mcp` | **Production ready** | Stdio JSON-RPC 2.0 MCP server (12 core + 31 OBS feature tools) and `--studio` relay to desktop Connected Apps bridge | Standalone mock/real modes separate from live desktop session |
| `crates/studio-app` | **Production ready** | Tauri v2 desktop host (`producer`), single-owner OBS thread, `Phase6` gateway, loopback `--serve-ui` server, DPAPI vault, `.lcs` projects, movie editor service, tool job runner, AI chat (Codex/BYOK/Ollama/Claude), Channels, Lighting, Creative 3D/GLB, Connected Apps MCP (14 tools), and **Phase 1 `harness` subsystem** | `media-captions` CLI not yet registered in `tool_jobs::TOOLS` |

### 3.2 Connected Media Crates (21 Crates / 20 Executables — Invoked via `tool_jobs`)

PR #19 connected 15 additional offline media crates alongside the original 6 (`media-core` shared library + 5 tool binaries), leaving 19 standalone experimental crates documented in [README.md](../README.md) and [crates/CONNECTED.md](../crates/CONNECTED.md).

| Crate | Classification | Wired Tool ID / Preset | Notes |
| --- | --- | --- | --- |
| `crates/media-core` | **Production ready** | Shared library contract (`cli`, `run`, `ff`, `originals`) | Not in root workspace; tracked in `crates/CONNECTED.md` |
| `crates/media-tools` | **Production ready** | `shots` (`shots`), `check` (`qc`) | Also offers `ingest`, `loudness` CLIs |
| `crates/media-deliver` | **Production ready** | `versions` (`deliver`) | Also offers `archive-*`, `cleanup-*`, `project-render` CLIs |
| `crates/media-transcript` | **Production ready** | `words` (`transcribe`) | Requires user-installed Python + `faster-whisper` + speech model |
| `crates/media-captions` | **Production ready** | `captions-fit` (via `tool_jobs/speech.rs`) | Verified through caption pipeline in `speech.rs` |
| `crates/media-textedit` | **Production ready** | `pauses` (`silence`) | Also offers `fillers`, `edit`, `preview` CLIs |
| `crates/media-color` | **Production ready** | `auto-color`, `match-color`, `copy-look` | Integrated via `color-assist.js` + `tool_jobs/color.rs` (PR #19) |
| `crates/media-voice` | **Production ready** | `voice-cleanup`, `voice-mix` | Integrated via `voice-assist.js` + `tool_jobs/voice.rs` (PR #19) |
| `crates/media-sync` | **Production ready** | `sync-cameras`, `beat-detect` | Integrated via `sync-assist.js` + `tool_jobs/sync.rs` (PR #19) |
| `crates/media-steady` | **Production ready** | `stabilize-video`, `take-check` | Integrated via `steady-assist.js` + `tool_jobs/steady.rs` (PR #19) |
| `crates/media-reframe` | **Production ready** | `track-subject`, `reframe-video` | Integrated via `reframe-assist.js` + `tool_jobs/reframe.rs` (PR #19) |
| `crates/media-speakers` | **Production ready** | `find-speakers` | Integrated via `speakers-assist.js` + `tool_jobs/speakers.rs` (PR #19) |
| `crates/media-proxy` | **Production ready** | `make-proxy` | Integrated via `proxy-assist.js` + `tool_jobs/proxy.rs` (PR #19) |
| `crates/media-thumbs` | **Production ready** | `pick-thumbs`, `design-thumbs` | Integrated via `thumbs-assist.js` + `tool_jobs/thumbs.rs` (PR #19) |
| `crates/media-interchange` | **Production ready** | OTIO/EDL/FCP7 XML/FCPXML | Integrated via `interchange-assist.js` + `tool_jobs/interchange.rs` (PR #19) |
| `crates/media-music` | **Production ready** | `retime-music` | Integrated via `music-assist.js` + `tool_jobs/music.rs` (PR #19) |
| `crates/media-library` | **Production ready** | SQLite catalog | Integrated via `library-assist.js` + `tool_jobs/library.rs` (PR #19) |
| `crates/media-check` | **Production ready** | Frame/story QC | Integrated via `check-assist.js` + `tool_jobs/check.rs` (PR #19) |
| `crates/media-assemble` | **Production ready** | Rough assembly | Integrated via `assemble-assist.js` + `tool_jobs/assemble.rs` (PR #19) |
| `crates/media-notes` | **Production ready** | Review notes apply/undo | Integrated via `notes-assist.js` + `tool_jobs/notes.rs` (PR #19) |
| `crates/media-master` | **Production ready** | `master-inspect`, `master-build`, `master-review` | Integrated via `master-assist.js` + `tool_jobs/master.rs` (PR #19) |

### 3.3 Experimental Standalone Crates (19 Remaining — Not Wired Into `studio-app` Yet)

| Crate | Classification | Core Capability | Readiness / Blocker |
| --- | --- | --- | --- |
| `camera-link` | **Working but incomplete** | Local HTTPS/WS phone-as-camera pairing & recording test | Tested on loopback + synthetic camera only; no real phone/tablet tested; missing `Link::devices`/`changes`/`reports` |
| `studio-room` | **Production ready** (library) | Device registry, measured vs documented abilities, 3D room geometry, error bounds, switches/locks/limits, `judge`/`free`/`refuse`/`tell`, versioned undo | Pure data lib (no binary); needs root `exclude`, `reality_*` IPC, and light-persistence decision |
| `media-assemble` | **Production ready** | Script-to-timeline, selects, speaker multicam, highlights, social cuts | Ready to wire via `crates/CONNECTING.md` |
| `media-camera` | **Experimental** | Monocular camera tracking, SfM/bundle adjustment, Blender export | Heuristic visual tracking verified on synthetic tests only |
| `media-check` | **Production ready** | Exact single-frame check (`frame-check`) & script audit (`story-check`) | Ready to wire (uses Python + `studio_movie.py` + FFmpeg) |
| `media-codefilm` | **Working but incomplete** | Code-driven 3D motion films via headless browser + Three.js + DSP score | Requires installed Chromium/Edge & GPU lock coordination |
| `media-color` | **Production ready** (wired) | Auto correction (`auto_color` wired in Phase 2A), shot matching, reference looks, `.cube` LUT export | `auto_color` connected in `tool_jobs`; `match_color` & `look` pending Phase 2B |
| `media-find` | **Working but incomplete** | Offline CLIP semantic visual search in SQLite | Blocked on unshipped `onnxruntime.dll` + CLIP `.onnx` + `tokenizer.json` |
| `media-flow` | **Working but incomplete** | Multi-step guided workflow engine with approvals & receipts | Solid runner, but its 6 recipes reference unwired engines |
| `media-foley` | **Production ready** | Procedural room tone, ambience beds, foley synthesis, ADR timing | Ready to wire via `CONNECTING.md` |
| `media-generate` (+ `runner/`) | **Working but incomplete** | Story bible, shot requests, immutable versions, ComfyUI runner | Uses JSON-line protocol instead of `media_core::cli`; needs bridge |
| `media-index` | **Production ready** | SQLite FTS index over scripts, transcripts, speakers, shots, library, edits; redacted AI context | Ready to wire alongside Phase 1 `harness::library_index` |
| `media-interchange` | **Production ready** | Loss-reporting OTIO, EDL, FCP7 XML, FCPXML 1.10 import/export | Explicitly refuses AAF; ready to wire into Movie import/export |
| `media-jobs` | **Production ready** | Windows JobObject background job queue daemon + content-addressed cache | Overlaps `studio-app/src/tool_jobs/`; needs consolidation decision |
| `media-library` | **Production ready** | SQLite folder scanning, tags, bins, relinking, exact & perceptual duplicates | Ready to wire behind `harness::library_index` |
| `media-master` | **Production ready** | HDR/wide-gamut conversion, masters, watermarked review copies | Ready to wire alongside `media-deliver` |
| `media-matte` | **Experimental** | CPU graph-cut segmentation & object mask tracking | Needs real-footage quality/speed validation |
| `media-models` | **Working but incomplete** | Declarative video-API plugins (`kling`, `luma`, `minimax`, `replicate`, `runway`, `seedance`) + spend caps | Zero live API calls verified; mock-tested only |
| `media-music` | **Production ready** | Beat-aligned edits, music loop-fitting/retiming, click grids | Ready to wire via `CONNECTING.md` |
| `media-notes` | **Production ready** | Rule-based review-note parser -> approval edit proposals | Ready to wire into review workflow |
| `media-plate` | **Experimental** | Neighbor-frame object removal (no hallucination) + matte refine | Depends on `media-matte`; tight motion/occlusion limits |
| `media-preprod` | **Production ready** | Conflict-aware schedule, call sheets, animatic, Windows SAPI narration | Ready to wire (Windows SAPI) |
| `media-proxy` | **Production ready** | Verified proxy creation, safe discard, moved-media relinking | Ready to wire into ingest/edit |
| `media-read` | **Production ready** | Windows OCR slate/text reading & finished-video source rebuild | Ready to wire on Windows |
| `media-reframe` | **Working but incomplete** | Appearance-based subject tracking & auto-reframe (9:16/1:1/4:5/16:9) | Appearance-only tracking (no face/person ID) |
| `media-restore` | **Working but incomplete** | Non-generative denoise, sharpen, upscale, frame interpolation | Needs real-footage speed/quality benchmarks |
| `media-script` | **Production ready** | Plain-text / Fountain / `.fdx` parser, breakdown, diff, shot drafting | Ready to wire into Script & Storyboard artifacts |
| `media-speakers` | **Production ready** | Acoustic speaker diarization, turn matching, naming | Ready to wire alongside `media-transcript` |
| `media-steady` | **Production ready** | Motion-tracked stabilization & technical take QA | Ready to wire via `CONNECTING.md` |
| `media-sync` | **Production ready** (wired) | Beat detection (`beats` wired in Phase 2A) + audio cross-correlation / timecode sync | `beats` connected in `tool_jobs`; multicam `sync` pending Phase 2B |
| `media-thumbs` | **Working but incomplete** | Windows face/OCR frame selection & thumbnail composition | Windows-only APIs; optional `media-matte` cutout |
| `media-trust` | **Production ready** | Hash-chained consent/permission ledger & offline C2PA sign/read | Ready to wire into export & Library rights |
| `media-update` | **Working but incomplete** | Ed25519-signed updater + rollback launcher | Requires signing keys & release feed infrastructure |
| `media-voice` | **Production ready** | Spectral noise/hum/echo cleanup & mix assistant | Ready to wire into Audio mixer / Movie editor |

### 3.4 Frontend Micro-Apps (`studio-ui/` Subdirectories)

| Path | Classification | Purpose |
| --- | --- | --- |
| `studio-ui/media/` | **Experimental** | Standalone ES-module media review workspace with synthetic demo clips |
| `studio-ui/scopes/` | **Production ready** (wired) | WebGL2 + CPU fallback waveform, RGB parade, vectorscope, and histogram engine | Wired into the `video_scopes` dynamic artifact and embedded in `control_server.rs` (Phase 2A) |
| `studio-ui/story/` | **Experimental** | Sample-backed AI storyboard & generation UI (awaits `media-generate` bridge) |
| `studio-ui/codefilm/` | **Working but incomplete** | Three.js procedural motion-film renderer (awaits `media-codefilm` job bridge) |

### 3.5 Missing Capabilities (Tracked Honestly — Not Claimed Complete)

- Full neural scene reconstruction (3D Gaussian splatting / NeRF) and relighting pipeline (Phase 6).
- Physical DMX / Art-Net / RDM / ONVIF lighting & PTZ hardware control beyond local Key Light adapter (Phase 5).
- Hardware-accelerated vector/raster brush painting engine with layer-aware generative inpainting (Phase 3 beyond Phase 1 SVG/Canvas layered editor).
- Live verified cloud video/image generation provider execution (`media-models` live tests) (Phase 3/6).
- Production AAF interchange (explicitly refused due to format/licensing complexity).
- Distributed / cloud render farm orchestration (Phase 7).
- Multi-user cloud-synced Productions & RBAC beyond local LAN WebRTC `crewDesk` (Phase 7).
- Automated end-to-end C2PA signing attached to exported files in `studio-app` (Phase 2/7).

---

## 4. Phase 1 Unified Shell Architecture

### 4.1 Backend Modules (`crates/studio-app/src/harness/`)
- `mod.rs` — unified `studio_harness` Tauri command + `Phase6::request("harness", ...)` dispatcher, symlink/junction guards, atomic temp+sync+rename writes, secret detection.
- `workspaces.rs` — persistent AI Workspaces, linked productions, agent profiles, references, and approval-gated Production Memory (`draft` / `approved` / `rejected`).
- `conversations.rs` — persistent multi-turn conversations (title, pinned, production/workspace link, linked artifact IDs, search, bounded history).
- `artifacts.rs` — typed catalog of all 23 artifact kinds, persistent versioned documents (30-step undo/restore), structured validation, and saved Workspace Arrangements.
- `scene_graph.rs` — unified temporal-spatial creative scene graph API foundation (`producer-scene-graph/1`) with `GeometryOrigin` (`Measured | Reconstructed | Inferred | Generated`), cycle checks, snapshot upsert, undo deltas, and provenance traversal (production lifecycle wiring and removed-scene reconciliation land in Phase 4).
- `library_index.rs` — incremental universal asset index covering 21 asset kinds, bounded SHA-256 deduplication, rights/provenance metadata, and path-redacted search.
- `activity.rs` — bounded 500-event audit/activity ring buffer.
- `orchestrator.rs` — honest capability summary & structured tool contracts.

### 4.2 Frontend Modules (`studio-ui/`)
Zero-bundler vanilla JS/CSS modules respecting strict CSP (`script-src 'self'`, no inline scripts/handlers/eval) and `tokens.css`:
- `harness-client.js` — dual-transport IPC client (`studio_harness` / `/api` `op:"harness"`), reactive state store, event bus.
- `harness-editors.js` — Phase 1 structured artifact editors: **Layered Illustration & Vector Canvas** (drag, add rect/ellipse/text/path/bg, reorder, opacity, visibility, lock, color/stroke, undo/redo, SVG/PNG export, typed AI actions), **Script Document**, **Storyboard**, **Shot List**, **Production Schedule**, **Node Graph**, **Video Scopes**, and **Performance Dashboard**.
- `harness-artifacts.js` — dynamic artifact runtime mapping all 23 kinds to existing Producer rooms (`design`, `edit`, `live`, `inputs`, `color`, `audio`, `deliver`) or `#artifactHost` editors; supports tabs, resizable split view, detached pop-out delegation, fullscreen, saved arrangements, and cross-artifact drag-and-drop.
- `harness-shell.js` — ChatGPT-inspired sidebar, centered Conversation-First home, and all primary destination hubs (`Activity`, `Productions`, `Library`, `Team`, `Automations`, `Workspaces`, `Connections`) + persistent conversation sync.
- `harness.css` — theme-aware styling built strictly on `tokens.css` variables (Dark, Pure Obsidian, Light; Compact/Comfortable/Spacious).

### 4.3 Security & Safety Boundaries
- Detached pop-out windows (`panel-*`) cannot mutate harness state via `studio_harness`.
- Remote AI contexts strip local folders, device names, and credentials; `assistant.rs::read_plan` enforces strict allowlists and rejects forbidden keys (`tool`, `path`, `file`, `url`, `script`, `token`, `confirmed`, `credentials`).
- Workspace instructions and memory reject secret-like strings; only operator-approved memory entries enter model prompts.
- Broadcast outputs (`goLive`, `recordQuick`, `stream_guard`) remain outside AI execution and require explicit countdown review.

---

## 5. Dependency-Aware 7-Phase Roadmap

| Phase | Scope | Key Existing Assets / Crates | Acceptance Gate |
| --- | --- | --- | --- |
| **Phase 1 — Unified shell** *(completed)* | Conversation-first home, ChatGPT-inspired sidebar, Productions vs. Workspaces, persistent conversations, dynamic artifact tabs/split/arrangements, universal Library index, temporal-spatial scene graph foundation, AI typed orchestration, structured Phase 1 illustration/script/storyboard/node artifacts, existing Producer integration | `studio-app/src/harness/`, `studio-ui/harness-*.{js,css}`, all existing Producer rooms & MCP | Completed on `9f6319b` (Codex-approved, 114/114 Playwright checks) |
| **Phase 2 — Professional editing** *(active — Phase 2A & PR #19 offline tool stack landed)* | **2A (landed):** Live `studio-ui/scopes` WebGL2/CPU Video Scopes artifact and Movie Editor clip integration. **PR #19 (integrated):** 15 newly wired offline media crates (20 tool binaries total: color, voice, sync, steady, reframe, speakers, proxy, thumbs, interchange, music, library, check, assemble, notes, master) + real-time Color/Monitor scopes desk | 20 connected binaries + `scopes-desk.js` + `studio-ui/*-assist.js` | Phase 2A + PR #19 Node/Rust/Playwright suites green |
| **Phase 3 — Illustration & animation** | Deeper raster/brush painting, perspective guides, style palettes, layer-aware generative edit slots, 2D keyframe/rigging timeline, `media-codefilm` headless bridge, `media-generate` + `story` UI integration | `harness-editors.js`, `shotDesk`, `layerMotion`, `media-codefilm`, `media-generate`, `studio-ui/story/` | Editable layered vector/raster SVG round-trip, animated 2D character timeline, reproducible asset lineage |
| **Phase 4 — Unified spatial scenes** | Connect `studio-room` into `studio-app`, live 3D viewport bound to `CreativeSceneGraph`, camera intrinsics/transforms, lighting sync, `media-camera` tracking experiments, optional `dits` asset versioning hooks | `studio-room`, `editableSet`, `stage3d`, `media-camera` | Persistent room/device registry with measured error bounds, `judge`/`refuse` safety checks, source-linked camera solve |
| **Phase 5 — Advanced live production** | Harden `camera-link` with real iOS/Android hardware, multi-camera isolated recording reliability, deterministic AI studio-operator policy engine, DMX/Art-Net/ONVIF lighting adapter boundary, stream health validation | `obs-bridge`, `camera-link`, `studio-room`, `lighting/`, `feeds.rs` | Real-phone capture verification, isolated clip editing while Program runs untouched, bounded policy execution |
| **Phase 6 — Advanced scene filmmaking** | Evaluate & prototype SfM/Gaussian Splatting/depth/segmentation (`media-matte`, `media-plate`, `media-restore`, `media-find` ONNX runtime), virtual cameras, depth-aware compositing, verified live `media-models` providers | `media-matte`, `media-plate`, `media-restore`, `media-find`, `media-models` | Explicit `Measured`/`Reconstructed`/`Inferred`/`Generated` provenance tags, confidence display, C2PA disclosure |
| **Phase 7 — Autonomous production** | Wire `media-script`, `media-preprod`, `media-assemble`, `media-flow`, `media-speakers`, `media-music`, `media-foley`, `media-trust` into end-to-end multi-agent script-to-delivery pipelines with automated QC & multi-format manifests | `media-flow`, `media-script`, `media-preprod`, `media-assemble`, `media-trust`, `assistant.rs` | Reproducible script -> storyboard -> assembly -> QC -> delivery manifest with human approval gates at spend/publish boundaries |
