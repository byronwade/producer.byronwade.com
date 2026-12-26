//! The media library: scan folders, tag, organize, search, and suggest duplicates.
//!
//! # The library file and job folders
//!
//! Every job still writes its receipt to a fresh folder that can be thrown away.
//! The library is the one file that outlives a job, so it follows its own rules:
//!
//! - `library` in the settings names it. It must sit outside the job folder.
//! - Only `library-scan` creates it, and then says `"new_library": true`. Other jobs need one
//!   that exists. A file that is empty, or not a Producer library, is refused before anything
//!   opens it for writing. Every job that writes also refuses a damaged one.
//! - Changes are SQLite transactions with full disk sync. An edit is one transaction:
//!   all of it is saved or none. Scans and fingerprints save in batches, so a stopped
//!   job keeps its finished batches and the next run carries on from there.
//! - While a write is in progress SQLite keeps `<library>-journal` beside the file.
//!   Never delete it or copy the library without it: the next open uses it to undo an
//!   interrupted write.
//! - Each saved change raises `revision`, which every receipt reports. An edit may send
//!   `expected_revision` to be refused if someone else changed the library first. If a
//!   job saved its change but could not write its receipt, the revision shows it.
//! - `library-check` with `"backup": true` writes a clean copy into its job folder.
//! - Media files are only ever read. No job deletes, moves or renames one, and files that
//!   are only online are never opened.
//!
//! # Which clip is which
//!
//! Tags, bins and notes belong to footage, not to a file name. A file is recognised by its size
//! and eight samples (a WAV or AIFF file by all of its bytes). A clip whose file is gone moves
//! to a new file with that footage only with proof: the same file on the same disk, the same
//! date, or the same full hash. If its whole folder is away, the new file may be a backup, so
//! the details are copied (`details_copied`) and the missing entry stays. A likely match without
//! proof goes in `possible_moves`, and the `relink` change joins the two entries.
//!
//! # Identical files and files that look alike
//!
//! `library-duplicates` reports what matches. It never says which file to keep.
//!
//! - Every clip is checked against the disk first. What is gone, changed or only online goes in `skipped`.
//! - Identical (`"kind": "exact"`, or the same `identical_set` in one group) means every byte is equal. All are read
//!   in full as the last step of the same search, and their size, dates and place on the disk must be the same
//!   before and after. A file that changed goes in `skipped`, and what was worked out with it is not used.
//! - Names that lead to one file on the disk are in `same_file`. They are not copies.
//! - Everything else that matches by picture or sound is `"kind": "near"`. `others` lists every file in order of
//!   its path, each with `facts` to compare. In `facts`, null means the file does not say, or has none.
//!   `captions_in_picture` is true or null and never false, since finding none would take reading every picture.
//!   Each of the `sound_tracks` says when it `starts` and for how many `seconds` it plays, going by its packets.
//! - Sound can stop before the pictures do. `shared_seconds` is about what the match rests on, which is the picture
//!   where there is one. `sound_shared_seconds` lists, for each track both files have, how long both play it, or null
//!   when that is not known. When sound stops early the `reason` says so.
//! - `first_sound_is_silent` goes by the loudest sample of any channel. Sound that is there but cannot be compared,
//!   such as left and right cancelling each other out, makes a likely match in `unsure`.
//! - A file that another program can write to cannot be proved, so it goes in `skipped` and says it is in use.
//! - Every file named in the answer is looked at once more as the very last step. One with another identity, size
//!   or date than when it was read goes in `skipped`, and what was worked out with it is not used.
//! - `matches` says how pairs in a group line up and, when something stands out, where the picture and the sound
//!   differ most, in seconds of each file. The picture time comes from the moments looked at or from the
//!   fingerprint, and `within_seconds` says how exact it is.
//! - `suggested_original` is always null, and `no_original` says why.
//! - Clips with the same pictures and other sound, such as a dub, are versions. They go in `unsure`
//!   with `"kind": "version"`, as do those with another extra sound track. Clips that each hold
//!   seconds the other lacks go there too.
//! - Clips that move alike are then compared picture by picture, at up to sixteen moments.
//!   A difference between those moments, or smaller than a few letters, can be missed.
//! - Not compared at all: color depth, transparency, the words in captions, chapters and notes.
//! - `"quick": true` reads pictures only where the sound already matches or there is none. It
//!   misses copies with other sound, or with their sound removed. `sound_only` counts the clips it left.
pub mod dupes;
pub mod edit;
pub mod files;
pub mod header;
pub mod look;
pub mod print;
pub mod query;
pub mod scan;
pub mod store;

pub(crate) use media_core::{ff, local_path, media_file, number, round, Result};

pub const JOBS: &[(&str, media_core::Job)] = &[
    ("library-scan", scan::run),
    ("library-check", scan::check),
    ("library-edit", edit::run),
    ("library-query", query::run),
    ("library-duplicates", dupes::run),
];
