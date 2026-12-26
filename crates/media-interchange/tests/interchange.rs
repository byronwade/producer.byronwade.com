use media_interchange::{
    model::{Clip, Item, Kind, Marker, Media, Report, Timeline, Track, Transition},
    read,
    time::{Rate, Time},
    write, Format, Options, JOBS,
};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const ALL: [Format; 4] = [Format::Otio, Format::Edl, Format::Fcp7, Format::Fcpxml];
const NTSC: Rate = Rate { num: 30000, den: 1001 };

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)
}

fn load(name: &str) -> (Timeline, Report) {
    let options = Options { rate: name.ends_with("edl").then_some(NTSC), ..Default::default() };
    let (_, line, report) = read(&std::fs::read(fixture(name)).unwrap(), &options).unwrap_or_else(|e| panic!("{name}: {e}"));
    (line, report)
}

fn again(line: &Timeline, format: Format) -> (Timeline, Report, String) {
    let (text, report) = write(line, format).unwrap();
    let options = Options { rate: Some(line.rate), start: Some(line.timecode(0)).filter(|_| format == Format::Edl), ..Default::default() };
    let (found, back, _) = read(text.as_bytes(), &options).unwrap_or_else(|e| panic!("{}: {e}\n{text}", format.name()));
    assert_eq!(found, format);
    (back, report, text)
}

/// Name, position, length, source frame at the timeline rate, speed.
type Row = (String, i64, i64, i64, (i128, i128));

fn rows(t: &Track, rate: Rate) -> Vec<Row> {
    let clips = t.placed().filter_map(|(_, at, i)| i.clip().map(|c| (at, c)));
    clips.map(|(at, c)| (c.name.clone(), at, c.duration, rate.frames(c.source).unwrap().0, (c.speed.num, c.speed.den))).collect()
}

fn row(name: &str, at: i64, length: i64, source: i64, speed: i128) -> Row {
    (name.into(), at, length, source, (speed, 1))
}

fn cuts(t: &Track) -> Vec<(i64, i64, i64)> {
    t.placed().filter_map(|(_, at, i)| i.transition().map(|t| (at, t.before, t.after))).collect()
}

#[test]
fn the_same_cut_by_hand_in_four_formats() {
    for name in ["cut.otio", "cut.xml", "cut.fcpxml", "cut.edl"] {
        let (line, _) = load(name);
        assert_eq!((line.rate, line.start), (NTSC, 107892), "{name}");
        assert_eq!(line.name, "Cut & テスト");
        let edl = name == "cut.edl";
        let video: Vec<_> = line.tracks.iter().filter(|t| t.kind == Kind::Video).collect();
        // An EDL dissolve starts at its cut, ten frames earlier.
        let main = if edl {
            vec![row("Opening", 0, 90, 215834, 1), row("Street 日本", 90, 160, 190, 1), row("Fast", 300, 50, 216784, 2)]
        } else {
            vec![row("Opening", 0, 100, 215834, 1), row("Street 日本", 100, 150, 200, 1), row("Fast", 300, 50, 216784, 2)]
        };
        assert_eq!(rows(video[0], NTSC), main, "{name}");
        assert_eq!(cuts(video[0]), if edl { vec![(90, 0, 20)] } else { vec![(100, 10, 10)] }, "{name}");
        if !edl {
            assert_eq!(rows(video[1], NTSC), [row("Overlay", 20, 60, 500, 1)], "{name}");
        }
        let sound = line.tracks.iter().find(|t| t.kind == Kind::Audio).unwrap();
        assert_eq!(rows(sound, NTSC)[0], row("Opening", 0, 100, 215834, 1), "{name}");
        let opening = line.clips().next().unwrap();
        assert_eq!((opening.markers[0].name.as_str(), opening.markers[0].at), ("Lächeln", 10), "{name}");
        let path = line.media[opening.media.unwrap()].path.as_deref();
        assert_eq!(path, Some("C:\\Müller & Søn\\Take 1.mov"), "{name}");
        assert!(line.drop, "{name}");
        assert_eq!(line.media.len(), 2, "{name}");
    }
}

#[test]
fn clean_cuts_report_no_losses() {
    for name in ["cut.otio", "cut.xml", "cut.fcpxml", "cut.edl"] {
        let (_, report) = load(name);
        let lost: Vec<_> = report.entries.iter().filter(|e| matches!(e.action, "dropped" | "simplified")).collect();
        assert!(lost.is_empty(), "{name}: {lost:#?}");
    }
}

#[test]
fn every_fixture_survives_every_format() {
    for name in ["cut.otio", "cut.xml", "cut.fcpxml"] {
        let (line, _) = load(name);
        for format in [Format::Otio, Format::Fcp7, Format::Fcpxml] {
            let (back, _, text) = again(&line, format);
            assert_eq!((back.rate, back.start, &back.name), (line.rate, line.start, &line.name));
            assert_eq!(back.tracks.len(), line.tracks.len(), "{name} to {}\n{text}", format.name());
            for (a, b) in line.tracks.iter().zip(&back.tracks) {
                assert_eq!(rows(a, NTSC), rows(b, NTSC), "{name} to {}", format.name());
                assert_eq!(cuts(a), cuts(b), "{name} to {}", format.name());
            }
            assert_eq!(back.media.iter().map(|m| &m.path).collect::<Vec<_>>(), line.media.iter().map(|m| &m.path).collect::<Vec<_>>());
        }
        let (back, report, _) = again(&line, Format::Edl);
        assert_eq!(rows(&back.tracks[0], NTSC), rows(&load("cut.edl").0.tracks[0], NTSC), "{name} to edl");
        assert!(report.has("dropped", "video track 2"));
        assert!(report.has("simplified", "cut moved 10 frames"));
        let lost = report.entries.iter().find(|e| e.what.contains("video track 2")).unwrap();
        assert_eq!((lost.clip.as_str(), lost.timecode.as_str()), ("Overlay", "01:00:00;20"));
    }
}

/// Everything the model can hold.
fn rich(rate: Rate, drop: bool) -> Timeline {
    let mut line = Timeline::new("Rich <&> \"test\"", rate);
    line.drop = drop;
    line.start = rate.day(drop) / 24;
    line.size = Some((3840, 2160));
    let media = |name: &str, start: i64| Media {
        name: name.into(),
        path: Some(format!("D:\\Shots 100%\\{name}")),
        reel: Some(format!("{} card one", &name[..4])),
        start: Some(rate.time(start)),
        duration: Some(rate.time(9000)),
        rate: Some(rate),
        drop,
        video: true,
        audio: true,
        size: Some((3840, 2160)),
        channels: Some(8),
    };
    line.media = vec![media("A001 été.mov", 50000), media("B002 क.mov", 0)];
    let clip = |name: &str, m: usize, at: i64, n: i64| Clip::new(name, Some(m), line.media[m].start.unwrap() + rate.time(at), n);
    let mut linked = clip("linked", 0, 100, 61);
    linked.link = Some(7);
    linked.markers.push(Marker { name: "beat".into(), note: "on & off".into(), color: "BLUE".into(), at: 5, duration: 12 });
    let mut slow = clip("slow", 1, 300, 80);
    slow.speed = Time::new(1, 2);
    let mut back = clip("reverse", 1, 1000, 40);
    back.speed = Time::new(-1, 1);
    let mut off = clip("disabled", 0, 2000, 33);
    off.enabled = false;
    let wipe = Transition { name: "Clock Wipe".into(), dissolve: false, before: 3, after: 9 };
    let fade = |before, after| Item::Transition(Transition { name: "Cross Dissolve".into(), dissolve: true, before, after });
    let mut sound = linked.clone();
    (sound.markers, sound.channel) = (vec![], Some(2));
    let track = |kind, items| Track { items, ..Track::new(kind) };
    line.tracks = vec![
        track(Kind::Video, vec![fade(0, 15), Item::Clip(linked), fade(12, 13), Item::Clip(slow), Item::Gap(20), Item::Clip(back), Item::Transition(wipe), Item::Clip(off)]),
        track(Kind::Video, vec![Item::Gap(30), Item::Clip(clip("upper", 1, 4000, 50))]),
        track(Kind::Audio, vec![Item::Clip(sound), Item::Gap(9), Item::Clip(clip("music", 1, 0, 100))]),
    ];
    line.markers.push(Marker { name: "act two".into(), at: 150, ..Default::default() });
    line
}

#[test]
fn otio_keeps_the_whole_model() {
    for (rate, drop) in [(NTSC, true), (Rate::ntsc(60, true), true), (Rate::ntsc(24, true), false), (Rate::new(25, 1), false)] {
        let mut line = rich(rate, drop);
        line.markers[0].color = "GREEN".into();
        let (back, report, _) = again(&line, Format::Otio);
        assert_eq!(back, line);
        assert!(!report.has("dropped", "") && !report.has("simplified", ""));
    }
}

#[test]
fn rich_timelines_keep_edits_and_report_the_rest() {
    for (rate, drop) in [(NTSC, true), (Rate::ntsc(60, true), true), (Rate::ntsc(24, true), false), (Rate::new(25, 1), false)] {
        let line = rich(rate, drop);
        for format in [Format::Fcp7, Format::Fcpxml] {
            let (back, report, _) = again(&line, format);
            for (i, (a, b)) in line.tracks.iter().zip(&back.tracks).enumerate() {
                let mut want = rows(a, rate);
                if (format, i) == (Format::Fcp7, 0) {
                    // The uneven wipe (3 before, 9 after) is centered, which moves its cut 3 frames later.
                    want[2] = row("reverse", 161, 43, 997, -1);
                    want[3] = row("disabled", 204, 30, 52003, 1);
                    want[3].3 = rate.frames(line.media[0].start.unwrap()).unwrap().0 + 2003;
                }
                assert_eq!(want, rows(b, rate), "{}", format.name());
                let on = |t: &Track| t.items.iter().filter_map(Item::clip).map(|c| c.enabled).collect::<Vec<_>>();
                assert_eq!(on(a), on(b));
            }
            assert_eq!((back.start, back.drop, back.size), (line.start, drop, line.size));
            assert_eq!(back.media[0].path, line.media[0].path);
            assert_eq!(back.media[0].start, line.media[0].start);
            assert!(report.has("kept", "3 of 3 transitions") && report.has("kept", "2 of 2 markers"));
            assert_eq!(report.has("simplified", "no uneven transitions"), format == Format::Fcp7);
            assert!(report.has("simplified", "Clock Wipe") && report.has("dropped", "Marker colors"), "{:#?}", report.entries);
        }
        let (back, _, _) = again(&line, Format::Fcp7);
        assert_eq!(back.markers, line.markers);
        assert_eq!(cuts(&back.tracks[0]), [(0, 0, 15), (61, 12, 13), (204, 6, 6)]);
        let links: Vec<_> = back.clips().filter(|c| c.link.is_some()).map(|c| c.name.as_str()).collect();
        assert_eq!(links, ["linked", "linked"]);
        let (back, _, _) = again(&line, Format::Fcpxml);
        assert_eq!(cuts(&back.tracks[0]), cuts(&line.tracks[0]));
        let marks: Vec<_> = back.tracks[0].placed().filter_map(|(_, at, i)| Some((at, i.clip()?))).flat_map(|(at, c)| c.markers.iter().map(move |m| at + m.at)).chain(back.markers.iter().map(|m| m.at)).collect();
        assert_eq!(marks, [5, 150]);
        let (_, report, text) = again(&line, Format::Edl);
        for (action, words) in [("dropped", "turned off"), ("dropped", "video track 2"), ("simplified", "Clock Wipe"), ("dropped", "Links"), ("dropped", "act two"), ("note", "reversed"), ("simplified", "Reel names")] {
            assert!(report.has(action, words), "{action} {words}: {:#?}\n{text}", report.entries);
        }
    }
}

#[test]
fn edl_keeps_the_picture_under_dissolves() {
    // The source frame shown at any moment must be the same before and after.
    let shown = |t: &Track, rate: Rate, f: i64| {
        t.placed().find_map(|(_, at, i)| i.clip().filter(|c| (at..at + c.duration).contains(&f)).map(|c| {
            let into = if c.speed.num < 0 { c.duration - 1 - (f - at) } else { f - at };
            rate.frames(c.source + rate.time(into) * c.speed.abs()).unwrap().0
        }))
    };
    for (rate, drop) in [(NTSC, true), (Rate::ntsc(60, true), true), (Rate::ntsc(24, true), false), (Rate::new(25, 1), false)] {
        let line = rich(rate, drop);
        let (back, _, text) = again(&line, Format::Edl);
        assert_eq!((back.start, back.drop), (line.start, drop));
        for f in (0..49).chain(74..141).chain(161..198) {
            assert_eq!(shown(&line.tracks[0], rate, f), shown(&back.tracks[0], rate, f), "{} frame {f}\n{text}", rate.label());
        }
    }
}

#[test]
fn an_edl_fade_out_keeps_its_last_frames() {
    let mut line = rich(NTSC, true);
    line.tracks.truncate(1);
    line.tracks[0].items.truncate(2);
    line.tracks[0].items.push(Item::Transition(Transition { name: "Fade".into(), dissolve: true, before: 20, after: 0 }));
    let (back, _, _) = again(&line, Format::Edl);
    assert_eq!(back.length(), 61);
    assert_eq!(cuts(&back.tracks[0]), [(0, 0, 15), (41, 0, 20)]);
    let (again7, _, _) = again(&back, Format::Fcp7);
    assert_eq!(cuts(&again7.tracks[0])[0], (0, 0, 15));
}

#[test]
fn unsupported_things_are_named_with_clip_and_timecode() {
    let find = |r: &Report, action: &str, words: &str| {
        let e = r.entries.iter().find(|e| e.action == action && e.what.contains(words));
        e.map(|e| (e.clip.clone(), e.timecode.clone())).unwrap_or_else(|| panic!("no {action} {words}: {:#?}", r.entries))
    };
    let at = |c: &str, t: &str| (c.to_string(), t.to_string());
    let (line, r) = load("extras.xml");
    assert_eq!(find(&r, "dropped", "title or generator \"Text\""), at("Lower third", "10:00:00:00"));
    assert_eq!(find(&r, "dropped", "nested sequence"), at("Nested scene", "10:00:02:00"));
    assert_eq!(find(&r, "dropped", "Lumetri Color"), at("Graded", "10:00:04:00"));
    assert_eq!(find(&r, "dropped", "compositemode"), at("Graded", "10:00:04:00"));
    assert_eq!(find(&r, "note", "Runs at 23.976 fps in a 25 fps timeline").0, "Graded");
    assert!(r.has("dropped", "\"Old cut\""));
    assert_eq!(rows(&line.tracks[0], line.rate).iter().map(|r| (r.1, r.2)).collect::<Vec<_>>(), [(0, 50), (50, 50), (100, 100)]);
    assert_eq!(find(&r, "dropped", "anamorphic"), at("Hidden", "10:00:00:00"));
    assert!(r.has("dropped", "1 library clips"));
    assert_eq!((line.tracks[1].name.as_str(), line.tracks[1].enabled), ("Alt", false));
    let (back, _, _) = again(&line, Format::Fcp7);
    assert!(!back.tracks[1].enabled);
    let (_, edl) = write(&line, Format::Edl).unwrap();
    assert_eq!(find(&edl, "dropped", "track that is turned off").0, "Hidden");
    let (back, _, _) = again(&line, Format::Fcpxml);
    assert!(!back.clips().find(|c| c.name == "Hidden").unwrap().enabled);
    let (line, r) = load("extras.fcpxml");
    assert!(r.has("dropped", "1 library clips"));
    for (action, words, clip, tc) in [
        ("simplified", "speed ramp", "Ramp", "00:00:00:00"),
        ("dropped", "transform", "Ramp", "00:00:00:00"),
        ("dropped", "Gaussian", "Ramp", "00:00:00:00"),
        ("simplified", "to-do marker", "Ramp", "00:00:00:00"),
        ("dropped", "role \"dialogue\"", "Split", "00:00:09:00"),
        ("dropped", "keep me", "Ramp", "00:00:00:00"),
        ("simplified", "Frame rate matching", "Ramp", "00:00:00:00"),
        ("dropped", "Hello world", "Hello", "00:00:04:00"),
        ("dropped", "compound", "Compound", "00:00:06:00"),
        ("dropped", "keyword", "Wrapped", "00:00:07:00"),
        ("simplified", "split edit", "Split", "00:00:09:00"),
        ("simplified", "between timeline frames", "Split", "00:00:10:00"),
    ] {
        assert_eq!(find(&r, action, words), at(clip, tc), "{words}");
    }
    let v = rows(&line.tracks[0], line.rate);
    assert_eq!(v[0], ("Ramp".into(), 0, 100, 0, (3, 2)));
    // Wrapped plays from 10 s on its own clock, which is 15 s into the file.
    assert_eq!(v[3], row("Wrapped", 175, 50, 375, 1));
    assert_eq!(rows(&line.tracks[1], line.rate)[1], row("Wrapped", 175, 50, 375, 1));
}

#[test]
fn edl_details() {
    let edl = |body: &str, rate: Rate| read(format!("TITLE: t\n{body}").as_bytes(), &Options { rate: Some(rate), ..Default::default() });
    let r24 = Rate::new(24, 1);
    assert!(read(b"TITLE: t\n001  AX V C 00:00:00:00 00:00:01:00 00:00:00:00 00:00:01:00", &Options::default()).unwrap_err().contains("frame rate"));
    // A label drop-frame skips, a frame number past the rate, and drop-frame at 24.
    assert!(edl("FCM: DROP FRAME\n001 AX V C 00:01:00;00 00:01:01;00 00:00:00;00 00:00:01;00", NTSC).unwrap_err().contains("does not exist"));
    assert!(edl("001 AX V C 00:00:00:25 00:00:01:00 00:00:00:00 00:00:01:00", r24).unwrap_err().contains("Line 2"));
    assert!(edl("FCM: DROP FRAME\n001 AX V C 00:00:00:00 00:00:01:00 00:00:00:00 00:00:01:00", r24).unwrap_err().contains("29.97"));
    // Speed, reverse, freeze, black, joined picture and sound, midnight, and a key.
    let (_, line, report) = edl(
        "FCM: NON-DROP FRAME\n\
         001  R1 B    C        23:59:59:00 00:00:01:00 01:00:00:00 01:00:02:00\n\
         002  R1 V    C        00:00:10:00 00:00:14:00 01:00:02:00 01:00:04:00\nM2   R1  -048.0  00:00:10:00\n\
         003  R1 V    C        00:00:20:00 00:00:20:01 01:00:04:00 01:00:05:00\nM2   R1  000.0  00:00:20:00\n\
         004  BL V    C        00:00:00:00 00:00:01:00 01:00:05:00 01:00:06:00\n\
         005  R2 V    K B 010  00:00:00:00 00:00:01:00 01:00:06:00 01:00:07:00\n\
         * ASC_SOP (1 1 1)(0 0 0)(1 1 1)\n006  broken\n",
        r24,
    )
    .unwrap();
    assert_eq!(line.start, 86400);
    let v = rows(&line.tracks[0], r24);
    assert_eq!(v[0], row("R1", 0, 48, 24 * 86399, 1));
    assert_eq!(v[1], row("R1", 48, 48, 240, -2));
    assert_eq!(v[2], row("R1", 96, 24, 480, 0));
    assert_eq!(v[3], row("R2", 144, 24, 0, 1));
    assert_eq!(line.tracks.len(), 2);
    assert!(line.clips().next().unwrap().link.is_some());
    for words in ["key effect", "ASC_SOP", "Line 11 could not be read"] {
        assert!(report.has("dropped", words), "{words}: {:#?}", report.entries);
    }
}

#[test]
fn mixed_rates_stay_on_time() {
    // 23.976 media in a 29.97 timeline: 1 second of labels stays 1 second of labels.
    let mut line = Timeline::new("mixed", NTSC);
    let film = Rate::ntsc(24, true);
    line.media.push(Media { name: "film.mov".into(), path: Some("C:\\film.mov".into()), start: Some(film.time(86400)), duration: Some(film.time(2400)), rate: Some(film), video: true, ..Default::default() });
    let mut track = Track::new(Kind::Video);
    for i in 0..100 {
        track.items.push(Item::Clip(Clip::new(format!("c{i}"), Some(0), film.time(86400 + i * 4), 5)));
    }
    line.tracks.push(track);
    for format in ALL {
        let (back, _, text) = again(&line, format);
        let positions = |l: &Timeline| l.tracks[0].placed().map(|p| p.1).collect::<Vec<_>>();
        assert_eq!(positions(&back), positions(&line));
        if format == Format::Edl {
            assert!(text.contains("01:00:00:05 01:00:00:10 00:00:00:05 00:00:00:10"), "{text}");
        } else {
            let sources = |l: &Timeline| l.clips().map(|c| c.source).collect::<Vec<_>>();
            assert_eq!(sources(&back), sources(&line), "{}", format.name());
        }
    }
}

#[test]
fn rounding_and_overflow_are_reported() {
    // Film frames that fall between the timeline's frames.
    let film = Rate::ntsc(24, true);
    let mut line = Timeline::new("fine", NTSC);
    line.media.push(Media { name: "film.mov".into(), path: Some("C:\\film.mov".into()), start: Some(film.time(86400)), duration: Some(film.time(2400)), rate: Some(film), video: true, ..Default::default() });
    let items = (0..100).map(|i| Item::Clip(Clip::new(format!("c{i}"), Some(0), film.time(86400 + i), 5))).collect();
    line.tracks.push(Track { items, ..Track::new(Kind::Video) });
    for format in ALL {
        let (back, report, _) = again(&line, format);
        let round = matches!(format, Format::Edl | Format::Fcp7);
        // An EDL counts from the file's timecode label, which is the same first frame at either rate.
        let shift = if format == Format::Edl { film.time(86400) - NTSC.time(107892) } else { Time::ZERO };
        let shift = if format == Format::Edl && !back.drop { film.time(86400) - back.clips().next().unwrap().source } else { shift };
        let worst = line.clips().zip(back.clips()).map(|(a, b)| (a.source - b.source - shift).abs()).max_by(|a, b| a.f64().total_cmp(&b.f64())).unwrap();
        assert!(if round { worst.num > 0 && worst <= NTSC.time(1) / Time::new(2, 1) } else { worst == Time::ZERO }, "{}: {worst:?}", format.name());
        let said = report.entries.iter().find(|e| e.action == "simplified" && e.what.contains("between frames was rounded"));
        assert_eq!(said.is_some(), round);
        if let Some(e) = said {
            assert_eq!((e.clip.as_str(), e.count), ("c1", 75), "every clip off the grid is counted");
            assert_eq!(e.timecode, line.timecode(5));
            assert_eq!(e.also[0], ("c2".to_string(), line.timecode(10)));
            assert_eq!(e.also.len(), 74);
        }
    }
    // More edits and more sound tracks than an EDL has room for.
    let mut line = rich(NTSC, true);
    let music = line.tracks[2].clone();
    line.tracks.extend([music.clone(), music.clone(), music]);
    let (_, report, _) = again(&line, Format::Edl);
    for n in 3..=4 {
        let gone: Vec<_> = report.entries.iter().filter(|e| e.what.contains(&format!("audio track {n} "))).map(|e| e.clip.as_str()).collect();
        assert_eq!(gone, ["linked", "music"]);
    }
    line.tracks[2].items = (0..1200).map(|i| Item::Clip(Clip::new("s", Some(1), NTSC.time(i), 2))).collect();
    assert!(again(&line, Format::Edl).1.has("note", "CMX3600 numbers stop at 999"));
}

fn job(dir: &Path, name: &str, config: Value) -> Result<Value, String> {
    media_core::run(JOBS, "interchange", &dir.join(name), &config)
}

#[test]
fn the_job_relinks_and_never_touches_the_source() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let media = root.join("New drive/Größe");
    std::fs::create_dir_all(media.join("deep")).unwrap();
    std::fs::write(media.join("deep/Take 1.mov"), "x").unwrap();
    std::fs::write(media.join("日本.mov"), "x").unwrap();
    let source = fixture("cut.xml");
    let before = std::fs::read(&source).unwrap();
    let missing = job(root, "a", json!({"source": source})).unwrap();
    assert_eq!(missing["media"][0]["status"], "missing");
    assert!(missing["output"].is_null());
    let found = job(root, "b", json!({"source": source, "format": "fcpxml", "search_folder": root.join("New drive")})).unwrap();
    assert_eq!((&found["media"][0]["status"], &found["media"][1]["status"]), (&json!("relinked"), &json!("relinked")));
    let written = std::fs::read(found["output"].as_str().unwrap()).unwrap();
    let (_, line, _) = read(&written, &Options::default()).unwrap();
    assert_eq!(line.media[0].path.as_deref(), Some(&*media.join("deep\\Take 1.mov").to_string_lossy().replace('/', "\\")));
    let mapped = job(root, "c", json!({"source": source, "path_map": [{"from": "c:/media", "to": media}]})).unwrap();
    assert_eq!((&mapped["media"][0]["status"], &mapped["media"][1]["status"]), (&json!("missing"), &json!("relinked")));
    std::fs::write(media.join("Take 1.mov"), "y").unwrap();
    let twice = job(root, "d", json!({"source": source, "search_folder": root.join("New drive")})).unwrap();
    assert_eq!(twice["media"][0]["status"], "ambiguous");
    let network = job(root, "e", json!({"source": fixture("extras.xml")})).unwrap();
    assert_eq!(network["media"][0]["status"], "not checked");
    assert_eq!(std::fs::read(&source).unwrap(), before);
    assert!(job(root, "a", json!({"source": source})).unwrap_err().contains("already"));
}

#[test]
fn bad_files_give_plain_errors() {
    let dir = tempfile::tempdir().unwrap();
    let put = |name: &str, bytes: &[u8]| {
        let p = dir.path().join(name);
        std::fs::write(&p, bytes).unwrap();
        p
    };
    let ole = b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1rest";
    let cases = [
        (put("a.aaf", ole), "AAF is not supported"),
        (put("renamed.xml", ole), "AAF is not supported"),
        (put("p.prproj", b"\x1f\x8b\x08"), "compressed project"),
        (put("empty.edl", b""), "empty"),
        (put("photo.xml", b"\x89PNG\0\0"), "not a timeline"),
        (put("page.xml", b"<html/>"), "not a timeline"),
        (put("cut.otio", b"{\"OTIO_SCHEMA\": \"Timeline.1\", "), "damaged"),
        (put("cut.xml", b"<xmeml><sequence>"), "ends early"),
        (dir.path().join("none.edl"), "existing"),
    ];
    for (i, (path, words)) in cases.iter().enumerate() {
        let e = job(dir.path(), &i.to_string(), json!({"source": path, "format": "otio"})).unwrap_err();
        assert!(e.contains(words), "{path:?}: {e}");
    }
    let good = fixture("cut.xml");
    assert!(job(dir.path(), "x", json!({"source": good, "format": "aaf"})).unwrap_err().contains("AAF is not supported"));
    assert!(job(dir.path(), "y", json!({"source": good, "sequence": "nope"})).unwrap_err().contains("nope"));
}

#[test]
fn damaged_files_never_crash() {
    // Cut and corrupt every fixture in many places. Any answer is fine except a panic or a hang.
    let options = Options { rate: Some(NTSC), ..Default::default() };
    for name in ["cut.otio", "cut.xml", "cut.fcpxml", "cut.edl", "extras.xml", "extras.fcpxml"] {
        let bytes = std::fs::read(fixture(name)).unwrap();
        let mut seed = 7u64;
        for i in 0..3000 {
            let mut b = bytes.clone();
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let at = (seed >> 33) as usize % b.len();
            match i % 4 {
                0 => b.truncate(at),
                1 => b[at] = b"9-0/.<\"x"[(seed >> 20) as usize % 8],
                2 => drop(b.splice(at..at, *b"99999999999")),
                _ => {
                    // Aim at digits, which reach the arithmetic.
                    if let Some(p) = (at..b.len()).find(|p| b[*p].is_ascii_digit()) {
                        let numbers: [&[u8]; 4] = [b"-1", b"0", b"4294967295", b"9223372036854775807"];
                        b.splice(p..p + 1, numbers[(seed >> 40) as usize % 4].iter().copied());
                    }
                }
            }
            if let Ok((_, line, _)) = read(&b, &options) {
                for f in ALL {
                    let _ = write(&line, f);
                }
            }
        }
    }
}
