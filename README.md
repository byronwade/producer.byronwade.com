# Producer

![Producer](.github/assets/producer-readme-hero.png)

**Producer is an open-source, local-first studio for live production, recording, and editing on Windows, with an AI assistant that works through explicit, checkable actions instead of changing your project behind your back.**

It brings scene-based live production (built on the OBS Studio engine, libobs), recording, and a movie timeline into one desktop app written in Rust. Your footage stays on your own PC, and every AI action goes through the editor, which checks it before anything changes. It is developed by Byron Wade and licensed under the GNU General Public License v2.0.

- Website and download: https://producer.byronwade.com/
- Latest release: https://github.com/byronwade/producer.byronwade.com/releases/latest (v1.0.1)
- Architecture & Creative Intelligence Harness roadmap: [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)
- Research agenda: [RESEARCH.md](RESEARCH.md)
- Contributing: [CONTRIBUTING.md](CONTRIBUTING.md)
- Security reports: [SECURITY.md](SECURITY.md)
- License: [LICENSE](LICENSE) and [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)

## What Producer Is For

Most video work is not one clever effect. It is hours of raw material: an A-camera and a B-camera on the same interview, a voice track, a screen recording, retakes, and long pauses. Turning that into a tight, watchable cut usually means scrubbing a timeline by hand, trimming silence, lining up cameras, writing captions, checking loudness, and exporting several versions. Cloud editors ask you to upload all of that footage first, and many AI video tools hand back a finished file without showing you what they changed or why.

Producer is built for the other way of working. You record and edit on your own machine, the AI assistant proposes changes as a typed plan of editor actions, and the editor applies only the actions that still match the current project. The offline media tools measure and suggest; the person decides, and the change lands as one step that can be undone.

| The problem | How Producer handles it |
| --- | --- |
| Hours of raw A-cam, B-cam, voice, and screen recordings to turn into a structured edit | One desktop app with live production, recording, and a movie timeline. Recordings can be edited through their words, and pauses can be tightened, with nothing changed until you press the button. |
| Multi-gigabyte footage has to be uploaded before a cloud editor will touch it | Recording, editing, and the connected media tools run locally on your PC. Removing a clip from the timeline leaves its original file on disk. |
| AI edits that are hard to inspect or undo | The model returns a typed plan. Only the editor dispatches it, in order, after checking that the project, Program output, and intended layer are still current. Word cuts and pause tightening are applied by the page as one undoable step. |
| Finished files with no record of what was checked | Connected tools include a whole-file check, shot detection, captions, and versioned deliveries. The experimental `media-trust` crate covers permissions, consent, and content credentials (C2PA), and is not yet connected to the app. |
| Live production and editing live in separate programs | Scene-based live production on libobs, recording, and timeline editing share one workspace, and the movie timeline is independent of the live Program output. |

**Who it is built for**

- **Independent filmmakers** who want live capture and editing in one local app, with source files kept on their own drives.
- **Trade and technical educators** recording demonstrations, screen walkthroughs, and talking-head lessons who need captions, tighter pacing, and checked exports.
- **Documentary, interview, and YouTube creators** working from long conversations across more than one camera and microphone.
- **AI and media-systems researchers** studying how an agent can plan multi-step edits, how those edits can be checked deterministically, and how a person stays in control. See [RESEARCH.md](RESEARCH.md).

## How It Works

1. **Capture and bring in media.** Live production runs on libobs: scenes, sources, filters, and audio routes, with recording to files on your PC. The movie timeline accepts common video, audio, and image formats, plus project files such as Premiere Pro projects (`.prproj`), FCPXML, and XML.
2. **Edit on the timeline.** The movie timeline is separate from the live Program output, so you can arrange shots, add titles, change a recorded camera cut, or try a new mix without touching the live show. A clip remembers its file, start, length, position, and effects.
3. **Ask the assistant.** The AI command bar and the local MCP server (`crates/producer-mcp`) let you, or a connected AI tool, control scenes, sources, filters, and audio through named tools. For editor changes, the model returns a typed plan, and the editor checks and dispatches it.
4. **Run offline media tools.** Studio runs bundled Rust tools in a private folder for each job: Find cuts, Check this file, Make versions, Make captions, Cut the movie by its words, and Tighten pauses. Each tool only reads its source and writes inside its own output folder.
5. **Check and deliver locally.** Exports and review copies are made on your machine. Nothing in the editing workflow publishes a file for you.

## What works in the published 1.0.1 release

- **Studio rooms:** Inputs, Edit, Live, Color, Audio, and Deliver in one desktop workspace.
- **Customizable UI:** resizable split panes, collapsible rails, workspace presets, a cinema mode, light and dark themes, accent palettes, and density controls.
- **Live video and WASAPI audio:** frame pacing, scene and LUT switching, peak-hold audio metering, and device recovery.
- **AI command bar and local MCP server:** control scenes, audio, color, and stream health from Ctrl+K, the floating AI panel, or a connected AI tool.
- **Portable Windows bundle:** version 1.0.1 uses the original LogicCut Studio name. Extract [`LogicCut-Studio-v1.0.1-win64.zip`](https://github.com/byronwade/producer.byronwade.com/releases/download/v1.0.1/LogicCut-Studio-v1.0.1-win64.zip) to a writable folder, then run `logiccut-studio.exe`. The OBS runtime is included.

Known limits of 1.0.1, stated plainly:

- Windows WebView2 is required for the native UI.
- AI features require the native Codex runtime and a ChatGPT account.
- Processing presets need a separate Producer engine with its own Python, which is not part of the bundle. If you have it, set the `PRODUCER_PROCESSING_FOLDER` environment variable to its folder.
- Exports need Python and FFmpeg on your PC, and 9 GB of free space on the drive that Studio is on. An export stops after 10 minutes, so a long video may not finish.
- Studio can't show web pages as a source.
- Streaming was only tried with stand-in services on the PC that Studio was made on, not with YouTube, Twitch, or any other real service.
- Studio keeps your recordings, replays, settings and, if you sign in, your Codex account in the `target` folder beside the program. The recording engine also saves prepared graphics files in `C:\ProgramData\obs-studio`, the folder that OBS Studio uses. Never give someone a Studio folder you have used. Give them the original zip.

## What is on `main` beyond 1.0.1

The `main` branch (workspace version 1.1.0-preview.2) holds development source that is newer than the 1.0.1 package. It includes the redesigned window, where inputs and layers are grouped under Scenes and Editing and Live share the header switcher, plus captions and word editing, accounts, working together, scene changes, and assistant changes. It also has redesigned pages for streaming, animation and film, and a [teleprompter](docs/Teleprompter.md) that other screens can read and edit together. These changes have not been published as a release, and the published 1.0.1 package predates them.

## What's Inside the Repo

The repository has three layers: the root Rust workspace that builds the desktop app, a small set of standalone media tool crates that Studio runs, and 19 standalone experimental crates that are not connected to the app yet.

### Root workspace (the desktop app)

| Path | Contents |
| --- | --- |
| `crates/studio-app` | The desktop app (Tauri and Rust), including the movie editor and the tool jobs that run the connected media tools. |
| `crates/obs-bridge`, `crates/libobs-sys` | The bridge to libobs and its Rust bindings. |
| `crates/producer-mcp` | The local MCP server that lets AI tools drive Studio. |
| `studio-ui` | The desktop UI. |
| `cue` | The teleprompter pages, which are built into the desktop app. See [docs/Teleprompter.md](docs/Teleprompter.md). |
| `docs` | The website (GitHub Pages) and design notes, including [docs/Movie-editor.md](docs/Movie-editor.md). |
| `scripts` | Build, packaging, and verification scripts. |
| `vendor` | Vendored dependencies. |

### Media tools connected to Studio

These crates are standalone (each has its own `Cargo.toml`) but are the tools Studio runs. [crates/CONNECTED.md](crates/CONNECTED.md) records which copy of each one Studio uses.

| Crate | Purpose |
| --- | --- |
| `crates/media-core` | Shared rules for the offline media jobs. |
| `crates/media-tools` | Verified copy, loudness, quality checks, and shot detection. |
| `crates/media-deliver` | Versioned deliveries, project archives, and safe cleanup. |
| `crates/media-transcript` | Offline transcription and transcript search. |
| `crates/media-captions` | Read, write, fit, attach, and burn in timed text. |
| `crates/media-textedit` | Edit a recording through its words: cuts, moves, silence and filler suggestions, with exact previews. |
| `crates/media-color` | Automatic correction, shot matching, and looks mapped onto Studio's five color sliders and built-in look. |
| `crates/media-voice` | Offline voice cleanup for noise, hum, and echo (with loudness-matched audition clips) and a mix assistant. |
| `crates/media-sync` | Camera and recorder sync by sound or timecode, and music beat detection. |
| `crates/media-steady` | Stabilization and technical take checks for blur, shake, exposure, and sound faults. |
| `crates/media-reframe` | Subject tracking and automatic reframing (`9:16`, `1:1`, `4:5`, `16:9`) with moving crops. |
| `crates/media-speakers` | Offline speaker diarization, turn corrections, naming, and speaker exports. |
| `crates/media-proxy` | Frame-exact editing proxies and moved-media relinking. |
| `crates/media-thumbs` | Best-frame thumbnail picker and key-art designer/renderer from real footage. |
| `crates/media-interchange` | Move a cut to and from other editors through OTIO, EDL, FCP7 XML, and FCPXML with explicit loss reporting. |
| `crates/media-music` | Beat-aligned cuts with dialogue protection and seamless music retiming to a target length. |
| `crates/media-library` | Per-project persistent SQLite media catalog: scan, tags, bins, saved searches, health checks, backups, and duplicate suggestions. |
| `crates/media-check` | Pre-flight exact-frame + media check using Studio's own renderer, and edit-vs-script/brief quality & continuity auditing. |
| `crates/media-assemble` | Rough assemblies: script to timeline, selects, speaker-switched multicam, highlights, and short social versions. |
| `crates/media-notes` | Turn review notes into proposed edits that a person approves one by one, with reversible history and change reports. |
| `crates/media-master` | HDR and wide-color inspection, 10-bit professional masters with verifiable manifests, and watermarked/timecoded review copies. |

### Experimental crates from the private development backup

On December 26, 2026, source that existed only in the private safety copy `producer-backup` was brought into this repository. These parts are **experimental**. They are standalone crates with their own `Cargo.toml` and are not members of the root workspace, and they are not part of the 1.0.1 app unless a later change connects them. Their descriptions say what the code sets out to do, not what has been verified in the shipped app.

| Crate | Purpose |
| --- | --- |
| `crates/camera-link` | Pairs phones and tablets with a PC over the local network and tests what they can record. Its own notes say no phone or tablet has been tried; tests used a browser and a fake camera. |
| `crates/studio-room` | Describes a physical studio as data: devices and what each can do, the saved room, switches, locks, and limits. |
| `crates/media-camera` | Camera path, lens, and 3D points from a moving shot. |
| `crates/media-codefilm` | Films drawn by code: typed plans, frames, scores, and picture checks. |
| `crates/media-find` | Find footage by describing it, and suggest supporting shots. |
| `crates/media-flow` | Guided workflows that run media engines in order, with approval, resume, and a receipt. |
| `crates/media-foley` | Room tone, ambience, foley, and replacement dialogue timing. |
| `crates/media-generate` | Story files, shot requests, and kept versions for generated shots. Opens no network connection. |
| `crates/media-index` | One index over a production: search, related items, context packs, and string-outs. |
| `crates/media-jobs` | Background job queue and result cache for the media engines. |
| `crates/media-matte` | Tracked masks and object selection. |
| `crates/media-models` | Video model plugins, keys, prices, limits, and jobs. The crate that connects to the internet. |
| `crates/media-plate` | Object removal from real frames of the same shot, and matte refinement. |
| `crates/media-preprod` | Shooting schedule, call sheet, animatic, and scratch narration. |
| `crates/media-read` | Read slates and on-screen text, and find which source clips a finished video was cut from. |
| `crates/media-restore` | Noise reduction, sharpening, upscaling, and frame interpolation. |
| `crates/media-script` | Read a script, break it down, compare versions, and draft shots. |
| `crates/media-trust` | Permissions, consent, and content credentials (C2PA). |
| `crates/media-update` | Signed app updates: check, download, stage, start, and return to the previous version. |

Each standalone crate builds on its own, for example:

```powershell
cargo test --manifest-path crates/media-assemble/Cargo.toml --locked
```

Related experimental pages and scripts came with them: `studio-ui/media`, `studio-ui/story`, `studio-ui/codefilm`, the creature, look, portrait, and world scripts in `scripts/`, and the notes `docs/Building.md`, `docs/Camera-setup.md`, and `docs/Reality-engine-design.md`. Real-time video scopes (`studio-ui/scopes`) are now integrated into Studio across the Movie Editor, Color room, and monitor panels.

## Getting Started

The app is built on Windows x64. [CONTRIBUTING.md](CONTRIBUTING.md) lists the toolchain: Rust, Visual Studio Build Tools with the Windows SDK, LLVM with `clang`, Python 3.12 or later, and Git.

To check the workspace the way changes are checked:

```powershell
cargo check --workspace --tests
```

To build the release binary:

```powershell
python scripts/build_release.py
```

The release binary is built at `target/release/producer.exe`. The script runs `cargo build --release`, keeps your user name and folders out of the program, and checks the result. A plain `cargo build --release` works for local use, but the packaging script refuses to ship it. At runtime, `producer.exe` checks `OBS_DLL_PATH`, then `OBS_ROOT/bin/64bit/obs.dll`, then `./obs-runtime/bin/64bit/obs.dll` beside the executable, and finally the system runtime. Explicit overrides fail clearly if invalid.

The standalone media crates are not members of the root workspace, so building the app does not build them. Test one on its own with the `--manifest-path` command shown above.

### Repeating a focused Rust test

For a series of edits to the same crate, run this from the checkout root.

```powershell
cargo test-edit --locked -j 2 -p studio-app --lib scale::tests::
```

`test-edit` passes your arguments to `cargo test` and enables incremental compilation for the test profile on that invocation. The first run writes a local compiler cache. Reuse the same checkout and target directory for later edits. Use ordinary `cargo test` for a one-off check or when disk space is tight. The focused example runs the two synthetic channel tests. Keep the full suite for final verification.

### Running several focused tests

When the dependencies are already cached, run related tests from the same library in one Cargo invocation. This example uses two offline tests and one test thread.

```powershell
$cases = @(
    'scale::tests::invalid_routing_does_not_mutate_channels'
    'feature_prompts::tests::a_full_path_is_found_on_any_drive'
)
cargo test --locked --offline -j 2 -p studio-app --lib -- --exact --test-threads=1 @cases
```

Check that both names appear and both pass. A stale filter can match nothing and still exit successfully. Keep tests that need separate processes in separate runs, and run the full suite before release.

## Status

Producer is in active development. The latest published release is 1.0.1 for Windows, with the limits listed above. `main` is newer development source, and the 32 experimental crates are research and development code that is not yet connected to the app. No benchmark results are claimed for this project.

## Credits & Acknowledgments

Producer is built on the concepts, code, research, and tools of generous open-source creators and communities—including **Hugh "Jim" Bailey** and the **OBS Project** (`libobs`), **Kit Langton**, **Luke Parker**, **Dax Raad**, and the **Anomaly** team (`anomalyco/bloodshot` & `anomalyco/blood`), **Vercel, Inc.** (`vgpu`) and **Björn Ottosson** (`OKLab`), **Fabrice Bellard**, **Michael Niedermayer**, and **Gyan Doshi** (`FFmpeg`), **Laurent Aimar**, **Loren Merritt**, and **VideoLAN** (`x264`), **Troy James Sobotka** and **Eary Chow** (`AgX`), **Ton Roosendaal** and the **Blender Foundation**, **Ricardo Cabello** (`Three.js`), **Daniel Thompson-Yvetot** and **Lucas Fernandes Nogueira** (`Tauri`), **Guillaume Klein** & **SYSTRAN** (`faster-whisper`), **Rasmus Andersson** (`Inter`), and **Vercel / basement.studio** (`Geist Mono`).

See [CREDITS.md](CREDITS.md) for full contributor, research, and standards credits, and [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) for complete license texts.

## Research, Governance & License

Producer is also a testbed for research on AI-assisted filmmaking: how an AI agent can plan and carry out long editing and production tasks, how those edits can be checked deterministically against the timeline, how to keep multimodal work efficient, and how a person stays in control of automated edits. The questions, the evaluation approach, and the limits of what has been measured so far are in [RESEARCH.md](RESEARCH.md).

- Research agenda: [RESEARCH.md](RESEARCH.md)
- Contributing: [CONTRIBUTING.md](CONTRIBUTING.md)
- Code of conduct: [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md)
- Security reports: [SECURITY.md](SECURITY.md)
- Citation: [CITATION.cff](CITATION.cff)
- Website: https://producer.byronwade.com/

Producer is licensed under the GNU General Public License v2.0 (see [LICENSE](LICENSE) and [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)). The Rust crates declare `GPL-2.0-or-later`. It builds on libobs from OBS Studio, which is GPL-2.0-or-later.
