# Frontier 04: Local-first multimodal vision, speech, and audio intelligence

**Maturity:** Design

Domain monograph supporting the [2026 recursive technology frontier synthesis](../recursive-technology-frontier-2026.md).
Subordinate to [README.md](../../../README.md), [crates/CONNECTED.md](../../../crates/CONNECTED.md),
and [THIRD_PARTY_NOTICES.md](../../../THIRD_PARTY_NOTICES.md).
Labels: **[local]**, **[literature]**, **[external]**, **[modeled]**.

## 1. Local reality check: classical DSP/CV vs neural inference

**[local]** A decisive finding of this audit is that **zero of the 10 experimental vision/audio
crates** (`media-matte`, `media-plate`, `media-reframe`, `media-restore`, `media-steady`,
`media-speakers`, `media-voice`, `media-foley`, `media-music`, `media-camera`) ship or invoke
any neural network, ONNX model, or Python ML runtime. All 10 are pure-Rust classical CV/DSP
using `media-core` (`ffmpeg`/`ffprobe` pipes) and minimal deps (`realfft 3`, `nalgebra 0.33`).
Only two crates in the entire repository touch neural inference: connected `media-transcript`
(external Python `faster-whisper`) and experimental `media-find` (`ort = "=2.0.0-rc.13"`,
`load-dynamic`, user-supplied CLIP ONNX).

| Crate | Current algorithm **[local]** | Verified quality / perf ceiling **[local]** |
| --- | --- | --- |
| `media-matte` | Boykov-Kolmogorov GrabCut + 32³ GMM + ZNCC planar tracker (`object.rs:310`) | Fails on FG/BG color overlap; zero person/semantic awareness; single-threaded; `frames*numbers <= 250M` (`lib.rs:98-103`) |
| `media-plate` | Tukey-biweight Gauss-Newton ring align + 48-frame median fill (`fill.rs:8-19`) | Cannot fill static/always-occluded regions; fails on 3D parallax; shells out to `media-matte` |
| `media-reframe` | `96x54` motion/edge Viterbi DP + ZNCC template tracker (`interest.rs:1`) | No face/person detector; tracks passing trees or crawls; hardcodes 8-bit `yuv420p` (`render.rs:110,167`) |
| `media-restore` | CPU 5-frame 3D-DCT denoise, Van Cittert deblur, Lanczos-3+IBP, block-flow (`restore.rs:217`, `upscale.rs:288`, `interpolate.rs:522`) | CPU-only (very slow @ 4K); upscale >2x stays soft; interpolation falls back to blend/repeat at `>12%` failure |
| `media-steady` | 4-DoF similarity IC-LK + SSE2 Catmull-Rom warper (`pose.rs:1-10`, `warp.rs:62-104`) | Cannot fix perspective/keystoning or 3D parallax; SSE2 is `x86_64`-only |
| `media-speakers` | 16 kHz MFCC + BIC clustering + GMM/Viterbi (`voices.rs:1-8`, `reliability.rs:109-114`) | Self-reports **11.2% DER** (8.8% oracle count) on 42 *synthetic TTS* clips; untested on real human speech |
| `media-voice` | Ephraim-Malah MMSE-LSA + WPE dereverb + 16k FFT hum notch (`denoise.rs`, `echo.rs`, `hum.rs`) | Stationary noise assumption creates musical noise on keyboard clatter/babble; WPE needs `>=192` frames |
| `media-foley` | Cross-spectral roomtone, modal resonators, WSOLA ADR (`foley.rs:163`, `adr.rs:80-86`) | Sounds distinctly synthetic; ADR lacks ASR/phoneme forced alignment (`<= 60 s`) |
| `media-music` | Chroma/beat-grid graph splice + FFmpeg `asetrate+aresample` (`audio.rs:172-175`, `retime.rs:256`) | **Defect:** `asetrate` shifts musical pitch up to `±3%` (**~51 cents / half semitone**) |
| `media-camera` | 5-pt RANSAC + Schur-complement LM BA, `k1`-only distortion (`bundle.rs:106-110`) | Monocular arbitrary scale; fails on tripod/pure-rotation; no neural depth/SLAM |

### Shared Windows runtime defect: 4-crate FFmpeg pipe deadlock

**[local]** Four crates spawn FFmpeg with `stdin(Stdio::piped()).stderr(Stdio::piped())` and
write full streams to `stdin` without a background thread draining `stderr` before
`wait_with_output()`, causing permanent deadlock once the 4 KB Windows pipe buffer fills:
`crates/media-sync/src/render.rs:58-100`, `crates/media-matte/src/video.rs:484-504`,
`crates/media-reframe/src/render.rs:171-225` (both `decode` and `encode`), and
`crates/media-music/src/audio.rs:177-186`. *(Correct reference pattern already exists in
`media-plate/src/video.rs:568-571`.)*

## 2. Primary-source frontier evaluation

### Unified local inference runtime (`ort` + DirectML / Vulkan)

- **`ort` v2 (`MIT OR Apache-2.0`, `v2.0.0-rc.x` on crates.io — already `=2.0.0-rc.13` in `media-find`) [local]/[external]:**
  Standardizes one dynamic ONNX Runtime host with **DirectML** EP (DirectX 12 hardware
  acceleration across AMD, Intel, and NVIDIA on Windows without CUDA lock-in) plus optional
  TensorRT/CUDA EP for peak NVIDIA throughput. Zero-download classical fallbacks stay intact.
- **No silent model downloads:** Match `CONNECTING.md` step 6 — detect/verify user-installed
  or explicitly opted-in model packs with pinned SHA-256 hashes.

### Speech & audio frontier

| Capability | Primary source & license | Key advantage over Producer's current path |
| --- | --- | --- |
| **Parakeet TDT (`0.6b-v3`)** | NVIDIA Token-and-Duration Transducer (25 languages, punctuation, word timestamps, ONNX Runtime) **[external]** | Massively higher RTFx throughput than autoregressive Whisper on long rushes while preserving native punctuation & word timings |
| **CrisperWhisper 1.0 / 2.0** | Nyra Labs, 1.0 Interspeech 2024 [arXiv:2408.16589](https://arxiv.org/abs/2408.16589); 2.0 Interspeech 2026 [arXiv:2607.18934](https://arxiv.org/abs/2607.18934) **[literature]/[external]** | ~30 ms verbatim word timings keeping fillers, stutters, and false starts — directly transforms `media-textedit` word-based cutting & filler removal |
| **`whisper.cpp` Vulkan (`ggml-vulkan`)** | `ggerganov/whisper.cpp` (`MIT`) **[external]** | Eliminates Producer's brittle external Python + `faster-whisper` + `ctranslate2` install requirement (`THIRD_PARTY_NOTICES.md`), running cross-vendor GPU acceleration via Vulkan |
| **DeepFilterNet3 (Rust + `ort` DirectML)** | Full-band 48 kHz speech enhancement (`enc.onnx`, `erb_dec.onnx`, `df_dec.onnx`) **[external]** | Replaces stationary MMSE-LSA in `media-voice` with non-stationary neural suppression (clatter, fans, street noise) at real-time latency on Windows GPUs |
| **Pitch-preserving time stretch** | WSOLA (already inside `media-foley/src/stretch.rs` **[local]**) / phase vocoder | Fixes `media-music/src/audio.rs:172-175`'s ±51-cent `asetrate` pitch-shift bug with zero external deps |

### Vision & matting frontier

| Capability | Primary source & license | Key advantage over Producer's current path |
| --- | --- | --- |
| **SAM 2 / 2.1 Tiny -> MatAnyone / MatAnyone 2** | Meta SAM 2 + Yang et al., *MatAnyone*, CVPR 2025, [arXiv:2501.14677](https://arxiv.org/abs/2501.14677); *MatAnyone 2*, [arXiv:2512.11782](https://arxiv.org/abs/2512.11782) **[literature]** | Target-assigned memory-propagated soft alpha matting around hair/clothing seeded by an initial mask — solves GrabCut's FG/BG color-overlap failure in `media-matte`. Sub-component ONNX/TensorRT split (`image_encoder`, `memory_attention`, `mask_decoder`) runs near-realtime on discrete GPUs **[external]** |
| **Lightweight ONNX face / active-speaker / VAD** | e.g., Silero VAD v5 (`MIT`), YuNet / SCRFD face detector (check exact model-weight license before bundling) **[external]** | Gives `media-reframe` true subject/speaker framing instead of moving-tree Viterbi heuristics, and gives `media-speakers` real speech segmentation ahead of clustering |

## 3. Resource & latency trade-off guard (OBS live coexistence)

**[modeled]** Running neural matting or ASR concurrently with live OBS D3D11 compositing +
NVENC capture can contend on VRAM and GPU command queues, causing Program frame drops.
Enforce a strict two-tier scheduling rule:
- **Live mode (recording/streaming active):** allow only lightweight audio DSP (DeepFilterNet3 /
  VAD, `< 200 MB` VRAM/CPU budget) — suspend/freeze offline vision/ASR batches via
  `media-jobs`'s Win32 Job Object Freeze mechanism ([Frontier 08](08-crate-integration-dag-jobs-and-webgpu-studio-ui.md)).
- **Edit/idle mode:** unlock DirectML/TensorRT batch execution for `MatAnyone`, `Parakeet TDT`,
  `CrisperWhisper`, and `SigLIP 2` indexing with explicit VRAM headroom checks.

## 4. Wave-3 adversarial critique & falsifiers

- **Reject — bundling multi-GB generative video/diffusion weights in `producer.exe`:** Keeps
  core installer compact, avoids weight-license entanglement (many popular weights carry
  non-commercial or bespoke rail licenses incompatible with GPL distribution), and keeps
  generative workflows quarantined behind `media-generate` / `media-models` with explicit
  `Caller::Person` + `media-trust` consent checks.
- **Model-weight license audit required:** Code licenses (`MIT`/`Apache-2.0`) do **not** equal
  model-weight licenses. Audit every ONNX/GGUF weight card individually before offering even an
  optional SHA-256 download manifest.
- **Falsifier:** A neural upgrade is rejected unless it beats Producer's existing classical
  baseline on a held-out real-footage panel (not synthetic TTS): e.g., real-speech DER
  reduction `>= 40%` vs `media-speakers`, word-boundary MAE `<= 50 ms` for `CrisperWhisper` vs
  `faster-whisper` (`media-transcript`), or hair/edge SAD/MSE matting error reduction `>= 50%`
  vs GrabCut (`media-matte`) with zero live OBS frame drops when preempted.

## 5. Verdicts

| Candidate | Verdict | Target files / crates |
| --- | --- | --- |
| Fix 4-crate Windows FFmpeg stdin/stderr deadlock + `media-music` `asetrate` pitch-shift bug | **Adopt** | `media-sync`, `media-matte`, `media-reframe`, `media-music` |
| Shared `ort` v2 (`MIT OR Apache-2.0`) DirectML runtime host with live-OBS preemption | **Prototype** | Shared inference module (reusing `media-find` pattern) |
| `whisper.cpp` Vulkan (`MIT`) + `Parakeet TDT` / `CrisperWhisper` ONNX options | **Prototype** | `media-transcript`, `media-textedit` |
| `DeepFilterNet3` 48 kHz ONNX (`ort` DirectML) speech enhancement | **Prototype** | `media-voice` (keeping MMSE-LSA/WPE fallback) |
| Lightweight ONNX face/VAD tracking for framing & diarization | **Prototype** | `media-reframe`, `media-speakers` |
| `SAM 2.1 Tiny` + `MatAnyone` / `MatAnyone 2` offline target-assigned alpha matting | **Prototype** *(verify weight license & DirectML ops)* | `media-matte` (opt-in offline pack) |
| Bundling multi-GB generative/diffusion video models in `producer.exe` | **Reject** | Keep isolated in `media-generate` / `media-models` |
| Replacing classical fallbacks (`GrabCut`, `MMSE-LSA`, `WPE`, `Lanczos-3`) | **Reject** | Preserve offline zero-model-download operability |
