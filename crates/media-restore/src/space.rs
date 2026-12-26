//! How a job starts, carries on after a stop and ends. Every attempt works in its own private
//! folder. Finished pieces of a stopped attempt at the same job move over to the new one.
use crate::{
    desk::{self, Desk, Found},
    own::rename_new,
    Result,
};
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

/// A finished piece, and a note for each of its frames.
pub type Piece = (String, Vec<Value>);

pub struct Space {
    pub desk: Arc<Desk>,
    output: PathBuf,
    /// Never deleted, even if it was once a working file.
    original: PathBuf,
    pub saved: Vec<Piece>,
}

/// The folders that stopped jobs left here.
fn left(output: &Path, mine: Option<&Path>) -> Vec<Desk> {
    desk::others(output, mine).into_iter().filter_map(|f| if let Found::Left(desk) = f.1 { Some(desk) } else { None }).collect()
}

fn header(notes: &[Value]) -> Option<&Value> {
    notes.iter().find(|n| n["job"].is_object())
}

/// Whether unfinished work in this folder had to use the slow way of reading.
pub fn was_slow(output: &Path) -> bool {
    left(output, None).iter().any(|d| header(&d.notes()).is_some_and(|h| h["slow"] == true))
}

impl Space {
    /// Start in this folder, and take over finished pieces of exactly this job if `resume` allows it.
    pub fn open(output: &Path, job: &Value, slow: bool, finals: &[String], resume: bool, original: &Path) -> Result<Space> {
        desk::taken(output, finals.iter().map(String::as_str))?;
        // Made first, so that two jobs that start together see each other.
        let desk = Arc::new(Desk::new(output)?);
        let mut space = Space { desk, output: output.into(), original: original.into(), saved: Vec::new() };
        match space.begin(job, slow, resume) {
            Ok(()) => Ok(space),
            Err(e) => {
                // Pieces that were taken over are worth another try.
                if space.saved.is_empty() {
                    space.abandon();
                }
                Err(e)
            }
        }
    }

    fn begin(&mut self, job: &Value, slow: bool, resume: bool) -> Result<()> {
        if desk::others(&self.output, Some(&self.desk.folder)).iter().any(|f| matches!(f.1, Found::Running)) {
            return Err("Another job is still working in this folder. Wait for it, or use a new folder.".into());
        }
        let old: Vec<(Desk, Vec<Value>)> = left(&self.output, Some(&self.desk.folder)).into_iter().map(|d| {
            let notes = d.notes();
            (d, notes)
        }).collect();
        // A stopped preview has nothing to carry on with, so it only has to be cleared away.
        if old.iter().filter_map(|o| header(&o.1)).any(|h| h["job"] != *job && h["job"]["preview"] != true) {
            return Err("This job folder holds unfinished work for a different file, different settings or a different shot list. Use a new folder.".into());
        }
        self.desk.note(&json!({"job": job, "slow": slow}))?;
        if resume {
            let same: Vec<_> = old.iter().filter(|o| header(&o.1).is_some_and(|h| h["job"] == *job && h["slow"] == slow)).collect();
            while self.take_over(&same)? {}
        }
        for (desk, _) in &old {
            if !desk.holds(std::slice::from_ref(&self.original)) {
                desk.clear();
            }
        }
        Ok(())
    }

    /// Move the next finished piece here, if a stopped attempt has it.
    fn take_over(&mut self, old: &[&(Desk, Vec<Value>)]) -> Result<bool> {
        let next = format!("{:08}.", self.frames());
        for (desk, notes) in old {
            let piece = notes.iter().find_map(|n| Some((n["piece"].as_str()?.to_owned(), n["frames"].as_array()?.clone())).filter(|p: &Piece| p.0.starts_with(&next) && !p.1.is_empty()));
            let Some((name, frames)) = piece.filter(|p| desk.folder.join(&p.0).is_file()) else { continue };
            self.desk.note(&json!({"made": name}))?;
            // It counts as finished only once it is here, because a piece may still have to be made again under this name.
            if rename_new(&desk.folder.join(&name), &self.desk.folder.join(&name)).is_ok() {
                self.save(name, frames)?;
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub fn save(&mut self, name: String, frames: Vec<Value>) -> Result<()> {
        self.desk.note(&json!({"piece": name, "frames": frames}))?;
        self.saved.push((name, frames));
        Ok(())
    }

    pub fn frames(&self) -> usize {
        self.saved.iter().map(|s| s.1.len()).sum()
    }

    /// Clean up once the results have their names. Returns what to say about folders that are still there.
    pub fn finish(self) -> Vec<String> {
        self.desk.clear();
        // A program that outlived a stopped job may have held its files when this one began.
        desk::tidy(&self.output, &[self.original])
    }

    /// Leave nothing of this attempt.
    pub fn abandon(self) {
        self.desk.clear();
    }
}
