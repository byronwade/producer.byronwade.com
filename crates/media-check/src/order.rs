//! Required shots that are not there, and scenes that play in another order than the script.
use crate::{
    clock, edit::{Edit, Label, Seen}, evidence::{moment, Flag, Outcome, Sure}, lines::Place, media::Contents, picture::name,
    script::{find, mark, Script, Wanted}, watch::Watched,
};
use serde_json::json;
use std::{collections::BTreeMap, path::{Path, PathBuf}};

/// "12A/12B" covers both shots.
fn is(label: &Label, w: &Wanted, script: &Script) -> bool {
    let named = label.shot.split(['/', ',', '+', '&']).any(|s| !s.trim().is_empty() && (s.trim() == w.id || (!w.number.is_empty() && mark(s) == mark(&w.number))));
    let elsewhere = find(&script.scenes, &label.scene).zip(w.scene).is_some_and(|(a, b)| a != b);
    named && !elsewhere
}

/// Where the edit shows a listed shot, and when an exact copy of its file stands in for it, that file.
struct Found<'a> { seen: &'a Seen, copy_of: Option<&'a Path> }

/// Finds listed shots in the edit: by name, by file, or by an exact copy of the file under another name.
struct Finder<'a> {
    script: &'a Script,
    edit: &'a Edit,
    /// The files that the edit shows, each with its first place. Several spellings of one path are one file.
    used: BTreeMap<PathBuf, &'a Seen>,
    contents: Contents,
}

/// One spelling for each path, also when its drive is not connected.
fn real(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| if cfg!(windows) { p.to_string_lossy().replace('/', "\\").to_lowercase().into() } else { p.into() })
}

impl<'a> Finder<'a> {
    fn new(script: &'a Script, edit: &'a Edit) -> Self {
        let mut used = BTreeMap::new();
        for s in &edit.seen {
            if let Some(p) = &s.path { used.entry(real(Path::new(p))).or_insert(s); }
        }
        Finder { script, edit, used, contents: Contents::default() }
    }

    /// When it is not there, also the first file that could not be read to look for a copy.
    fn find(&mut self, w: &'a Wanted) -> std::result::Result<Found<'a>, Option<&'a Path>> {
        if let Some(seen) = self.edit.seen.iter().find(|s| is(&s.label, w, self.script)) { return Ok(Found { seen, copy_of: None }) }
        let files: Vec<PathBuf> = w.files.iter().map(|f| real(f)).collect();
        if let Some(seen) = files.iter().find_map(|f| self.used.get(f)) { return Ok(Found { seen, copy_of: None }) }
        let mut unread = None;
        for (listed, file) in w.files.iter().zip(&files) {
            for (path, seen) in &self.used {
                match self.contents.same(file, path) {
                    Some(true) => return Ok(Found { seen, copy_of: Some(listed) }),
                    Some(false) => {}
                    None => { unread.get_or_insert_with(|| seen.path.as_deref().filter(|_| std::fs::File::open(file).is_ok()).map_or(listed.as_path(), Path::new)); }
                }
            }
        }
        Err(unread)
    }
}

pub fn missing(script: &Script, edit: &Edit, watched: &Watched, references: &[Vec<Option<f32>>], flags: &mut Vec<Flag>) -> Outcome {
    let wanted: Vec<usize> = (0..script.shots.len()).filter(|i| script.shots[*i].required).collect();
    if wanted.is_empty() {
        return Outcome::Not(if script.shots.is_empty() { "The script or brief lists no shots." } else { "No shot in the list is marked as required." }.into());
    }
    // Every picture that can be seen counts as used, also one side of a split screen.
    let main: Vec<&Seen> = edit.seen.iter().filter(|s| s.main).collect();
    let named = main.iter().filter(|s| !s.label.shot.is_empty() && !s.label.guessed).count();
    let bare = main.iter().filter(|s| s.label.shot.is_empty()).count();
    let filed = edit.seen.iter().all(|s| s.path.is_some());
    let mut finder = Finder::new(script, edit);
    let found: Vec<_> = wanted.iter().map(|i| finder.find(&script.shots[*i])).collect();
    let (mut checked, mut open, mut copies) = (0, Vec::new(), Vec::new());
    for (n, i) in wanted.iter().enumerate() {
        let w = &script.shots[*i];
        let unread = match &found[n] {
            Ok(f) => {
                checked += 1;
                if let (Some(of), Some(p)) = (f.copy_of, &f.seen.path) { copies.push(format!("{} uses {}, an exact copy of {}.", w.name(), Path::new(p).display(), name(of))) }
                continue;
            }
            Err(unread) => unread,
        };
        let seen: Vec<f32> = references.get(*i).into_iter().flatten().flatten().copied().collect();
        let look = seen.iter().copied().fold(f32::MIN, f32::max);
        if look >= 0.92 {
            checked += 1;
            // Two shots from one camera position look alike. When every clip has a name, the names decide.
            if named == main.len() {
                let at = watched.nearest(*i);
                let like = at.and_then(|t| main.iter().find(|s| s.from <= t && t < s.to));
                flags.push(Flag { check: "missing_shots", sure: Sure::Medium, message: format!("{} is required, and no clip has its name.", w.name()),
                    because: format!("{} looks like its reference picture, so the shot may be there under another name. Shots from one camera position also look like this.", like.map_or("A shot in the edit".into(), |s| format!("The shot at {}, which is named {},", clock(s.from), s.label.shot))),
                    moments: at.map(|t| moment(t, "Looks like the reference picture")).into_iter().collect(),
                    script: json!({"shot": w.id, "number": w.number, "scene": w.scene.map(|s| script.scenes[s].number.clone()), "text": w.text, "line": w.line, "reference": w.references}), measured: json!({"likeness": crate::round(look as f64)}) });
            }
            continue;
        }
        let by_name = named > 0 && bare * 2 <= main.len();
        let by_file = !w.files.is_empty() && filed;
        let by_look = !seen.is_empty() && seen.len() == w.references.len() && look < 0.75;
        // A look-alike that is neither clear nor absent leaves the question open.
        let maybe = !seen.is_empty() && look >= 0.75;
        if !(by_name || by_file || by_look) || (maybe && (!by_file || unread.is_some()) && bare > 0) { open.push(w.name()); continue }
        checked += 1;
        let mut because = Vec::new();
        if by_name { because.push(format!("No clip carries this shot's name. {}", if bare == 0 { "Every shot in the edit has a name.".into() } else { format!("{} no name and could be it.", if bare == 1 { "1 shot in the edit has".into() } else { format!("{bare} shots in the edit have") }) })) }
        if by_file {
            because.push(match unread {
                None => "None of the files listed for it is used, and no file in the edit is an exact copy of one.".into(),
                Some(p) => format!("None of the files listed for it is used by its path. {} could not be read, so nothing shows whether the edit uses a copy.", name(p)),
            });
        }
        if by_look { because.push(format!("Nothing in the edit looks like its reference picture. The nearest frame agrees by {:.0} of 100.", look.max(0.) * 100.)) }
        if maybe { because.push("One part of the edit looks somewhat like its reference picture.".into()) }
        // Moved footage leaves the listed path empty, so a file that cannot be read proves nothing.
        let sure = if by_file && unread.is_some() { if by_look || (by_name && bare == 0) { Sure::Medium } else { Sure::Low } } else if by_file || (by_name && (by_look || (bare == 0 && !maybe))) { Sure::High } else if by_look || bare * 5 <= main.len() { Sure::Medium } else { Sure::Low };
        // Between the listed shots on either side of it.
        let before = found[..n].iter().rev().find_map(|f| f.as_ref().ok()).map(|f| f.seen);
        let after = found[n + 1..].iter().find_map(|f| f.as_ref().ok()).map(|f| f.seen);
        let mut moments: Vec<_> = before.map(|s| moment(s.to - 1.5 / edit.fps, "The listed shot before it ends here")).into_iter().collect();
        moments.extend(after.map(|s| moment(s.from + 0.5 / edit.fps, "The listed shot after it starts here")));
        if by_look { if let Some(t) = watched.nearest(*i) { moments.push(moment(t, "The nearest look-alike in the edit")) } }
        flags.push(Flag { check: "missing_shots", sure, message: format!("{} is required and {} in the edit.", w.name(), if by_file && unread.is_some() { "was not found" } else { "is not" }), because: because.join(" "), moments,
            script: json!({"shot": w.id, "number": w.number, "scene": w.scene.map(|s| script.scenes[s].number.clone()), "text": w.text, "line": w.line}), measured: json!({"shots_without_a_name": bare}) });
    }
    if checked == 0 {
        return Outcome::Not("Nothing says which clip is which shot. Name the shots, list their files, or add a reference picture.".into());
    }
    let doubt = (!open.is_empty()).then(|| format!("Could not tell for {}: {}. Name the clips, list the files or add a reference picture.", crate::plural(open.len(), "shot"), open.iter().take(6).cloned().collect::<Vec<_>>().join("; ")));
    let more = copies.len().saturating_sub(6);
    copies.truncate(6);
    if more > 0 { copies.push(format!("Exact copies are also used for {}.", crate::plural(more, "shot"))) }
    let note: Vec<String> = copies.into_iter().chain(doubt).collect();
    Outcome::Checked { count: checked, note: (!note.is_empty()).then(|| note.join(" ")) }
}

struct Run {
    scene: usize,
    from: f64,
    to: f64,
}

pub fn scenes(script: &Script, edit: &Edit, places: &[Option<Place>], lines_told: bool, flags: &mut Vec<Flag>) -> Outcome {
    if script.scenes.len() < 2 {
        return Outcome::Not("The script has fewer than two scenes.".into());
    }
    let mut runs: Vec<Run> = Vec::new();
    let mut add = |scene: usize, from: f64, to: f64| match runs.last_mut() {
        Some(r) if r.scene == scene => r.to = to,
        _ => runs.push(Run { scene, from, to }),
    };
    let named: Vec<(usize, _)> = edit.shots.iter().filter_map(|s| Some((find(&script.scenes, &s.label.scene)?, s))).collect();
    let by_name = named.len() * 2 >= edit.shots.len() && !named.is_empty();
    if by_name {
        named.iter().for_each(|(scene, s)| add(*scene, s.from, s.to));
    } else {
        // Without names, the lines that are heard say which scene is playing. One line alone can be a stray match.
        let mut heard: Vec<(usize, Place)> = script.lines.iter().zip(places).filter_map(|(l, p)| Some((l.scene?, p.filter(|p| p.share >= 0.7)?))).collect();
        heard.sort_by(|a, b| a.1.from.total_cmp(&b.1.from));
        let mut i = 0;
        while i < heard.len() {
            let n = heard[i..].iter().take_while(|h| h.0 == heard[i].0).count();
            if n >= 2 { add(heard[i].0, heard[i].1.from, heard[i + n - 1].1.to) }
            i += n;
        }
    }
    let kinds: std::collections::HashSet<_> = runs.iter().map(|r| r.scene).collect();
    let mut notes = Vec::new();
    // Scenes that no clip belongs to. A scene whose lines are all gone is told by that check.
    let main: Vec<Option<usize>> = edit.seen.iter().filter(|s| s.main).map(|s| find(&script.scenes, &s.label.scene)).collect();
    let unnamed = main.iter().filter(|s| s.is_none()).count();
    if by_name && unnamed * 5 <= main.len() {
        let gone: Vec<usize> = (0..script.scenes.len()).filter(|i| !edit.seen.iter().any(|s| find(&script.scenes, &s.label.scene) == Some(*i)) && !script.scenes[*i].heading.to_uppercase().contains("OMITTED")).collect();
        let (spoken, silent): (Vec<usize>, Vec<usize>) = gone.into_iter().partition(|i| lines_told && script.lines.iter().filter(|l| l.scene == Some(*i)).count() > 1);
        let names = |v: &[usize]| v.iter().take(8).map(|i| script.scenes[*i].name()).collect::<Vec<_>>().join(", ") + if v.len() > 8 { " and more" } else { "" };
        if let Some(first) = silent.first() {
            let next = runs.iter().filter(|r| r.scene > *first).min_by_key(|r| r.scene);
            let before = runs.iter().filter(|r| r.scene < *first).max_by_key(|r| r.scene);
            let mut moments: Vec<_> = before.map(|r| moment(r.to - 1.5 / edit.fps, format!("{} ends here", capital(&script.scenes[r.scene].name())))).into_iter().collect();
            moments.extend(next.map(|r| moment(r.from + 0.5 / edit.fps, format!("{} starts here", capital(&script.scenes[r.scene].name())))));
            flags.push(Flag { check: "scene_order", sure: if unnamed == 0 { Sure::Medium } else { Sure::Low }, message: format!("No clip belongs to {} of the script.", names(&silent)),
                because: format!("This rests on the scene names given to the clips.{} It may have been cut on purpose.", if unnamed == 0 { String::new() } else { format!(" {} no scene name and could belong to it.", if unnamed == 1 { "1 clip has".into() } else { format!("{unnamed} clips have") }) }),
                moments, script: json!({"scenes": silent.iter().map(|i| script.scenes[*i].number.clone()).collect::<Vec<_>>(), "line": script.scenes[*first].line}), measured: json!(null) });
        }
        if !spoken.is_empty() { notes.push(format!("No clip belongs to {}. See the missing lines.", names(&spoken))) }
    }
    if kinds.len() < 2 && by_name {
        return Outcome::Checked { count: kinds.len(), note: Some([notes, vec!["Only one scene of the script is in the edit, so there is no order to check.".into()]].concat().join(" ")) };
    }
    if kinds.len() < 2 {
        return Outcome::Not("Fewer than two scenes could be recognized. Name the scene of each clip, or add a transcript.".into());
    }
    // The longest part of the edit that follows the script. What is left out is what moved.
    let mut best: Vec<(f64, Option<usize>)> = Vec::with_capacity(runs.len());
    for (i, r) in runs.iter().enumerate() {
        let from = (0..i).filter(|k| runs[*k].scene < r.scene).max_by(|a, b| best[*a].0.total_cmp(&best[*b].0));
        // Every scene counts, and length only settles a tie.
        best.push((1000. + (r.to - r.from).min(600.) / 1000. + from.map_or(0., |k| best[k].0), from));
    }
    let mut at = (0..runs.len()).max_by(|a, b| best[*a].0.total_cmp(&best[*b].0));
    let mut kept = vec![false; runs.len()];
    while let Some(i) = at { kept[i] = true; at = best[i].1 }
    let mut again = 0;
    let mut told = Vec::new();
    for (i, r) in runs.iter().enumerate().filter(|(i, _)| !kept[*i]) {
        if runs.iter().zip(&kept).any(|(o, k)| *k && o.scene == r.scene) { again += 1; continue }
        if script.scenes[r.scene].intercut || told.contains(&r.scene) { continue }
        told.push(r.scene);
        let line = |k: &usize| kept[*k];
        let later = (0..i).rev().filter(line).find(|k| runs[*k].scene > r.scene);
        let sooner = (i + 1..runs.len()).filter(line).find(|k| runs[*k].scene < r.scene);
        let Some(o) = later.or(sooner) else { continue };
        let other = &runs[o];
        let (s, t) = (&script.scenes[r.scene], &script.scenes[other.scene]);
        flags.push(Flag { check: "scene_order", sure: if by_name { Sure::High } else { Sure::Medium },
            message: format!("{} plays {} {}, but the script has it {}.", capital(&s.name()), if later.is_some() { "after" } else { "before" }, t.name(), if later.is_some() { "before" } else { "after" }),
            because: format!("{} The order is certain. Whether it was meant is not: a flashback or an early glimpse looks the same.", if by_name { "This rests on the scene names given to the clips." } else { "The scenes were recognized by their spoken lines." }),
            moments: vec![moment(r.from + 0.5 / edit.fps, format!("{} starts at {}", capital(&s.name()), clock(r.from))), moment(other.from + 0.5 / edit.fps, format!("{} starts at {}", capital(&t.name()), clock(other.from)))],
            script: json!({"scene": s.number, "line": s.line, "other_scene": t.number, "other_line": t.line}), measured: json!(null) });
    }
    if again > 0 { notes.push(format!("Some scenes come back {again} more {}. That is normal when scenes are cut together, so it is not marked.", if again == 1 { "time" } else { "times" })) }
    Outcome::Checked { count: kinds.len(), note: Some(notes.join(" ")).filter(|s| !s.is_empty()) }
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}
