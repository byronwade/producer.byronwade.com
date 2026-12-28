# Third-Party Notices

Producer is licensed under the GNU General Public License v2.0 (or later). For contributor and conceptual acknowledgments, see [CREDITS.md](CREDITS.md).

## Bundled Runtime Components

The portable Windows distribution of Producer bundles compiled runtime libraries from the OBS Project (`libobs` and core plugins) in `obs-runtime/` to provide hardware-accelerated video compositing, capture, encoding, and RTMP streaming:

- **OBS Studio / libobs** — created by **Hugh "Jim" Bailey** and the OBS Project contributors
  - License: GNU General Public License v2.0 or later (GPL-2.0-or-later)
  - Source & Upstream: https://github.com/obsproject/obs-studio
- **FFmpeg** (via libobs runtime DLLs: `avcodec`, `avformat`, `avutil`, `avfilter`, `swscale`, `swresample`) — created by **Fabrice Bellard**, long-time lead **Michael Niedermayer**, and the FFmpeg contributors
  - License: LGPL-2.1-or-later / GPL-2.0-or-later
  - Upstream: https://ffmpeg.org/
- **x264** (`libx264`) — **Laurent Aimar**, **Loren Merritt**, **Fiona Glaser**, and VideoLAN contributors
  - License: GPL-2.0-or-later
  - Upstream: https://www.videolan.org/developers/x264.html
- **Microsoft Visual C++ Runtime** (`msvcp140.dll`, `msvcp140_1.dll`, `msvcp140_2.dll`, `vcruntime140.dll`, `vcruntime140_1.dll`)
  - License: Microsoft Visual Studio 2022 license terms, distributable code. The files are unchanged.
  - Upstream: https://learn.microsoft.com/cpp/windows/latest-supported-vc-redist

## Fonts & UI Libraries

- **Inter** — **Rasmus Andersson** and the Inter Project Authors (SIL Open Font License 1.1)
- **Geist Mono** — **Vercel**, in collaboration with **basement.studio** (SIL Open Font License 1.1)
- **Tauri 2** — co-founded by **Daniel Thompson-Yvetot** and **Lucas Fernandes Nogueira** with Tauri Programme contributors (Apache-2.0 / MIT)

All custom Producer Rust crates, desktop UI, AI control layer, and branding are original work by Byron Wade.

## Three.js 0.188.0

The local viewport includes selected Three.js modules, OrbitControls, TransformControls and RoundedBoxGeometry. Build inputs and the pinned lockfile live in `scripts/viewport`. [Source and license](https://github.com/mrdoob/three.js/tree/r188).

The MIT License

Copyright © 2010-2026 three.js authors

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in
all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
THE SOFTWARE.

## vgpu 0.7.1

The local WebGPU shader bundles (`studio-ui/scopes/vgpu-scopes.min.js`, `studio-ui/vgpu-grade.min.js`, and `studio-ui/codefilm/vgpu-codefilm.min.js`) include `vgpu` and compiled WGSL shader artifacts. Build inputs and the pinned lockfile live in `scripts/shaders`. [Source and license](https://github.com/vercel-labs/vgpu).

The MIT License

Copyright (c) 2025 Vercel, Inc.

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in
all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
THE SOFTWARE.

OKLab color conversion matrices M1, M2 and their inverses in `scripts/shaders/wgsl/common/color.wgsl`: Copyright (c) 2020 Björn Ottosson, used under the MIT License ([source](https://bottosson.github.io/posts/oklab/)).

## Desktop movie tools

The Windows preview includes the [CPython 3.14.11 embeddable package](https://www.python.org/downloads/release/python-31411/). The unmodified distribution includes its license in `bin/python/LICENSE.txt`.

[FFmpeg and FFprobe 9.1](https://www.gyan.dev/ffmpeg/builds/) are separate executables from the Gyan full Windows build. Its GPLv3 license and build details are in `licenses/FFmpeg-GPL.txt` and `licenses/FFmpeg-README.txt`. [FFmpeg source](https://ffmpeg.org/download.html).

`bin/media-tools.exe`, `bin/media-deliver.exe`, `bin/media-transcript.exe`, `bin/media-captions.exe`, `bin/media-textedit.exe`, `bin/media-color.exe`, `bin/media-voice.exe`, `bin/media-sync.exe`, `bin/media-steady.exe`, `bin/media-reframe.exe`, `bin/media-speakers.exe`, `bin/media-proxy.exe`, `bin/media-thumbs.exe`, `bin/media-interchange.exe`, `bin/media-music.exe`, `bin/media-library.exe`, `bin/media-check.exe`, `bin/media-assemble.exe`, `bin/media-notes.exe`, `bin/media-master.exe` and `bin/bloodshot-qa.exe` are Studio's own programs. They run the FFmpeg and FFprobe above as separate programs and use the Rust crates `serde_json`, `sha2`, `same-file`, `unicode-linebreak`, `unicode-normalization`, `unicode-width`, `realfft`, `rustfft`, `ttf-parser`, `png`, `jpeg-encoder`, `quick-xml`, `flate2`, `rusqlite` (with bundled SQLite, Public Domain), `winapi-util`, `windows-sys` and their dependencies, under the MIT, Apache 2.0, Unlicense or Public Domain licenses.

Speech recognition is not included. `bin/media-transcript.exe` can use [faster-whisper](https://github.com/SYSTRAN/faster-whisper) and a speech model that you install yourself, under their own licenses.

Blender is a separate optional installation. See [Blender licensing](https://www.blender.org/about/license/).

## Bloodshot & Blood (anomalyco)

Producer's `crates/bloodshot-core/` includes clean native Rust ports of algorithms inspired by [`anomalyco/bloodshot`](https://github.com/anomalyco/bloodshot) and [`anomalyco/blood`](https://github.com/anomalyco/blood) (pinned reference commit `e914365c7c15bedd3f9b03055cba5e965ccdf1c1`), created by Kit Langton, Luke Parker, Dax Raad, Rafał Krzyważnia, Tony (Gijung) Kim, erKam, and the Anomaly contributors. `crates/bloodshot-core/` remains under the MIT License:

The MIT License

Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated documentation files (the "Software"), to deal in the Software without restriction, including without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

AgX color transform originated by Troy James Sobotka, with OpenColorIO/Blender development by Eary Chow / Zijun Eary Zhou.
