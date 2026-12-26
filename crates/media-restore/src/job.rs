//! The part every job shares: read frames in order, work on them, save short pieces, and
//! carry on from the last finished piece if the job was stopped.
use crate::{
    cuts::{self, Thumb},
    desk::Desk,
    ff,
    frame::Frame,
    known_keys, media_file, number, round,
    own::why,
    space::{was_slow, Piece, Space},
    video::{self, Codec, Source, Style, Writer, MISMATCH},
    Result,
};
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    fs,
    path::Path,
    sync::{mpsc::sync_channel, Arc},
    time::{Instant, UNIX_EPOCH},
};

/// Output frames in each saved piece.
const PIECE: usize = 240;

/// The frames around the one being made.
pub struct View {
    first: usize,
    frames: VecDeque<Arc<Frame>>,
    thumb_first: usize,
    thumbs: VecDeque<Thumb>,
    total: usize,
    /// Changes from a shot list, in order. They replace the detector.
    known: Option<Vec<usize>>,
}

impl View {
    pub fn total(&self) -> usize {
        self.total
    }
    pub fn frame(&self, i: usize) -> &Arc<Frame> {
        &self.frames[i - self.first]
    }
    /// Whether frame `i` starts a new shot.
    pub fn cut(&self, i: usize) -> bool {
        if i == 0 || i >= self.total {
            return i >= self.total;
        }
        if let Some(list) = &self.known {
            return list.binary_search(&i).is_ok();
        }
        let from = i.saturating_sub(cuts::BEFORE).max(self.thumb_first);
        let to = (i + cuts::AFTER + 1).min(self.thumb_first + self.thumbs.len());
        let near: Vec<&Thumb> = (from..to).map(|k| &self.thumbs[k - self.thumb_first]).collect();
        cuts::is_cut(&near, i - from)
    }
    /// Whether two frames belong to one shot.
    pub fn together(&self, a: usize, b: usize) -> bool {
        a < self.total && b < self.total && !(a.min(b) + 1..=a.max(b)).any(|i| self.cut(i))
    }
    /// How different two frames look overall, in 8-bit steps.
    pub fn difference(&self, a: usize, b: usize) -> f32 {
        self.thumbs[a - self.thumb_first].difference(&self.thumbs[b - self.thumb_first])
    }
    pub fn blank(&self, i: usize) -> bool {
        self.thumbs[i - self.thumb_first].blank()
    }
    pub fn fade(&self, a: usize, b: usize) -> Option<(f32, f32)> {
        self.thumbs[a - self.thumb_first].fade(&self.thumbs[b - self.thumb_first])
    }
    /// Whether frame `i` only repeats the one before it.
    pub fn held(&self, i: usize) -> bool {
        i > 0 && i < self.total && self.thumbs[i - 1 - self.thumb_first].peak(&self.thumbs[i - self.thumb_first]) < 0.7
    }
}

pub trait Work: Send {
    /// Frames needed before and after the current one.
    fn reach(&self) -> (usize, usize);
    /// Make one output frame from source frame `i`, or from `part` of the way to the next one.
    /// The note is kept with the frame and comes back at the end.
    fn make(&mut self, view: &View, i: usize, part: f64) -> Result<(Frame, Value)>;
}

/// Settings every job understands.
pub struct Common {
    pub codec: Codec,
    pub quality: f64,
    pub threads: usize,
    pub preview: Option<(f64, f64)>,
    known: Option<Vec<f64>>,
}

const SHARED: [&str; 6] = ["file", "codec", "quality", "threads", "preview", "shots"];

impl Common {
    pub fn read(config: &Value, src: &Source, own: &[&str]) -> Result<Common> {
        known_keys(config, &[&SHARED, own].concat())?;
        let p = &config["preview"];
        let preview = if p.is_null() {
            None
        } else {
            if !p.is_object() {
                return Err("preview needs a time, such as {\"at\": 12.5}".into());
            }
            known_keys(p, &["at", "seconds"])?;
            if p["at"].is_null() {
                return Err("Choose a moment to preview".into());
            }
            let at = number(p, "at", 0., 0., 1e7)?;
            if at >= src.duration() {
                return Err("The chosen moment is past the end of the video".into());
            }
            Some((at, number(p, "seconds", 1., 0., 20.)?))
        };
        let known = if config["shots"].is_null() {
            None
        } else {
            let text = fs::read_to_string(media_file(&config["shots"])?).map_err(|e| format!("Cannot read the shot list. {}", why(&e)))?;
            let shots: Value = serde_json::from_str(&text).map_err(|_| "The shot list cannot be read")?;
            Some(joins(&shots)?)
        };
        Ok(Common {
            codec: Codec::pick(&config["codec"], src.layout.depth)?,
            quality: number(config, "quality", 14., 0., 40.)?,
            threads: number(config, "threads", 4., 1., 64.)? as usize,
            preview,
            known,
        })
    }
    pub fn style(&self, src: &Source) -> Style {
        Style { layout: src.layout, tags: src.tags.clone(), codec: self.codec, quality: self.quality, threads: self.threads, rate: src.rate }
    }
}

/// Every time at which the picture changes. "joins" has each separate change. A list without it has one
/// mark for each change of shot, and a fade there can be two jumps with black between them. So both ends
/// of a change count, not its middle.
fn joins(shots: &Value) -> Result<Vec<f64>> {
    let all = shots["joins"].as_array();
    let list = all.or(shots["boundaries"].as_array()).ok_or("The shot list has no boundaries")?;
    let mut times = Vec::new();
    for b in list.iter().filter(|b| all.is_some() || b["type"] == "cut" || b["type"] == "fade") {
        match (b["start"].as_f64(), b["end"].as_f64()) {
            (Some(start), Some(end)) => times.extend([start, end]),
            _ => times.push(b["time"].as_f64().ok_or("The shot list has a change without a time")?),
        }
    }
    times.sort_by(f64::total_cmp);
    times.dedup();
    Ok(times)
}

/// What to make: for each output frame, its place in the source and its time.
pub struct Plan {
    pub outputs: Vec<(usize, f64)>,
    pub times: Vec<i64>,
    pub gap: i64,
    pub style: Style,
    pub sound: bool,
    pub name: &'static str,
}

impl Plan {
    /// One frame out for each frame in, at the same times.
    pub fn same(src: &Source, style: Style, name: &'static str) -> Plan {
        Plan { outputs: (0..src.len()).map(|i| (i, 0.)).collect(), times: src.times.clone(), gap: src.last_gap(), style, sound: true, name }
    }
}

pub struct Done {
    pub fields: Value,
    /// One note for each output frame, in order.
    pub notes: Vec<Value>,
    /// First output frame made. Not zero for a preview.
    pub first: usize,
}

/// Open the file, and open it again the slow way if its index proves wrong.
pub fn with_source(folder: &Path, config: &Value, run: impl Fn(&Source) -> Result<Value>) -> Result<Value> {
    let path = media_file(&config["file"])?;
    if was_slow(folder) {
        return run(&Source::open(&path, true)?);
    }
    let quick = Source::open(&path, false)?;
    match run(&quick) {
        Err(e) if e == MISMATCH => {
            let mut slow = Source::open(&path, true)?;
            if slow.len() < quick.len() {
                slow.notes.push(format!("{} frames of the original cannot be read, so they are missing here.", quick.len() - slow.len()));
            }
            run(&slow)
        }
        other => other,
    }
}

fn stamp(path: &Path) -> Result<(u64, u64)> {
    let m = path.metadata().map_err(|e| format!("Cannot read the original. {}", why(&e)))?;
    Ok((m.len(), m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as u64)))
}

fn tool_version() -> String {
    let out = ff::command("ffmpeg").arg("-version").output();
    out.ok().and_then(|o| Some(String::from_utf8_lossy(&o.stdout).lines().next()?.to_owned())).unwrap_or_default()
}

pub fn run(folder: &Path, config: &Value, src: &Source, common: &Common, plan: &Plan, work: &mut dyn Work) -> Result<Done> {
    let before = stamp(&src.path)?;
    let look = common.preview.is_some();
    let mut finals = vec![video::result_name(src, plan)];
    if look {
        finals = vec!["before.png".into(), "after.png".into(), format!("preview.{}", plan.style.codec.ending())];
    }
    // The changes themselves, because the list may be edited between two runs.
    let id = json!({"name": plan.name, "preview": look, "version": env!("CARGO_PKG_VERSION"), "ffmpeg": tool_version(), "bytes": before.0, "modified_ms": before.1, "settings": config, "cuts": common.known});
    let mut space = Space::open(folder, &id, src.slow, &finals, !look, &src.path)?;
    let mut done = work_in(&mut space, folder, src, common, plan, work, &finals, before);
    // Finished pieces are kept for the next try. Without any, there is nothing worth keeping.
    match &mut done {
        Ok(done) => {
            let left = space.finish();
            done.fields["notes"].as_array_mut().unwrap().extend(left.into_iter().map(Value::from));
        }
        Err(_) if look || space.saved.is_empty() => space.abandon(),
        Err(_) => {}
    }
    done
}

#[allow(clippy::too_many_arguments)]
fn work_in(space: &mut Space, folder: &Path, src: &Source, common: &Common, plan: &Plan, work: &mut dyn Work, finals: &[String], before: (u64, u64)) -> Result<Done> {
    let clock = Instant::now();
    let (mut from, mut to) = (0, plan.outputs.len());
    let moment = |t: f64| plan.times.partition_point(|v| (*v - plan.times[0]) as f64 / (plan.style.rate as f64) < t - 1e-6);
    if let Some((at, long)) = common.preview {
        from = moment(at).min(to - 1);
        to = moment(at + long).clamp(from + 1, to);
    }
    // Shot lists count from the start of the file, which is not always zero and may be sound.
    let known: Option<Vec<usize>> = common.known.as_ref().map(|list| {
        list.iter().map(|t| src.times.partition_point(|v| *v as f64 / (src.rate as f64) - src.start() < t - 0.004)).filter(|i| *i > 0).collect()
    });
    let resumed = space.frames();
    let start = from + resumed;
    let desk = space.desk.clone();
    video::trial(&plan.style, &desk)?;
    // Also shows how long small programs take to start now.
    let trial = clock.elapsed().as_secs_f64();
    let mut pace = Pace::default();
    let mut told = 0.;
    if start < to {
        make(&desk, src, common, plan, work, known, start, to, &mut |made, piece| {
            let now = clock.elapsed().as_secs_f64();
            let saved = piece.is_some();
            if let Some((name, frames)) = piece {
                space.save(name, frames)?;
            } else {
                pace.frame(now);
            }
            // Often enough to follow a computer that gets busier.
            if saved || now - told > 2. {
                told = now;
                let left = pace.each().map(|each| round(each * (to - start - made) as f64 + trial));
                eprintln!("{}", json!({"done": space.frames(), "made": resumed + made, "of": to - from, "seconds": round(now), "seconds_left": left}));
            }
            Ok(())
        })?;
    }
    if stamp(&src.path)? != before {
        return Err("The original changed while it was being read. Try again.".into());
    }
    let mut notes = src.notes.clone();
    let layout = plan.style.layout;
    let upright = if src.tags.turn.sideways() { [layout.h, layout.w] } else { [layout.w, layout.h] };
    let saved_all = clock.elapsed().as_secs_f64();
    let mut fields = json!({
        "source": src.path, "source_frames": src.len(), "duration": round(src.duration()),
        "size": [layout.w, layout.h], "upright_size": upright, "bit_depth": layout.depth,
        "codec": format!("{:?}", plan.style.codec).to_lowercase(), "original_preserved": true,
    });
    if common.preview.is_some() {
        let clip = video::turned(&plan.style, &space.saved[0].0, &desk)?;
        desk.publish(folder, &[(&finals[0], &finals[0]), (&finals[1], &finals[1]), (&clip, &finals[2])])?;
        fields["preview"] = json!({"at": round((plan.times[from] - plan.times[0]) as f64 / plan.style.rate as f64), "frames": to - from,
            "clip": folder.join(&finals[2]), "before": folder.join(&finals[0]), "after": folder.join(&finals[1])});
        notes.push("The preview clip has no sound.".into());
        let whole = pace.whole(saved_all, plan.outputs.len(), trial);
        fields["full_job_seconds"] = json!(whole.map(f64::ceil));
        notes.push(match whole {
            Some(s) => format!("At the speed of this preview the whole video would take {}. This is a rough guess. It changes with how busy this computer is and with what the rest of the video shows. The time left is measured again while the whole video is made.", spoken(s)),
            None => "This preview is too short to say how long the whole video would take.".into(),
        });
    } else {
        let pieces: Vec<(&str, usize)> = space.saved.iter().map(|s| (s.0.as_str(), s.1.len())).collect();
        let joined = video::join(src, plan, &pieces, &desk, &finals[0])?;
        desk.publish(folder, &[(&finals[0], &finals[0])])?;
        fields["output"] = json!(folder.join(&finals[0]));
        fields["frames"] = json!(plan.outputs.len());
        fields["frame_times_checked"] = json!(true);
        fields["sound_tracks"] = json!(joined.sounds);
        fields["resumed_frames"] = json!(resumed);
        notes.extend(joined.notes);
    }
    let took = clock.elapsed().as_secs_f64();
    fields["seconds"] = json!(round(took));
    fields["frames_per_second"] = json!(round((to - start) as f64 / took.max(0.001)));
    fields["notes"] = json!(notes);
    Ok(Done { fields, notes: space.saved.iter().flat_map(|s| s.1.clone()).collect(), first: from })
}

fn spoken(seconds: f64) -> String {
    match seconds {
        s if s < 90. => format!("about {} seconds", s.ceil()),
        s if s < 5400. => format!("about {} minutes", (s / 60.).round()),
        s => format!("about {:.1} hours", s / 3600.),
    }
}

/// When each frame of this run was done, in seconds from its start.
#[derive(Default)]
struct Pace(Vec<f64>);

impl Pace {
    fn frame(&mut self, at: f64) {
        self.0.push(at);
    }
    /// Seconds for one frame lately: over the newer half, so that a computer that gets busier is noticed.
    fn each(&self) -> Option<f64> {
        let n = self.0.len();
        let steps = (n / 2).max(4);
        (n > steps).then(|| (self.0[n - 1] - self.0[n - 1 - steps]) / steps as f64)
    }
    /// Seconds for a whole video of `frames`, after a preview that was saved at `end`. The first frame waits for
    /// everything to open, which happens once. Joining and checking start as many programs as the `trial` did.
    fn whole(&self, end: f64, frames: usize, trial: f64) -> Option<f64> {
        let first = self.0.first()?;
        let each = (end - first) / (self.0.len() - 1) as f64;
        self.each().map(|_| first + each * (frames - 1) as f64 + trial)
    }
}

/// Make the frames from `start` to `to`. `tell` hears of every frame, and of every piece that was saved.
#[allow(clippy::too_many_arguments)]
fn make(desk: &Desk, src: &Source, common: &Common, plan: &Plan, work: &mut dyn Work, known: Option<Vec<usize>>, start: usize, to: usize,
    tell: &mut dyn FnMut(usize, Option<Piece>) -> Result<()>) -> Result<()> {
    let (behind, ahead) = work.reach();
    let ahead = ahead + cuts::AFTER;
    let first = plan.outputs[start].0.saturating_sub(behind + cuts::BEFORE);
    let last = (plan.outputs[to - 1].0 + ahead).min(src.len() - 1);
    let unit = src.layout.unit();
    std::thread::scope(|s| {
        // Reading, working and saving overlap. Short queues keep memory flat.
        let (send, frames) = sync_channel::<Result<(Arc<Frame>, Thumb)>>(3);
        s.spawn(move || {
            let mut reader = match src.read(first, common.threads.min(4)) {
                Ok(r) => r,
                Err(e) => return drop(send.send(Err(e))),
            };
            for _ in first..=last {
                let next = reader.next(&src.times).map(|f| {
                    let thumb = Thumb::new(&f, unit);
                    (Arc::new(f), thumb)
                });
                let stop = next.is_err();
                if send.send(next).is_err() || stop {
                    return;
                }
            }
        });
        let preview = common.preview.is_some();
        let (give, ready) = sync_channel::<(usize, Frame, Value)>(3);
        let (finished, pieces) = sync_channel::<Result<Piece>>(100_000);
        s.spawn(move || {
            let save = || -> Result<()> {
                let mut at = start;
                while at < to {
                    let end = if preview { to } else { ((at / PIECE + 1) * PIECE).min(to) };
                    let name = format!("{at:08}.{}", plan.style.codec.ending());
                    let piece = desk.file(&name)?;
                    let gap = if end < plan.times.len() { plan.times[end] - plan.times[end - 1] } else { plan.gap };
                    let mut writer = Writer::start(&plan.style, &piece, &plan.times[at..end], gap)?;
                    let mut list = Vec::new();
                    for _ in at..end {
                        let Ok((_, frame, note)) = ready.recv() else {
                            return Ok(());
                        };
                        writer.push(&plan.style.layout, &frame)?;
                        list.push(note);
                    }
                    writer.finish()?;
                    let _ = finished.send(Ok((name, list)));
                    at = end;
                }
                Ok(())
            };
            if let Err(e) = save() {
                let _ = finished.send(Err(e));
            }
        });
        let mut view = View { first, frames: VecDeque::new(), thumb_first: first, thumbs: VecDeque::new(), total: src.len(), known };
        for k in start..to {
            let (i, part) = plan.outputs[k];
            while view.first + view.frames.len() <= (i + ahead).min(src.len() - 1) {
                let (frame, thumb) = frames.recv().map_err(|_| "Reading stopped early")??;
                view.frames.push_back(frame);
                view.thumbs.push_back(thumb);
            }
            while view.first + behind < i {
                view.frames.pop_front();
                view.first += 1;
            }
            while view.thumb_first + behind + cuts::BEFORE < i {
                view.thumbs.pop_front();
                view.thumb_first += 1;
            }
            let (frame, note) = work.make(&view, i, part)?;
            if preview && k == start {
                let style = Style { layout: src.layout, tags: src.tags.clone(), ..common.style(src) };
                for (style, frame, name) in [(&style, &**view.frame(i), "before.png"), (&plan.style, &frame, "after.png")] {
                    video::still(style, frame, desk, name)?;
                }
            }
            if give.send((k, frame, note)).is_err() {
                break;
            }
            tell(k - start + 1, None)?;
            for piece in pieces.try_iter() {
                tell(k - start + 1, Some(piece?))?;
            }
        }
        drop(give);
        drop(frames);
        for piece in pieces {
            tell(to - start, Some(piece?))?;
        }
        Ok(())
    })
}

/// Tags for a result of another size, where nothing else changes.
pub fn sized(style: Style, w: usize, h: usize) -> Style {
    let layout = crate::frame::Layout { w, h, ..style.layout };
    Style { layout, ..style }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_time_left_follows_a_computer_that_gets_busier() {
        let (mut pace, mut now) = (Pace::default(), 3.);
        for i in 0..4 {
            pace.frame(now + i as f64);
        }
        // Too few to tell.
        assert!(pace.each().is_none() && pace.whole(6., 100, 1.).is_none());
        for i in 4..20 {
            pace.frame(now + i as f64);
        }
        assert!((pace.each().unwrap() - 1.).abs() < 1e-9);
        // The first frame at 3, then 99 more, the last bits of the encoder, and joining.
        assert!((pace.whole(22. + 1.9, 100, 2.).unwrap() - (3. + 1.1 * 99. + 2.)).abs() < 1e-9);
        // Every frame takes three times as long from here. The average of all frames would still say 2.
        now += 19.;
        for i in 1..=20 {
            pace.frame(now + 3. * i as f64);
        }
        assert!((pace.each().unwrap() - 3.).abs() < 1e-9);
    }

    /// A dip to black made of two jumps is one mark for people. Its middle is black and nothing changes there.
    #[test]
    fn every_change_in_a_shot_list_is_a_join() {
        let mark = |kind: &str, start: f64, end: f64| json!({"type": kind, "time": (start + end) / 2., "start": start, "end": end});
        let boundaries = json!([mark("fade", 1., 1.4), mark("dissolve", 2., 3.), mark("cut", 4., 4.)]);
        assert_eq!(joins(&json!({"boundaries": boundaries})).unwrap(), [1., 1.4, 4.]);
        // The separate changes win, whatever their kind, and a list by hand may be out of order.
        let separate = json!([mark("cut", 1.4, 1.4), mark("cut", 1., 1.), mark("dissolve", 2., 3.), {"type": "cut", "time": 0.5}]);
        assert_eq!(joins(&json!({"boundaries": boundaries, "joins": separate})).unwrap(), [0.5, 1., 1.4, 2., 3.]);
        assert_eq!(joins(&json!({"boundaries": boundaries, "joins": []})).unwrap(), [0f64; 0]);
        assert!(joins(&json!({"boundaries": [{"type": "cut"}]})).is_err() && joins(&json!({})).is_err());
    }
}
