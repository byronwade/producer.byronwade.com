//! Proxies that keep every frame and time of their original, and relinking of moved media.
pub mod file;
mod os;
pub mod proxy;
pub mod receipt;
pub mod relink;

pub(crate) use media_core::{ff, local_path, media_file, number, round, Result};

pub const JOBS: &[(&str, media_core::Job)] = &[
    ("proxy-make", proxy::make),
    ("proxy-check", receipt::check),
    ("proxy-discard", receipt::discard),
    ("relink", relink::run),
];
