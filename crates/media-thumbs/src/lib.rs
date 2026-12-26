//! Thumbnails and key art made from a person's own footage. Nothing is generated: every picture in
//! a design is a real frame, cropped and scaled.
//!
//! `pick` finds the strongest frames, `design` lays them out with a title, and `render` makes the
//! pictures again after a person edits a design.
pub mod check;
pub mod color;
pub mod cutout;
pub mod design;
pub mod files;
pub mod footage;
pub mod formats;
pub mod layers;
pub mod layout;
pub mod measure;
pub mod people;
pub mod pick;
pub mod picture;
pub mod sheet;
pub mod sight;
pub mod text;

pub(crate) use media_core::Result;

pub const JOBS: &[(&str, media_core::Job)] = &[("pick", pick::run), ("design", design::run), ("render", design::render)];
