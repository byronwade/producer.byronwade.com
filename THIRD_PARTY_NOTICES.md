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

## Teleprompter

The teleprompter pages in `crates/studio-app/cue` are built from `cue`, with a pinned lockfile. They include the following. Producer draws the codes to scan with the `qrcode` crate.

### React and React DOM 19.3.1

[Source](https://github.com/facebook/react)

MIT License

Copyright (c) Meta Platforms, Inc. and affiliates.

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

### Lucide 0.468.0

[Source](https://github.com/lucide-icons/lucide)

ISC License

Copyright (c) for portions of Lucide are held by Cole Bemis 2013-2022 as part of Feather (MIT). All other copyright (c) for Lucide are held by Lucide Contributors 2022.

Permission to use, copy, modify, and/or distribute this software for any
purpose with or without fee is hereby granted, provided that the above
copyright notice and this permission notice appear in all copies.

THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL WARRANTIES
WITH REGARD TO THIS SOFTWARE INCLUDING ALL IMPLIED WARRANTIES OF
MERCHANTABILITY AND FITNESS. IN NO EVENT SHALL THE AUTHOR BE LIABLE FOR
ANY SPECIAL, DIRECT, INDIRECT, OR CONSEQUENTIAL DAMAGES OR ANY DAMAGES
WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS, WHETHER IN AN
ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION, ARISING OUT OF
OR IN CONNECTION WITH THE USE OR PERFORMANCE OF THIS SOFTWARE.

### Marked 18.4.1

[Source](https://github.com/markedjs/marked)

Copyright (c) 2018+, MarkedJS (https://github.com/markedjs/)
Copyright (c) 2011-2018, Christopher Jeffrey (https://github.com/chjj/)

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

### Markdown

Copyright © 2004, John Gruber
http://daringfireball.net/
All rights reserved.

Redistribution and use in source and binary forms, with or without modification, are permitted provided that the following conditions are met:

* Redistributions of source code must retain the above copyright notice, this list of conditions and the following disclaimer.
* Redistributions in binary form must reproduce the above copyright notice, this list of conditions and the following disclaimer in the documentation and/or other materials provided with the distribution.
* Neither the name “Markdown” nor the names of its contributors may be used to endorse or promote products derived from this software without specific prior written permission.

This software is provided by the copyright holders and contributors “as is” and any express or implied warranties, including, but not limited to, the implied warranties of merchantability and fitness for a particular purpose are disclaimed. In no event shall the copyright owner or contributors be liable for any direct, indirect, incidental, special, exemplary, or consequential damages (including, but not limited to, procurement of substitute goods or services; loss of use, data, or profits; or business interruption) however caused and on any theory of liability, whether in contract, strict liability, or tort (including negligence or otherwise) arising in any way out of the use of this software, even if advised of the possibility of such damage.

### Manrope (Fontsource 5.3.2)

[Source](https://github.com/googlefonts/manrope)

Copyright 2019 The Manrope Project Authors (https://github.com/googlefonts/manrope)

This Font Software is licensed under the SIL Open Font License, Version 1.1.
This license is copied below, and is also available with a FAQ at:
http://scripts.sil.org/OFL


-----------------------------------------------------------
SIL OPEN FONT LICENSE Version 1.1 - 26 February 2007
-----------------------------------------------------------

PREAMBLE
The goals of the Open Font License (OFL) are to stimulate worldwide
development of collaborative font projects, to support the font creation
efforts of academic and linguistic communities, and to provide a free and
open framework in which fonts may be shared and improved in partnership
with others.

The OFL allows the licensed fonts to be used, studied, modified and
redistributed freely as long as they are not sold by themselves. The
fonts, including any derivative works, can be bundled, embedded,
redistributed and/or sold with any software provided that any reserved
names are not used by derivative works. The fonts and derivatives,
however, cannot be released under any other type of license. The
requirement for fonts to remain under this license does not apply
to any document created using the fonts or their derivatives.

DEFINITIONS
"Font Software" refers to the set of files released by the Copyright
Holder(s) under this license and clearly marked as such. This may
include source files, build scripts and documentation.

"Reserved Font Name" refers to any names specified as such after the
copyright statement(s).

"Original Version" refers to the collection of Font Software components as
distributed by the Copyright Holder(s).

"Modified Version" refers to any derivative made by adding to, deleting,
or substituting -- in part or in whole -- any of the components of the
Original Version, by changing formats or by porting the Font Software to a
new environment.

"Author" refers to any designer, engineer, programmer, technical
writer or other person who contributed to the Font Software.

PERMISSION & CONDITIONS
Permission is hereby granted, free of charge, to any person obtaining
a copy of the Font Software, to use, study, copy, merge, embed, modify,
redistribute, and sell modified and unmodified copies of the Font
Software, subject to the following conditions:

1) Neither the Font Software nor any of its individual components,
in Original or Modified Versions, may be sold by itself.

2) Original or Modified Versions of the Font Software may be bundled,
redistributed and/or sold with any software, provided that each copy
contains the above copyright notice and this license. These can be
included either as stand-alone text files, human-readable headers or
in the appropriate machine-readable metadata fields within text or
binary files as long as those fields can be easily viewed by the user.

3) No Modified Version of the Font Software may use the Reserved Font
Name(s) unless explicit written permission is granted by the corresponding
Copyright Holder. This restriction only applies to the primary font name as
presented to the users.

4) The name(s) of the Copyright Holder(s) or the Author(s) of the Font
Software shall not be used to promote, endorse or advertise any
Modified Version, except to acknowledge the contribution(s) of the
Copyright Holder(s) and the Author(s) or with their explicit written
permission.

5) The Font Software, modified or unmodified, in part or in whole,
must be distributed entirely under this license, and must not be
distributed under any other license. The requirement for fonts to
remain under this license does not apply to any document created
using the Font Software.

TERMINATION
This license becomes null and void if any of the above conditions are
not met.

DISCLAIMER
THE FONT SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND,
EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO ANY WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT
OF COPYRIGHT, PATENT, TRADEMARK, OR OTHER RIGHT. IN NO EVENT SHALL THE
COPYRIGHT HOLDER BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY,
INCLUDING ANY GENERAL, SPECIAL, INDIRECT, INCIDENTAL, OR CONSEQUENTIAL
DAMAGES, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING
FROM, OUT OF THE USE OR INABILITY TO USE THE FONT SOFTWARE OR FROM
OTHER DEALINGS IN THE FONT SOFTWARE.

### qrcode 0.14.1

[Source](https://github.com/kennytm/qrcode-rust)

Copyright (c) 2016 kennytm

Permission is hereby granted, free of charge, to any person obtaining a copy of
this software and associated documentation files (the "Software"), to deal in
the Software without restriction, including without limitation the rights to
use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of
the Software, and to permit persons to whom the Software is furnished to do so,
subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS
FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR
COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER
IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN
CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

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
