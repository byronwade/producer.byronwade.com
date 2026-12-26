//! Automatic correction, shot matching and looks from a picture. Every result is a set of
//! values for the app's five grade sliders, with a standard .cube for what sliders cannot reach.
pub mod auto;
pub mod change;
pub mod chart;
pub mod color;
pub mod grade;
pub mod light;
pub mod look;
pub mod matching;
pub mod sample;
pub mod shot;
pub mod solve;

pub(crate) use media_core::{ff, local_path, number, round, Result};

pub const JOBS: &[(&str, media_core::Job)] = &[("auto_color", auto::run), ("match_color", matching::run), ("look", look::run)];
