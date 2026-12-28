# Credits & Acknowledgments

Producer is created by **Byron Wade**, and it stands on the work of extraordinary engineers, researchers, designers, and open-source communities whose code, algorithms, assets, and ideas make this studio possible.

Thank you to every person and project below.

---

## 1. OBS Studio & `libobs`
- **Creators & maintainers:** **Hugh "Jim" Bailey** and the **OBS Project** contributors
- **Upstream:** <https://github.com/obsproject/obs-studio>
- **License:** GPL-2.0-or-later
- **What we use:** Hardware-accelerated video compositing, live capture, scene and filter pipelines, WASAPI audio routing, replay buffer, and RTMP/RTMPS streaming via the bundled `libobs` runtime and core plugins.

## 2. Bloodshot & Blood (`anomalyco`)
- **Contributors (`anomalyco/bloodshot`):** **Kit Langton** (`@kitlangton`), **Luke Parker** (`@Hona`), **Dax Raad** (`@thdxr`), **Rafał Krzyważnia** (`@ribelo`), **Tony (Gijung) Kim** (`@GijungKim`), **erKam** (`@erkamyaman`), and the **Anomaly** contributors
- **Core Blood language contributors (`anomalyco/blood`):** **Kit Langton** (`@kitlangton`), **Adam Hearn** (`@hearnadam`), **gsimone**, **kommander**, **rekram1-node**, **Tarquinen**, **James Long** (`@jlongster`), **xjdr-noumena**, **Simon Klee** (`@simonklee`), **Luke Parker** (`@Hona`), and contributors
- **Upstream:** <https://github.com/anomalyco/bloodshot> (MIT algorithms ported at commit `e914365c7c15bedd3f9b03055cba5e965ccdf1c1`) · <https://github.com/anomalyco/blood>
- **License:** MIT License (`Copyright (c) 2026 Anomaly`)
- **What we use & adapt:** Clean native Rust implementations in `crates/bloodshot-core` and `crates/bloodshot-qa` covering 6 CinemaGrade AgX film-stock presets (`kodak_5219`, `kodak_5247`, `kodak_2383_warm`, `kodak_2383_cool`, `super16`, `agx_digital`), Adobe `.cube` 3D LUT parsing/sampling, analytic easing curves and damped springs, `BeatGrid` timing, CPU motion/layout/WCAG verification, streaming WCAG 2.3.1 photosensitivity and flicker-pop detection, stereo signal-level audio QA, ITU-R BS.1770-4 loudness/mastering/lookahead ducking, 12-viseme lip-sync, 2D ROI tracking, labeled contact sheets, and audio landmarks. Soundboard cues are synthesized procedurally in Rust. No upstream source tree is vendored.

## 3. FFmpeg & x264
- **FFmpeg:** **Fabrice Bellard** (creator), **Michael Niedermayer** (long-time lead maintainer), the **FFmpeg** contributors, and **Gyan Doshi** (`gyan.dev` Windows builds)
- **x264 (`libx264`):** **Laurent Aimar** (creator), **Loren Merritt** (lead developer), **Fiona Glaser**, and the **VideoLAN** contributors
- **Upstream:** <https://ffmpeg.org/> · <https://www.gyan.dev/ffmpeg/builds/> · <https://www.videolan.org/developers/x264.html>
- **License:** LGPL-2.1-or-later / GPL-2.0-or-later (Gyan full build: GPL-3.0)
- **What we use:** Offline movie timeline rendering, transcoding, audio processing, broadcast QA decoding, and H.264 video encoding.

## 4. AgX Color Management, Blender & OpenColorIO
- **AgX & Filmic:** **Troy James Sobotka** (original creator and architect of AgX and Filmic) and **Eary Chow / Zijun Eary Zhou** (AgX OpenColorIO configuration development and Blender integration)
- **Blender:** **Ton Roosendaal** and the **Blender Foundation** contributors
- **OpenColorIO:** **Academy Software Foundation** & OpenColorIO contributors
- **Upstream:** <https://www.blender.org/> · <https://opencolorio.org/>
- **What we use:** Scene-referred AgX display transform mathematics carried through Bloodshot's CinemaGrade film stocks, plus optional external Blender integration for final 3D renders.

## 5. Open Standards & Graphics References
- **W3C Accessibility Guidelines Working Group:** WCAG 2.3.1 photosensitivity/flashing thresholds and WCAG 2.1 contrast luminance ratios
- **ITU-R:** BS.1770-4 audio loudness measurement and BT.1702 flash-safety guidance
- **Adobe:** `.cube` 3D/1D lookup table (LUT) file format specification

## 6. Three.js & Vercel `vgpu`
- **Three.js (`r188`):** **Ricardo Cabello** (`mrdoob`) and the **Three.js** authors — <https://github.com/mrdoob/three.js/tree/r188> (MIT License, `Copyright © 2010-2026 three.js authors`) — local 3D viewport, `OrbitControls`, `TransformControls`, and `RoundedBoxGeometry`.
- **`vgpu` (`0.7.1`):** **Vercel Labs** and contributors — <https://github.com/vercel-labs/vgpu> (MIT License, `Copyright (c) 2025 Vercel, Inc.`) — WebGPU scopes, 3D LUT color grading, and Codefilm shader pass bundles (`studio-ui/scopes/vgpu-scopes.min.js`, `studio-ui/vgpu-grade.min.js`, `studio-ui/codefilm/vgpu-codefilm.min.js`).
- **OKLab color space:** **Björn Ottosson** — <https://bottosson.github.io/posts/oklab/> (MIT License, `Copyright (c) 2020 Björn Ottosson`) — M1/M2 color conversion matrices and inverses in `scripts/shaders/wgsl/common/color.wgsl`.

## 7. Tauri 2 & Rust Ecosystem
- **Tauri:** **Daniel Thompson-Yvetot**, **Lucas Fernandes Nogueira**, and the **Tauri Programme** contributors
- **Rust & ecosystem crates:** Rust contributors and the authors of `serde`, `serde_json`, `tokio`, `ring`, `wgpu-native`, `jsonschema`, `reqwest`, `tungstenite`, `sha2`, `same-file`, `unicode-linebreak`, `unicode-normalization`, `unicode-width`, and their transitive dependencies
- **Upstream:** <https://tauri.app/> · <https://www.rust-lang.org/>
- **License:** Apache-2.0 / MIT (plus Unlicense where applicable)
- **What we use:** Lightweight, secure native Windows desktop shell, Rust backend orchestration, and offline media job executables.

## 8. Python, Speech Recognition, AI & Camera Ecosystems
- **CPython:** **Guido van Rossum** and the **Python Software Foundation** — CPython 3.14 embeddable runtime (<https://www.python.org/>)
- **faster-whisper:** **Guillaume Klein** and **SYSTRAN** — optional user-installed speech-to-text backend for captions (<https://github.com/SYSTRAN/faster-whisper>)
- **OpenAI:** Whisper speech model architecture and optional Codex/ChatGPT assistant integration (<https://openai.com/>)
- **Model Context Protocol (MCP):** **Anthropic** and the MCP open-source community — local tool protocol for connected AI apps (<https://modelcontextprotocol.io/>)
- **DroidCam:** **Dev47Apps** — optional phone camera source integration (<https://www.dev47apps.com/>)

## 9. Typography
- **Inter:** **Rasmus Andersson** and the Inter Project Authors — <https://github.com/rsms/inter> (SIL Open Font License 1.1)
- **Geist Mono:** **Vercel**, in collaboration with **basement.studio** — <https://vercel.com/font> (SIL Open Font License 1.1)

---

## Trademark & Non-Affiliation Notice

Producer is an independent open-source project by Byron Wade. All product names, trademarks, and registered trademarks mentioned here (including OBS, OBS Studio, Adobe, Premiere, Blender, OpenAI, ChatGPT, Anthropic, YouTube, Twitch, Kick, Discord, and DroidCam) belong to their respective owners and are used strictly for identification and attribution. Producer is not affiliated with or endorsed by those organizations.

For complete license texts and bundling details, see [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) and [LICENSE](LICENSE).
