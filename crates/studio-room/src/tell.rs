//! The room in plain words. No key, address or serial number ever appears in them.
use crate::{geometry as g, limits::{Links, Wall}, Connection, Frame, Guess, Hold, Limit, Measure, Power, Quat, Registry, RelationKind, Room, Rule, Setting, Step, Thing, Tool, Who, Word, V3};

/// A length for people: "30 cm (12 in)", "2.40 m (7 ft 10 in)".
pub fn length(meters: f64) -> String {
    let inches = (meters / 0.0254).round();
    if meters.abs() < 0.0095 {
        return format!("{} mm", (meters * 1000.0).round().max(1.0));
    }
    if meters.abs() < 0.995 {
        let metric = format!("{} cm", (meters * 100.0).round());
        return if inches < 1.0 { metric } else { format!("{metric} ({inches} in)") };
    }
    let (feet, rest) = ((inches / 12.0).trunc(), inches % 12.0);
    let feet = if rest == 0.0 { format!("{feet} ft") } else { format!("{feet} ft {rest} in") };
    format!("{meters:.2} m ({feet})")
}

fn degrees(angle: f64) -> String {
    let angle = (angle * 10.0).round() / 10.0;
    format!("{angle} {}", if angle == 1.0 { "degree" } else { "degrees" })
}

impl Measure<V3> {
    /// "measured with a tape, within 1 cm"
    pub fn how(&self) -> String {
        how(self, length)
    }
}

impl Measure<f64> {
    /// The same for a length.
    pub fn how(&self) -> String {
        how(self, length)
    }
}

impl Measure<Quat> {
    /// The same for a turn.
    pub fn how(&self) -> String {
        how(self, degrees)
    }
}

fn how<T: Copy>(value: &Measure<T>, plain: fn(f64) -> String) -> String {
    let (start, error) = match value {
        Measure::Unknown { why } => return format!("not known: {why}"),
        Measure::Measured { error, with, .. } => {
            let with = match with {
                Tool::Tape => "a tape",
                Tool::Laser => "a laser",
                Tool::Marker => "a printed marker",
            };
            (format!("measured with {with}"), Some(*error))
        }
        Measure::Typed { error, as_typed, .. } if as_typed.is_empty() => ("typed".into(), *error),
        Measure::Typed { error, as_typed, .. } => (format!("typed as \"{as_typed}\""), *error),
        Measure::Estimated { error, with, .. } => {
            let from = match with {
                Guess::PictureDepth => "from the depth in a picture",
                Guess::PictureSize => "from its size in a picture",
                Guess::WorkedOut => "from other places",
                Guess::ByEye => "by eye",
            };
            (format!("estimated {from}"), *error)
        }
    };
    match error {
        Some(e) => format!("{start}, within {}", plain(e)),
        None => format!("{start}, and nobody knows how exact that is"),
    }
}

fn place(at: V3) -> String {
    let ways = [["right", "left"], ["forward", "back"], ["up", "down"]];
    let parts = at.iter().zip(ways).filter(|(far, _)| far.abs() >= 0.0005);
    let parts: Vec<String> = parts.map(|(far, [plus, minus])| format!("{} {}", length(far.abs()), if *far > 0.0 { plus } else { minus })).collect();
    if parts.is_empty() { "right at that point".into() } else { parts.join(", ") }
}

fn facing(turn: Quat) -> String {
    let to = g::rotate(turn, [0.0, 1.0, 0.0]);
    let (side, tilt) = ((-to[0]).atan2(to[1]).to_degrees(), to[2].clamp(-1.0, 1.0).asin().to_degrees());
    if tilt.abs() > 85.0 {
        return if tilt > 0.0 { "straight up".into() } else { "straight down".into() };
    }
    let level = match side.abs() {
        a if a < 0.5 => "forward".into(),
        a if a > 179.5 => "back".into(),
        a => format!("{} to the {}", degrees(a.round()), if side > 0.0 { "left" } else { "right" }),
    };
    match tilt.round() {
        0.0 => level,
        t => format!("{level} and {} {}", degrees(t.abs()), if t > 0.0 { "up" } else { "down" }),
    }
}

fn setting(word: Word, value: &Setting) -> String {
    match value {
        Setting::Number(_) => format!("{} {value} {}", word.plain(), word.unit().plain()),
        _ => format!("{} {value}", word.plain()),
    }
}

fn hold(what: Hold) -> &'static str {
    match what {
        Hold::At => "place",
        Hold::Turn => "turn",
        Hold::Size => "size",
        Hold::Setting(w) => w.plain(),
    }
}

/// The whole room as text, thing by thing, then its distances and limits.
pub fn tell(room: &Room, devices: &Registry) -> String {
    let count = |n: usize, one: &str| if n == 1 { format!("1 {one}") } else { format!("{n} {one}s") };
    let mut lines = vec![
        format!("{}: {}, {}, {}", room.name(), count(room.things().len(), "thing"), count(room.distances().len(), "taped distance"), count(room.limits().len(), "limit")),
        "Places count from one point on the floor. Forward is where the main camera looks.".into(),
    ];
    for thing in room.things() {
        lines.push(String::new());
        lines.extend(about(room, devices, thing));
    }
    if !room.distances().is_empty() {
        lines.extend([String::new(), "Taped distances".into()]);
        lines.extend(room.compare().into_iter().map(|c| format!("  {}", c.words)));
    }
    if !room.limits().is_empty() {
        lines.extend([String::new(), "Limits".into()]);
        let links = room.links(devices);
        lines.extend(room.limits().iter().flat_map(|l| limit(room, &links, l)).map(|line| format!("  {line}")));
    }
    lines.join("\n") + "\n"
}

fn name(room: &Room, id: crate::Id) -> &str {
    room.thing(id).map_or("something that is gone", |t| &t.name)
}

fn about(room: &Room, devices: &Registry, t: &Thing) -> Vec<String> {
    let role = if t.role.is_empty() { String::new() } else { format!(", {}", t.role) };
    let mut lines = vec![format!("{} ({}{role})", t.name, t.kind.plain())];
    let mut say = |text: String| lines.push(format!("  {text}"));

    if let Some(device) = t.device {
        let part = if t.part.is_empty() { String::new() } else { format!(", {}", t.part) };
        say(match devices.row(device) {
            None => "Device: its device is gone. The place stays.".into(),
            Some(row) => {
                let now = match row.connection() {
                    Connection::Away => "not connected",
                    _ if devices.in_use(device) => "in use",
                    Connection::Unknown => "nobody has looked for it yet",
                    _ => "connected",
                };
                format!("Device: {}{part} ({now})", row.name)
            }
        });
    } else if t.kind.is_light() {
        say("Device: Studio does not remember which light this is.".into());
    } else if t.kind.is_equipment() {
        say("Device: not chosen yet".into());
    }
    let on = t.parent.map_or(String::new(), |p| format!("from {}: ", name(room, p)));
    say(match t.at.value() {
        Some(at) => format!("Place: {on}{}, {}", place(at), t.at.how()),
        None => format!("Place: {}", t.at.how()),
    });
    say(match t.turn.value() {
        Some(turn) => format!("Faces: {}, {}", facing(turn), t.turn.how()),
        None => format!("Faces: {}", t.turn.how()),
    });
    say(match t.size.value() {
        Some([w, d, h]) => format!("Size: {} wide, {} deep, {} high, {}", length(w), length(d), length(h), t.size.how()),
        None => format!("Size: {}", t.size.how()),
    });
    for r in &t.relations {
        let kind = match r.kind {
            RelationKind::AimsAt => "Aims at",
            RelationKind::Lights => "Lights",
            RelationKind::PoweredBy => "Gets its power from",
            RelationKind::BelongsTo => "Belongs to",
        };
        say(format!("{kind} {}", name(room, r.to)));
    }
    if !t.seen_by.is_empty() {
        let cameras: Vec<&str> = t.seen_by.iter().map(|s| name(room, s.camera)).collect();
        say(format!("Seen by {}", cameras.join(", ")));
    }
    if !t.state.is_empty() {
        let kept: Vec<String> = t.state.iter().map(|(w, k)| setting(*w, &k.value)).collect();
        say(format!("When this was saved: {}", kept.join(", ")));
    }
    for c in &t.calibration {
        let only: Vec<String> = c.true_for.iter().map(|(w, v)| setting(*w, v)).collect();
        say(format!("Calibrated: {}{}", c.of, if only.is_empty() { String::new() } else { format!(", only for {}", only.join(", ")) }));
    }
    let off = &t.switches;
    let switches = [
        (!off.shown, "Hidden in the editor"),
        (off.records == Some(false), "Not in the next take"),
        (!off.ai, "The assistant may not change it"),
        (!off.enabled, "Switched off in Studio"),
        (off.power == Some(Power::On), "Should be on"),
        (off.power == Some(Power::Off), "Should be off"),
    ];
    switches.into_iter().filter(|s| s.0).for_each(|s| say(s.1.into()));
    if !t.locks.is_empty() {
        let locks: Vec<&str> = t.locks.iter().map(|l| hold(*l)).collect();
        say(format!("Only you can change: {}", locks.join(", ")));
    }
    room.doubts(t.id).into_iter().for_each(|d| say(format!("In doubt: {d}")));
    lines
}

/// How far a thing can go now, because it or what is in the way was moved after somebody said the limit.
fn left(room: &Room, l: &Limit, wall: &Wall, after: &str, doubt: &str) -> String {
    let (on, way) = (name(room, l.on), &wall.toward);
    let said = if l.by == Who::Person { "you said so" } else { "the assistant noted it" };
    // Up is up, whichever way it faces.
    let faced = !wall.front && way.frame == Frame::Own && way.dir[..2] != [0.0; 2];
    let words = if faced { format!("{}, the way it faced when {said},", way.words) } else { way.words.clone() };
    let Some(left) = wall.left else {
        let since = |id: crate::Id| room.chain(id).into_iter().find(|t| t.moved.max(t.turned) > l.stood.count);
        let moved = since(l.on).or_else(|| room.in_its_way(l).and_then(since)).map_or(String::new(), |t| format!(" {} was moved since then.", t.name));
        return format!("{on} can go {words}{after} but nobody knows how far.{moved}");
    };
    if left.most < 0.01 {
        return format!("{on} cannot go {words} any more{after}{doubt}.");
    }
    let perhaps_none = left.least <= 0.0;
    let far = if perhaps_none { left.most } else { (left.least + left.most) / 2.0 };
    let exact = match left.sure {
        false => ", and nobody knows how exact that is".into(),
        true if perhaps_none => ", and perhaps not at all".into(),
        true => format!(", within {}", length(left.most - far)),
    };
    format!("{on} can go {words} at most {} from where it stands now{after}{exact}{doubt}.", length(far))
}

fn limit(room: &Room, links: &Links, l: &Limit) -> Vec<String> {
    let said = format!("{}{}", l.quote(), if l.active { "" } else { " (switched off)" });
    if let Some(gone) = &l.gone {
        let mut lines = vec![format!("{} was taken out of the room, and this waits for it. {said}", gone.name)];
        let again = links.back.iter().filter(|(limit, _)| *limit == l.id);
        lines.extend(again.map(|(_, id)| format!("  {} is the same device. Does this still count for it?", name(room, *id))));
        return lines;
    }
    let walls = room.walls(links, l);
    let doubt = if walls.iter().any(|w| w.doubt) { ", if everything still stands as saved" } else { "" };
    let after = match &l.rule {
        Rule::Blocked { after, .. } if !after.is_empty() => {
            let turned: Vec<String> = after.iter().map(|(id, to)| format!("{} is turned {}", name(room, *id), facing(*to))).collect();
            format!(" once {}", turned.join(" and "))
        }
        _ => String::new(),
    };
    if walls.iter().any(|w| w.changed) {
        return walls.iter().map(|w| left(room, l, w, &after, doubt)).chain([format!("  {said}")]).collect();
    }
    let on = name(room, l.on);
    let ends = |least: &Option<f64>, most: &Option<f64>, plain: &dyn Fn(f64) -> String| match (least, most) {
        (Some(a), Some(b)) => format!("between {} and {}", plain(*a), plain(*b)),
        (Some(a), None) => format!("at least {}", plain(*a)),
        (None, Some(b)) => format!("at most {}", plain(*b)),
        (None, None) => "anything".into(),
    };
    let rule = match &l.rule {
        Rule::Blocked { toward, clear, .. } => match clear.value().filter(|far| *far > 0.0) {
            Some(far) => format!("{on} can go {} at most {}{after}, {}{doubt}", toward.words, length(far), clear.how()),
            None => format!("{on} cannot go {} at all{after}{doubt}", toward.words),
        },
        Rule::Height { least, most } => format!("{on} can only be {} high{doubt}", ends(least, most, &length)),
        Rule::Range { what, least, most } => {
            let number = |n: f64| format!("{} {}", Setting::Number(n), what.unit().plain());
            format!("{on}: {} only {}", what.plain(), ends(least, most, &number))
        }
        Rule::Fixed { what } => format!("{on}: the {} stays as it is", hold(*what)),
        Rule::NotThis { step } => match step {
            Step::Move { toward, far, .. } => format!("{on}: not {} {}", length(*far), toward.words),
            Step::Turn { to, .. } => format!("{on}: not turned {}", facing(*to)),
            Step::Set { what, to, .. } => format!("{on}: not {}", setting(*what, to)),
        },
    };
    vec![format!("{rule}. {said}")]
}
