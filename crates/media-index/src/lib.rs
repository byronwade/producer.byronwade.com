//! One offline index over a production, and what it is for: finding things, seeing what belongs
//! together, giving an assistant a small and safe part of it, and cutting a string-out.
//!
//! # What goes in
//!
//! `index-update` reads the results of the other engines and the app's edits as plain JSON. It never opens
//! the media itself. It takes script-parse (or script-breakdown and script-shots), transcript.json,
//! speakers.json, a list of shots, a library-query result, and an edit: `producer.movie/1`,
//! `producer.edits/1`, an opened `producer-production/1`, or a timeline of the assembly engine.
//!
//! # The index file
//!
//! `index` names one SQLite file. It outlives a job, so it sits outside the job folder. An update is one
//! transaction. A file with the same size and date is not read again (`thorough` reads them all), and in a file
//! that changed only the changed items are written. A file that is gone keeps its items and is listed in
//! `missing_files`. Only `remove` takes a document out, and what other documents also say stays. What is removed is
//! wiped from the file. The index can always be built again.
//!
//! # Lines
//!
//! A line is a whole sentence of one voice where the transcript has full stops, even over a pause or a few words of
//! someone else. A line that is still cut says so, and so does everything that quotes it.
//!
//! # IDs
//!
//! - `src-…` a recording, by its place, held through a move when the library knows of it.
//! - `src-….l…` a spoken line and `src-….s…` a shot. A new transcript keeps the ID of a line with the same
//!   words, or of the line at the same moment. An edit or script that is read again keeps its ID.
//! - `src-…:A` a voice in one recording. Letters mean nothing in another recording. Names do.
//! - `<script>.<ID>`, `<edit>.<timeline>.<ID>` and `lib-….<number>` hold the ID the other file gives.
//!
//! # What must not leave the computer
//!
//! Library notes and a person's own fields, the writer's notes, sections and synopses, and notes on markers are private. They are
//! found only when a search says `notes: true`, and `index-context` has no such setting. It gives file names but no
//! folders, holds back anything whose text looks like the place of a file, and never says how many private notes match.
mod context;
mod query;
mod read;
mod related;
mod search;
mod store;
mod stringout;
mod text;
mod update;

use media_core::{local_path, media_file, number, round, Job, Result};

pub const JOBS: &[(&str, Job)] = &[
    ("index-update", update::run),
    ("index-search", search::run),
    ("index-related", related::run),
    ("index-context", context::run),
    ("stringout", stringout::draft),
    ("stringout-approve", stringout::approve),
];
