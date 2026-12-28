//! Clean native Rust ports and original media engines inspired by `anomalyco/bloodshot` (MIT).
//!
//! Covers:
//! - [`cinema`]: Blender 5.2 OCIO `AgX Base Rec.1886` + subtractive dye + 35mm/Super16 print chemistry, `.cube` LUT generation, and shot-to-shot color matching.
//! - [`cube`]: Bounded Adobe `.cube` 1D/3D LUT parser and trilinear/tetrahedral sampler.
//! - [`ease`]: Exact analytic easing curves, CSS/AE cubic Beziers, `anticipate_and_snap`, and 2nd-order spring presets.
//! - [`rhythm`]: `BeatGrid` BPM tempo clock and frame snapping.
//! - [`verify`]: CPU motion kinematics & layout verifier plus WCAG 2.1 contrast helpers.
//! - [`picture_qa`]: Streaming WCAG 2.3.1 photosensitivity flash scanner, picture-health checks, and 3-frame flicker pop detector.
//! - [`audio_qa`]: Per-channel DC offset, click discontinuity, stereo correlation, `<120 Hz` side energy, SOF/EOF chop, and HF noise-floor step analysis.
//! - [`loudness`]: ITU-R BS.1770-4 gated LUFS, LRA, 4x polyphase FIR true-peak (`dBTP`), brickwall mastering, and lookahead sidechain voice ducking.
//! - [`viseme`]: 12-viseme Preston-Blair / Aardman lip-sync and natural blink track generator.
//! - [`track`]: Coarse-to-fine 2D ROI NCC subject tracker with parabolic sub-pixel refinement.
//! - [`sheet`]: Labeled RGB24 contact-sheet compositor with built-in 5x7 bitmap font.
//! - [`landmarks`]: Audio silence-boundary, peak, and beat landmark extractor.

pub mod audio_qa;
pub mod cinema;
pub mod cube;
pub mod ease;
pub mod landmarks;
pub mod loudness;
pub mod picture_qa;
pub mod rhythm;
pub mod sheet;
pub mod track;
pub mod verify;
pub mod viseme;
