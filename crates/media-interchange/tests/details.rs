//! Details of each format where a wrong reading would move, retime or lose something. Most tests carry a control.
use media_interchange::{
    model::{Clip, Item, Kind, Media, Report, Timeline, Track},
    read,
    time::{Rate, Time},
    write, Format, Options, JOBS,
};
use serde_json::{json, Value};

const NTSC: Rate = Rate { num: 30000, den: 1001 };

fn open(text: &str) -> Result<(Timeline, Report), String> {
    read(text.as_bytes(), &Options::default()).map(|(_, l, r)| (l, r))
}

fn places(l: &Timeline) -> Vec<(String, i64, i64)> {
    l.tracks[0].placed().filter_map(|(_, at, i)| i.clip().map(|c| (c.name.clone(), at, c.duration))).collect()
}

fn pick(text: &str, name: &str) -> Result<(Timeline, Report), String> {
    read(text.as_bytes(), &Options { sequence: Some(name.into()), ..Default::default() }).map(|(_, l, r)| (l, r))
}

fn edl(text: &str, rate: Rate, start: Option<&str>) -> Result<(Timeline, Report), String> {
    read(text.as_bytes(), &Options { rate: Some(rate), start: start.map(String::from), ..Default::default() }).map(|(_, l, r)| (l, r))
}

fn place(name: &str, at: i64, length: i64) -> (String, i64, i64) {
    (name.into(), at, length)
}

fn event(text: &str, n: &str) -> Vec<String> {
    text.lines().find(|l| l.starts_with(n)).unwrap().split_whitespace().map(String::from).collect()
}

fn one_clip(rate: Rate, media_rate: Rate, media_drop: bool, first: i64, length: i64) -> Timeline {
    let mut l = Timeline::new("t", rate);
    l.drop = rate.can_drop();
    let start = media_rate.time(first);
    l.media.push(Media { name: "a.mov".into(), path: Some("C:\\a.mov".into()), start: Some(start), duration: Some(media_rate.time(90000)), rate: Some(media_rate), drop: media_drop, video: true, audio: true, ..Default::default() });
    l.tracks.push(Track { items: vec![Item::Clip(Clip::new("a", Some(0), start, length))], ..Track::new(Kind::Video) });
    l
}

const FILE: &str = r#"<file id="f1"><name>a.mov</name><pathurl>file://localhost/C%3a/a.mov</pathurl><rate><timebase>30</timebase><ntsc>TRUE</ntsc></rate><duration>9000</duration><timecode><rate><timebase>30</timebase><ntsc>TRUE</ntsc></rate><frame>0</frame><displayformat>NDF</displayformat></timecode><media><video/><audio><channelcount>8</channelcount></audio></media></file>"#;

fn sequence(name: &str, clip: &str) -> String {
    let rate = "<rate><timebase>30</timebase><ntsc>TRUE</ntsc></rate>";
    format!("<sequence><name>{name}</name>{rate}<timecode>{rate}<frame>0</frame><displayformat>NDF</displayformat></timecode><media><video><track><clipitem id=\"c-{name}\"><name>a</name>{rate}<start>0</start><end>60</end>{clip}</clipitem></track></video></media></sequence>")
}

fn xmeml(clip: &str) -> String {
    format!("<!DOCTYPE xmeml><xmeml version=\"4\">{}</xmeml>", sequence("s", clip))
}

fn remap(speed: &str, enabled: &str) -> String {
    format!("<filter>{enabled}<effect><name>Time Remap</name><effectid>timeremap</effectid><parameter><parameterid>variablespeed</parameterid><value>0</value></parameter><parameter><parameterid>speed</parameterid><value>{speed}</value></parameter></effect></filter>")
}

#[test]
fn fcp7_one_third_speed_opens() {
    let file = |speed: &str, first: i64| open(&xmeml(&format!("<in>{first}</in><out>{}</out>{FILE}{}", first + 60, remap(speed, ""))));
    file("50", 101).unwrap();
    file("33.3333", 0).unwrap();
    let (l, _) = file("33.3333", 101).unwrap();
    let c = l.clips().next().unwrap();
    assert_eq!((c.speed, c.source), (Time::new(1, 3), NTSC.time(101) / Time::new(3, 1)));
}

#[test]
fn fcp7_one_third_speed_reads_its_own_output() {
    for (speed, first) in [(Time::new(1, 2), 100), (Time::new(1, 3), 100), (Time::new(1, 3), 103)] {
        let mut l = one_clip(NTSC, NTSC, true, 0, 60);
        let Item::Clip(c) = &mut l.tracks[0].items[0] else { unreachable!() };
        (c.speed, c.source) = (speed, NTSC.time(first));
        let (text, _) = write(&l, Format::Fcp7).unwrap();
        let (back, _) = open(&text).unwrap_or_else(|e| panic!("{speed:?} from frame {first}: {e}"));
        let c = back.clips().next().unwrap();
        assert_eq!((c.speed, c.source), (speed, NTSC.time(first)));
    }
}

#[test]
fn speeds_too_fine_to_store_are_rounded_and_reported() {
    let (l, r) = open(&xmeml(&format!("<in>101</in><out>161</out>{FILE}{}", remap("47.12345678", "")))).unwrap();
    assert_eq!(l.clips().next().unwrap().speed, Time::new(471235, 1_000_000));
    assert!(r.has("simplified", "A speed was rounded"), "{:?}", r.entries);
    // Two hours at a fine timescale, played a little slow.
    let map = "<timeMap><timept time=\"0s\" value=\"0s\"/><timept time=\"5184000001/720000s\" value=\"5183990003/720000s\"/></timeMap>";
    let (l, r) = open(&fcpxml("0s", &format!("<asset-clip ref=\"a\" offset=\"0s\" start=\"1s\" duration=\"4s\">{map}</asset-clip>"))).unwrap();
    assert_eq!(l.clips().next().unwrap().speed, Time::new(999998, 1_000_000));
    assert!(r.has("simplified", "A speed was rounded"), "{:?}", r.entries);
}

#[test]
fn otio_half_frames_of_picture_are_not_written_as_samples() {
    let rate = Rate::new(25, 1);
    let mut l = one_clip(rate, rate, false, 0, 60);
    let Item::Clip(c) = &mut l.tracks[0].items[0] else { unreachable!() };
    (c.speed, c.source) = (Time::new(1, 2), Time::new(25, 50));
    let half = c.source;
    for own in [Some(rate), None] {
        l.media[0].rate = own;
        l.media[0].start = Some(half);
        let (text, _) = write(&l, Format::Otio).unwrap();
        assert!(!text.contains("48000") && !text.contains("44100") && text.contains("12.5"), "{text}");
        let (back, _) = open(&text).unwrap();
        assert_eq!((back.media[0].rate, back.clips().next().unwrap().source), (Some(rate), half));
    }
}

#[test]
fn odd_speeds_open_in_every_format() {
    // Every speed, first frame and rate makes a file that this crate reads back within a frame of the source.
    for rate in [Rate::ntsc(24, true), Rate::new(25, 1), NTSC, Rate::ntsc(60, true)] {
        for speed in ["33.3333", "66.6667", "14.2857", "47.1234", "123.4567", "99.9", "-47.1234"] {
            for first in [0, 101, 103, 20011] {
                let mut l = one_clip(rate, rate, false, 0, 60);
                l.drop = false;
                let Item::Clip(c) = &mut l.tracks[0].items[0] else { unreachable!() };
                let (speed, source) = (Time::decimal(speed).unwrap() / Time::new(100, 1), rate.time(first) + rate.time(1) / Time::new(7919, 1));
                (c.speed, c.source) = (speed, source);
                c.markers.push(media_interchange::model::Marker { name: "m".into(), at: 7, ..Default::default() });
                for format in [Format::Otio, Format::Edl, Format::Fcp7, Format::Fcpxml] {
                    let what = format!("{speed:?} from {first} at {} in {}", rate.label(), format.name());
                    let (text, _) = write(&l, format).unwrap_or_else(|e| panic!("{what}: {e}"));
                    let options = Options { rate: Some(rate), start: (format == Format::Edl).then(|| l.timecode(0)), ..Default::default() };
                    let (_, back, _) = read(text.as_bytes(), &options).unwrap_or_else(|e| panic!("{what}: {e}"));
                    let c = back.clips().next().unwrap();
                    assert!((c.source - source).abs() <= rate.time(1), "{what}: {:?}", c.source);
                    assert!((c.speed - speed).abs() <= Time::new(1, 400), "{what}: {:?}", c.speed);
                    assert_eq!(c.markers[0].at, 7, "{what}");
                }
            }
        }
    }
}

#[test]
fn fcp7_file_described_before_the_chosen_sequence() {
    // The full <file> appears once. Everything later refers to it by id.
    let first = sequence("one", &format!("<in>0</in><out>60</out>{FILE}"));
    let second = sequence("two", "<in>0</in><out>60</out><file id=\"f1\"/>");
    let text = format!("<xmeml version=\"4\"><project><name>p</name><children>{first}{second}</children></project></xmeml>");
    for name in ["one", "two"] {
        let (l, r) = pick(&text, name).unwrap();
        let path = l.media.first().and_then(|m| m.path.as_deref());
        assert_eq!(path, Some("C:\\a.mov"), "sequence {name}: {:?}", r.entries);
        assert_eq!(l.media.len(), 1);
    }
    // A file only the other sequence uses is not this one's media, and an unknown id is still offline.
    let text = text.replace("id=\"f1\"/>", "id=\"f9\"/>");
    let (l, r) = pick(&text, "two").unwrap();
    assert!(l.media.is_empty() && r.has("note", "not described anywhere"));
}

#[test]
fn fcp7_file_described_in_a_bin() {
    let clip = format!("<bin><name>b</name><children><clip id=\"m\"><name>a</name><media><video><track><clipitem id=\"m1\"><name>a</name>{FILE}</clipitem></track></video></media></clip></children></bin>");
    let text = format!("<xmeml version=\"4\"><project><children>{clip}{}</children></project></xmeml>", sequence("s", "<in>0</in><out>60</out><file id=\"f1\"/>"));
    let (l, r) = open(&text).unwrap();
    assert_eq!(l.media.first().and_then(|m| m.path.as_deref()), Some("C:\\a.mov"), "{:?}", r.entries);
}

#[test]
fn fcp7_switched_off_speed_filter_is_not_applied() {
    let speed = |on: &str| {
        let (l, r) = open(&xmeml(&format!("<in>0</in><out>60</out>{FILE}{}", remap("200", on)))).unwrap();
        let speed = l.clips().next().unwrap().speed;
        (speed, r.has("dropped", "speed change that was turned off"))
    };
    assert_eq!(speed("<enabled>TRUE</enabled>"), (Time::new(2, 1), false));
    assert_eq!(speed("<enabled>FALSE</enabled>"), (Time::ONE, true));
}

#[test]
fn fcp7_marker_colors_and_unknown_settings_are_reported() {
    let (l, r) = open(&xmeml(&format!("<in>0</in><out>60</out>{FILE}<marker><name>m</name><in>5</in><out>-1</out><color><red>255</red><green>1</green><blue>1</blue></color><mood>odd</mood></marker>"))).unwrap();
    let m = &l.clips().next().unwrap().markers[0];
    assert_eq!(m.at, 5);
    assert!(r.has("dropped", "Marker colors") && r.has("dropped", "\"mood\""), "{:?}", r.entries);
}

#[test]
fn sound_channel_counts_are_kept() {
    let two = "<audio><channelcount>1</channelcount></audio>".repeat(2);
    for (sound, count) in [("<audio><channelcount>8</channelcount></audio>".to_string(), Some(8)), (two, Some(2)), ("<audio/>".into(), None)] {
        let file = FILE.replace("<audio><channelcount>8</channelcount></audio>", &sound);
        let (l, _) = open(&xmeml(&format!("<in>0</in><out>60</out>{file}"))).unwrap();
        assert_eq!(l.media[0].channels, count);
        for format in [Format::Otio, Format::Fcp7, Format::Fcpxml] {
            let (text, w) = write(&l, format).unwrap();
            let assumed = count.is_none() && format == Format::Fcp7;
            assert_eq!(open(&text).unwrap().0.media[0].channels, if assumed { Some(2) } else { count }, "{}", format.name());
            assert_eq!(w.has("note", "sound channels is unknown"), assumed);
        }
    }
}

fn t(v: f64, rate: f64) -> Value {
    json!({"OTIO_SCHEMA": "RationalTime.1", "value": v, "rate": rate})
}
fn span(a: f64, b: f64, rate: f64) -> Value {
    json!({"OTIO_SCHEMA": "TimeRange.1", "start_time": t(a, rate), "duration": t(b, rate)})
}
fn oclip(name: &str, n: f64) -> Value {
    json!({"OTIO_SCHEMA": "Clip.1", "name": name, "source_range": span(0., n, 24.), "media_reference": {"OTIO_SCHEMA": "ExternalReference.1", "target_url": "file:///C:/a.mov", "available_range": span(0., 9000., 24.)}})
}
fn otio(name: &str, kids: Vec<Value>) -> Value {
    json!({"OTIO_SCHEMA": "Timeline.1", "name": name, "global_start_time": t(0., 24.), "tracks": {"OTIO_SCHEMA": "Stack.1", "children": [{"OTIO_SCHEMA": "Track.1", "kind": "Video", "children": kids}]}})
}

#[test]
fn otio_chosen_timeline_is_the_one_read() {
    let text = json!({"OTIO_SCHEMA": "SerializableCollection.1", "children": [otio("A", vec![oclip("a", 10.)]), otio("B", vec![oclip("b", 10.)])]}).to_string();
    for (name, clip, other) in [("A", "a", "\"B\""), ("B", "b", "\"A\"")] {
        let (l, r) = pick(&text, name).unwrap();
        assert_eq!((l.name.as_str(), places(&l)), (name, vec![place(clip, 0, 10)]));
        assert!(r.has("dropped", other), "{:?}", r.entries);
    }
    assert_eq!(open(&text).unwrap().0.name, "A");
}

#[test]
fn an_unknown_timeline_name_is_an_error() {
    let one = otio("A", vec![oclip("a", 10.)]);
    let many = json!({"OTIO_SCHEMA": "SerializableCollection.1", "children": [one]});
    let xml = xmeml(&format!("<in>0</in><out>60</out>{FILE}"));
    let list = write(&open(&one.to_string()).unwrap().0, Format::Edl).unwrap().0;
    let go = |text: &str, name: &str| read(text.as_bytes(), &Options { rate: Some(Rate::new(24, 1)), sequence: Some(name.into()), ..Default::default() });
    for (text, name) in [(one.to_string(), "A"), (many.to_string(), "A"), (xml, "s"), (list, "A"), (fcpxml("0s", ""), "p")] {
        go(&text, name).unwrap();
        assert!(go(&text, "nope").unwrap_err().contains("nope"));
    }
}

#[test]
fn otio_nested_stack_without_a_range_holds_its_place() {
    // source_range is optional. Without one, a nested stack is as long as its contents.
    let nest = |range: Value| json!({"OTIO_SCHEMA": "Stack.1", "name": "nest", "source_range": range, "children": [{"OTIO_SCHEMA": "Track.1", "kind": "Video", "children": [oclip("in", 48.)]}]});
    for range in [span(0., 48., 24.), Value::Null] {
        let (l, r) = open(&otio("A", vec![oclip("a", 10.), nest(range.clone()), oclip("b", 10.)]).to_string()).unwrap();
        assert_eq!(places(&l).last().unwrap(), &("b".to_string(), 58, 10), "range {range}: {:?}", r.entries);
    }
}

#[test]
fn otio_nested_lengths_come_from_what_is_inside() {
    let track = |kids: Vec<Value>| json!({"OTIO_SCHEMA": "Track.1", "kind": "Video", "children": kids});
    let stack = |kids: Vec<Value>| json!({"OTIO_SCHEMA": "Stack.1", "name": "nest", "children": kids});
    let gap = |n: f64| json!({"OTIO_SCHEMA": "Gap.1", "source_range": span(0., n, 24.)});
    let fade = json!({"OTIO_SCHEMA": "Transition.1", "in_offset": t(4., 24.), "out_offset": t(6., 24.)});
    let mut whole = oclip("whole", 0.);
    whole["source_range"] = Value::Null;
    whole["media_reference"]["available_range"] = span(100., 30., 24.);
    let mut unknown = whole.clone();
    unknown["media_reference"]["available_range"] = Value::Null;
    for (nest, length) in [
        (stack(vec![track(vec![oclip("x", 20.), gap(5.)]), track(vec![oclip("y", 40.)])]), 40),
        (stack(vec![track(vec![oclip("x", 20.), fade.clone(), oclip("y", 20.)])]), 40),
        (stack(vec![track(vec![oclip("x", 20.), fade])]), 26),
        (track(vec![whole.clone(), stack(vec![oclip("x", 12.), oclip("y", 7.)])]), 42),
        (stack(vec![]), 0),
    ] {
        let (l, _) = open(&otio("A", vec![oclip("a", 10.), nest, oclip("b", 10.)]).to_string()).unwrap();
        assert_eq!(places(&l).last().unwrap(), &place("b", 10 + length, 10));
    }
    // With no length anywhere the clip cannot be placed, and the report says what that does.
    let (l, r) = open(&otio("A", vec![oclip("a", 10.), stack(vec![track(vec![unknown])]), oclip("b", 10.)]).to_string()).unwrap();
    assert_eq!(places(&l), [place("a", 0, 10), place("b", 10, 10)]);
    assert!(r.has("dropped", "Everything after it on its track now starts earlier"), "{:?}", r.entries);
}

#[test]
fn otio_switched_off_speed_effect_is_not_applied() {
    let speed = |on: bool| {
        let mut c = oclip("a", 10.);
        c["effects"] = json!([{"OTIO_SCHEMA": "LinearTimeWarp.1", "name": "", "effect_name": "LinearTimeWarp", "time_scalar": 2.0, "enabled": on}]);
        let (l, r) = open(&otio("A", vec![c]).to_string()).unwrap();
        let speed = l.clips().next().unwrap().speed;
        (speed, r.has("dropped", "turned off"))
    };
    assert_eq!(speed(true), (Time::new(2, 1), false));
    assert_eq!(speed(false), (Time::ONE, true));
}

#[test]
fn otio_sound_timed_in_samples_makes_readable_fcp7() {
    for rate in [24., 48000.] {
        let mut c = oclip("music", 24.);
        c["media_reference"]["available_range"] = span(0., 10. * rate, rate);
        let mut doc = otio("A", vec![oclip("a", 24.)]);
        doc["tracks"]["children"].as_array_mut().unwrap().push(json!({"OTIO_SCHEMA": "Track.1", "kind": "Audio", "children": [c]}));
        let (l, _) = open(&doc.to_string()).unwrap();
        for format in [Format::Otio, Format::Fcp7, Format::Fcpxml] {
            let (text, _) = write(&l, format).unwrap();
            assert!(format == Format::Otio || !text.contains("48000"), "{text}");
            let (back, _) = open(&text).unwrap_or_else(|e| panic!("media at {rate}: {e}"));
            assert_eq!((back.media.last().unwrap().duration, back.length()), (Some(Time::new(10, 1)), 24), "{} at {rate}", format.name());
        }
    }
    // Sample positions stay exact through OTIO, and never pass for a frame rate.
    let mut c = oclip("music", 24.);
    c["media_reference"]["available_range"] = span(12345., 480001., 48000.);
    let mut doc = otio("A", vec![c]);
    let (l, _) = open(&doc.to_string()).unwrap();
    let (back, _) = open(&write(&l, Format::Otio).unwrap().0).unwrap();
    assert_eq!((back.media[0].start, back.media[0].duration), (Some(Time::new(12345, 48000)), Some(Time::new(480001, 48000))));
    doc["global_start_time"] = Value::Null;
    doc["tracks"]["children"][0]["children"][0]["source_range"] = span(0., 48000., 48000.);
    assert!(open(&doc.to_string()).unwrap_err().contains("frame rate"));
}

#[test]
fn otio_files_of_tiny_values_are_refused() {
    let e = open(&format!("{{\"a\":[{}[]]}}", "[],".repeat(2_000_000))).unwrap_err();
    assert!(e.contains("too many values"), "{e}");
}

#[test]
fn edl_source_labels_match_non_drop_media() {
    // A 29.97 non-drop file whose first frame is labelled 01:00:00:00, in non-drop and drop-frame timelines.
    for drop in [false, true] {
        let mut l = one_clip(NTSC, NTSC, false, 108000, 30);
        l.drop = drop;
        let (text, r) = write(&l, Format::Edl).unwrap();
        assert_eq!(event(&text, "001")[4], "01:00:00:00", "drop {drop}");
        assert_eq!(r.has("note", "non-drop timecode in a drop-frame timeline"), drop, "{:?}", r.entries);
    }
    // Eleven minutes in, the two ways of counting are 20 frames apart, and each file keeps its own.
    for (timeline, media) in [(true, false), (false, true), (true, true), (false, false)] {
        let mut l = one_clip(NTSC, NTSC, media, 0, 30);
        l.drop = timeline;
        let Item::Clip(c) = &mut l.tracks[0].items[0] else { unreachable!() };
        c.source = NTSC.time(11 * 1800);
        let (text, _) = write(&l, Format::Edl).unwrap();
        assert_eq!(event(&text, "001")[4], if media { "00:11:00;20" } else { "00:11:00:00" });
        let (back, _) = edl(&text, NTSC, Some(&l.timecode(0))).unwrap();
        assert_eq!((back.drop, back.media[0].drop, back.clips().next().unwrap().source), (timeline, media, NTSC.time(11 * 1800)));
    }
    // Colons all along the line mean the list's own mode, as many apps write it.
    let (l, _) = edl("FCM: DROP FRAME\n001 R1 V C 00:11:00:20 00:11:01:20 01:00:00:00 01:00:01:00", NTSC, None).unwrap();
    assert_eq!((l.media[0].drop, l.clips().next().unwrap().source), (true, NTSC.time(11 * 1800)));
}

#[test]
fn unknown_timecode_modes_follow_the_timeline() {
    // Neither file says how its media counts. The FCPXML clip that does is believed.
    let doc = |clip: &str| fcpxml("0s", &format!("<asset-clip ref=\"a\" offset=\"0s\" duration=\"1001/1000s\" {clip}/>")).replace("1/25s", "1001/30000s").replace("tcStart", "tcFormat=\"DF\" tcStart");
    for (clip, drop) in [("", true), ("tcFormat=\"NDF\"", false), ("tcFormat=\"DF\"", true)] {
        assert_eq!(open(&doc(clip)).unwrap().0.media[0].drop, drop, "{clip}");
    }
    let mut l = one_clip(NTSC, NTSC, false, 0, 30);
    l.start = 107892;
    let mut json: Value = serde_json::from_str(&write(&l, Format::Otio).unwrap().0).unwrap();
    assert!(!open(&json.to_string()).unwrap().0.media[0].drop, "our own note is believed");
    json["tracks"]["children"][0]["children"][0]["media_references"]["DEFAULT_MEDIA"]["metadata"] = json!({});
    assert!(open(&json.to_string()).unwrap().0.media[0].drop);
}

#[test]
fn edl_start_after_the_first_edit_is_refused() {
    let text = "TITLE: t\nFCM: NON-DROP FRAME\n001  R1 V C 00:00:00:00 00:00:10:00 01:00:00:00 01:00:10:00\n002  R1 V C 00:00:00:00 00:00:10:00 01:00:10:00 01:00:20:00\n";
    let go = |start: &str| edl(text, Rate::new(25, 1), Some(start));
    assert_eq!(places(&go("01:00:00:00").unwrap().0), [place("R1", 0, 250), place("R1", 250, 250)]);
    assert_eq!(places(&go("00:59:50:00").unwrap().0), [place("R1", 250, 250), place("R1", 500, 250)]);
    let e = go("01:00:05:00").unwrap_err();
    assert!(e.contains("01:00:05:00 is after the first edit, at 01:00:00:00"), "{e}");
}

#[test]
fn edl_across_midnight_keeps_its_order() {
    let text = "TITLE: t\nFCM: NON-DROP FRAME\n001  R1 V C 00:00:00:00 00:00:10:00 23:59:50:00 00:00:00:00\n002  R2 V C 00:00:00:00 00:00:10:00 00:00:00:00 00:00:10:00\n";
    let r25 = Rate::new(25, 1);
    for start in [None, Some("23:59:50:00")] {
        let (l, _) = edl(text, r25, start).unwrap();
        assert_eq!((places(&l), l.timecode(0)), (vec![place("R1", 0, 250), place("R2", 250, 250)], "23:59:50:00".to_string()));
    }
    assert_eq!(places(&edl(text, r25, Some("23:59:40:00")).unwrap().0)[0], place("R1", 250, 250));
    // One edit across midnight, with a marker on the far side, and a start before midnight for a list after it.
    let (l, _) = edl("001 R1 V C 00:00:00:00 00:00:10:00 23:59:55:00 00:00:05:00\n* LOC: 00:00:01:00 RED m\n", r25, None).unwrap();
    assert_eq!((places(&l), l.clips().next().unwrap().markers[0].at), (vec![place("R1", 0, 250)], 150));
    let (l, _) = edl("001 R1 V C 00:00:00:00 00:00:10:00 00:00:05:00 00:00:15:00\n", r25, Some("23:59:55:00")).unwrap();
    assert_eq!((places(&l), l.timecode(0)), (vec![place("R1", 250, 250)], "23:59:55:00".to_string()));
    // A list sorted by reel steps back by less than half a day, which is not midnight.
    let (l, _) = edl("001 R1 V C 00:00:00:00 00:00:10:00 05:00:10:00 05:00:20:00\n002 R2 V C 00:00:00:00 00:00:10:00 05:00:00:00 05:00:10:00\n", r25, None).unwrap();
    assert_eq!(places(&l), [place("R2", 0, 250), place("R1", 250, 250)]);
}

#[test]
#[ignore = "known limit: a list that crosses midnight and is also out of order needs a chosen start"]
fn edl_across_midnight_and_out_of_order() {
    let text = "001 R2 V C 00:00:00:00 00:00:10:00 00:00:00:00 00:00:10:00\n002 R1 V C 00:00:00:00 00:00:10:00 23:59:50:00 00:00:00:00\n";
    assert_eq!(places(&edl(text, Rate::new(25, 1), None).unwrap().0), [place("R1", 0, 250), place("R2", 250, 250)]);
}

#[test]
fn edl_across_midnight_and_out_of_order_asks_for_a_start() {
    let text = "001 R2 V C 00:00:00:00 00:00:10:00 00:00:00:00 00:00:10:00\n002 R1 V C 00:00:00:00 00:00:10:00 23:59:50:00 00:00:00:00\n";
    assert!(edl(text, Rate::new(25, 1), None).unwrap().1.has("note", "longer than 12 hours"));
    let (l, r) = edl(text, Rate::new(25, 1), Some("23:59:50:00")).unwrap();
    assert_eq!(places(&l), [place("R1", 0, 250), place("R2", 250, 250)]);
    assert!(!r.has("note", "longer than 12 hours"));
}

#[test]
fn edl_losses_are_reported() {
    let mut l = one_clip(NTSC, NTSC, true, 0, 30);
    l.size = Some((3840, 2160));
    l.tracks[0].name = "Interviews".into();
    let (_, r) = write(&l, Format::Fcpxml).unwrap();
    assert!(r.has("dropped", "Track names"));
    let (_, r) = write(&l, Format::Edl).unwrap();
    assert!(r.has("dropped", "Track names") && r.has("dropped", "The frame size, 3840 x 2160"), "{:?}", r.entries);
}

fn fcpxml(start: &str, spine: &str) -> String {
    format!("<fcpxml version=\"1.10\"><resources><format id=\"r1\" frameDuration=\"1/25s\"/><asset id=\"a\" name=\"a\" start=\"0s\" duration=\"100s\" hasVideo=\"1\" format=\"r1\"><media-rep kind=\"original-media\" src=\"file:///C:/a.mov\"/></asset></resources><library><event><project name=\"p\"><sequence format=\"r1\" tcStart=\"{start}\"><spine>{spine}</spine></sequence></project></event></library></fcpxml>")
}

#[test]
fn fcpxml_first_clip_without_an_offset() {
    let spine = |a: &str| format!("<asset-clip ref=\"a\" name=\"a\" {a} duration=\"4s\"/><asset-clip ref=\"a\" name=\"b\" offset=\"3604s\" duration=\"4s\"/>");
    for first in ["offset=\"3600s\"", ""] {
        let (l, r) = open(&fcpxml("3600s", &spine(first))).unwrap();
        assert_eq!(places(&l), [("a".to_string(), 0, 100), ("b".to_string(), 100, 100)], "first {first:?}: {:?}", r.entries);
    }
}

#[test]
fn fcpxml_caption_report_is_true() {
    let caption = "<caption lane=\"1\" offset=\"0s\" duration=\"2s\" name=\"cap\"><text><text-style ref=\"x\">Hi</text-style></text></caption>";
    let (l, r) = open(&fcpxml("0s", &format!("<asset-clip ref=\"a\" name=\"a\" offset=\"0s\" duration=\"4s\">{caption}</asset-clip>"))).unwrap();
    assert_eq!(places(&l), [place("a", 0, 100)]);
    assert!(r.has("dropped", "The caption text \"Hi\". No clip was made for it"), "{:?}", r.entries);
}

#[test]
fn settings_of_the_wrong_type_are_errors() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("cut.fcpxml");
    std::fs::write(&source, fcpxml("0s", "<asset-clip ref=\"a\" offset=\"0s\" duration=\"4s\"/>")).unwrap();
    let go = |out: &str, map: Value| media_core::run(JOBS, "interchange", &dir.path().join(out), &json!({"source": source, "path_map": map}));
    go("a", json!([{"from": "C:/", "to": "D:/x"}])).unwrap();
    assert!(go("b", json!([{"from": "C:/"}])).is_err());
    for (i, bad) in [json!({"from": "C:/", "to": "D:/x"}), json!("C:/=D:/x"), json!(5)].into_iter().enumerate() {
        let r = go(&format!("c{i}"), bad.clone());
        assert!(r.is_err(), "path_map {bad} was accepted and media is {}", r.unwrap()["media"]);
    }
}

#[test]
fn linked_clips_do_not_grow_the_file_quadratically() {
    // Clip n links to n + 1, so the reader joins them all into one group.
    let size = |n: usize| {
        let clips: String = (0..n).map(|i| format!("<clipitem id=\"c{i}\"><name>c</name><start>{}</start><end>{}</end><in>0</in><out>9</out><link><linkclipref>c{i}</linkclipref></link><link><linkclipref>c{}</linkclipref></link></clipitem>", i * 9, i * 9 + 9, (i + 1) % n)).collect();
        let text = format!("<xmeml version=\"4\"><sequence><name>s</name><rate><timebase>25</timebase><ntsc>FALSE</ntsc></rate><media><video><track>{clips}</track></video></media></sequence></xmeml>");
        (text.len(), write(&open(&text).unwrap().0, Format::Fcp7).unwrap().0.len())
    };
    let (a, b) = (size(250), size(1000));
    assert!(b.1 < a.1 * 6, "input {} to {} bytes, output {} to {} bytes", a.0, b.0, a.1, b.1);
    // 64 is the most that stays linked.
    for (n, kept) in [(2, true), (64, true), (65, false)] {
        let mut l = one_clip(NTSC, NTSC, true, 0, 9);
        let Item::Clip(c) = &mut l.tracks[0].items[0] else { unreachable!() };
        c.link = Some(1);
        l.tracks[0].items = vec![l.tracks[0].items[0].clone(); n];
        let (text, r) = write(&l, Format::Fcp7).unwrap();
        assert_eq!((text.matches("<link>").count(), r.has("dropped", "more than 64 clips")), (if kept { n * n } else { 0 }, !kept), "{n} clips");
    }
}

#[test]
fn fcp7_reversed_clip_uses_its_speed_keyframes() {
    // Apple's "Identifying media under speed": the in point in the media is the value of the speedkfin keyframe.
    // This whole 9,000 frame file plays backward and the cut shows its positions 100 to 160.
    let key = |when: i64, value: i64, flag: &str| format!("<keyframe><when>{when}</when><value>{value}</value><{flag}>TRUE</{flag}></keyframe>");
    let clip = |reverse: &str, keys: String| {
        let graph = format!("<parameter><parameterid>graphdict</parameterid><value>0</value>{keys}</parameter>");
        let filter = format!("<filter><effect><name>Time Remap</name><effectid>timeremap</effectid><parameter><parameterid>speed</parameterid><value>100</value></parameter><parameter><parameterid>reverse</parameterid><value>{reverse}</value></parameter>{graph}</effect></filter>");
        let (l, r) = open(&xmeml(&format!("<in>100</in><out>160</out>{FILE}{filter}"))).unwrap();
        let frame = NTSC.frames(l.clips().next().unwrap().source).unwrap().0;
        (frame, r)
    };
    let forward = key(0, 0, "speedkfstart") + &key(100, 100, "speedkfin") + &key(160, 160, "speedkfout") + &key(9000, 9000, "speedkfend");
    assert_eq!(clip("FALSE", forward).0, 100);
    let backward = key(0, 9000, "speedkfstart") + &key(100, 8900, "speedkfin") + &key(160, 8840, "speedkfout") + &key(9000, 0, "speedkfend");
    let (first, r) = clip("TRUE", backward);
    assert_eq!(first, 8840);
    assert!(!r.has("note", "no keyframes"), "{:?}", r.entries);
    assert!(!r.has("note", "Check its first frame"), "{:?}", r.entries);
    assert!(clip("TRUE", String::new()).1.has("note", "no keyframes"));
    // Keyframes away from the in and out points are used, with a warning.
    let (first, r) = clip("TRUE", key(90, 8910, "speedkfin") + &key(150, 8850, "speedkfout"));
    assert_eq!(first, 8850);
    assert!(r.has("note", "do not match its in and out points"), "{:?}", r.entries);
    // So are keyframes on a file that runs at another rate.
    let graph = key(100, 8900, "speedkfin") + &key(160, 8840, "speedkfout");
    let filter = remap("100", "").replace("</effect>", &format!("<parameter><parameterid>reverse</parameterid><value>TRUE</value></parameter><parameter><parameterid>graphdict</parameterid>{graph}</parameter></effect>"));
    let film = FILE.replace("<timebase>30<", "<timebase>24<");
    let (_, r) = open(&xmeml(&format!("<in>100</in><out>160</out>{film}{filter}"))).unwrap();
    assert!(r.has("note", "its file's frame rate"), "{:?}", r.entries);
}

#[test]
fn markers_outside_the_cut_are_not_moved_onto_other_footage() {
    // The clip uses frames 100 to 160. A marker on frame 50 of the file is not in the cut.
    let lines = |at: i64| {
        let (l, r) = open(&xmeml(&format!("<in>100</in><out>160</out>{FILE}<marker><name>m</name><in>{at}</in><out>-1</out></marker>"))).unwrap();
        let (text, w) = write(&l, Format::Edl).unwrap();
        assert!(!r.has("dropped", "marker"));
        (text.lines().find(|l| l.contains("LOC:")).map(String::from), w)
    };
    for at in [100, 110, 159] {
        let (line, w) = lines(at);
        assert!(line.unwrap().contains(&NTSC.timecode(at - 100, false)) && w.has("kept", "1 of 1 markers"));
    }
    for at in [50, 99, 160] {
        let (line, w) = lines(at);
        assert!(line.is_none() && w.has("dropped", "The marker \"m\"") && w.has("kept", "0 of 1 markers"), "{at}: {line:?} {:?}", w.entries);
    }
}

#[test]
fn otio_marker_notes_are_in_the_comment_field() {
    let (l, _) = open(&xmeml(&format!("<in>0</in><out>60</out>{FILE}<marker><name>m</name><comment>fix this</comment><in>5</in><out>-1</out></marker>"))).unwrap();
    let (text, _) = write(&l, Format::Otio).unwrap();
    let mut doc: Value = serde_json::from_str(&text).unwrap();
    let m = &doc["tracks"]["children"][0]["children"][0]["markers"][0];
    assert_eq!((&m["name"], &m["comment"]), (&json!("m"), &json!("fix this")));
    // Files this app saved earlier kept the note in its own metadata.
    let m = &mut doc["tracks"]["children"][0]["children"][0]["markers"][0];
    (m["comment"], m["metadata"]) = (json!(""), json!({"producer": {"note": "older"}}));
    assert_eq!(open(&doc.to_string()).unwrap().0.clips().next().unwrap().markers[0].note, "older");
}

#[test]
fn otio_marker_3_color_objects_are_kept_or_reported() {
    let go = |color: Value| {
        let mut c = oclip("a", 10.);
        c["markers"] = json!([{"OTIO_SCHEMA": "Marker.3", "name": "m", "color": color, "comment": "", "marked_range": span(2., 0., 24.)}]);
        let (l, r) = open(&otio("A", vec![c]).to_string()).unwrap();
        let color = l.clips().next().unwrap().markers[0].color.clone();
        (color, r)
    };
    assert_eq!(go(json!("RED")).0, "RED");
    let shade = |name: &str| go(json!({"OTIO_SCHEMA": "Color.1", "name": name, "r": 1.0, "g": 0.0, "b": 0.0, "a": 1.0}));
    let (color, r) = shade("RED");
    assert!(color == "RED" && r.has("simplified", "exact shade"), "{:?}", r.entries);
    let (color, r) = shade("");
    assert!(color.is_empty() && r.has("dropped", "Marker colors"), "{:?}", r.entries);
}

#[test]
fn fcpxml_offset_before_the_running_position_is_not_moved_silently() {
    let spine = |b: &str| format!("<asset-clip ref=\"a\" name=\"a\" offset=\"0s\" duration=\"4s\"/><asset-clip ref=\"a\" name=\"b\" offset=\"{b}\" duration=\"4s\"/>");
    let (l, r) = open(&fcpxml("0s", &spine("4s"))).unwrap();
    assert_eq!((places(&l)[1].1, r.entries.len()), (100, 0));
    let (l, r) = open(&fcpxml("0s", &spine("2s"))).unwrap();
    assert_eq!(places(&l)[1].1, 100);
    assert!(r.has("simplified", "moved 50 frames later"), "{:?}", r.entries);
    // Clips that meet between frames round apart, but they do not overlap.
    let fine: String = (0..9).map(|i| format!("<asset-clip ref=\"a\" name=\"c\" offset=\"{}/250s\" duration=\"106/250s\"/>", i * 106)).collect();
    let (_, r) = open(&fcpxml("0s", &fine)).unwrap();
    assert!(r.has("simplified", "between timeline frames") && !r.has("simplified", "overlaps"), "{:?}", r.entries);
}

#[test]
fn fcpxml_uneven_transition_keeps_its_offset() {
    let spine = |a: &str| format!("<asset-clip ref=\"a\" name=\"a\" {a} duration=\"4s\"/><transition offset=\"90090/25s\" duration=\"20/25s\"/><asset-clip ref=\"a\" name=\"b\" offset=\"3604s\" duration=\"4s\"/>");
    for first in ["offset=\"3600s\"", ""] {
        let (l, r) = open(&fcpxml("3600s", &spine(first))).unwrap();
        let t: Vec<_> = l.tracks[0].placed().filter_map(|(_, at, i)| i.transition().map(|t| (at, t.before, t.after))).collect();
        assert_eq!(t, [(100, 10, 10)], "first {first:?}: {:?} {:?}", places(&l), r.entries);
    }
}

#[test]
fn unused_start_timecode_is_reported() {
    let text = fcpxml("0s", "<asset-clip ref=\"a\" offset=\"0s\" duration=\"4s\"/>");
    let go = |rate, start: Option<&str>| read(text.as_bytes(), &Options { rate, start: start.map(String::from), ..Default::default() }).unwrap().2;
    assert!(go(Some(NTSC), None).has("note", "was not used"));
    assert!(go(None, Some("10:00:00:00")).has("note", "The start timecode you chose, 10:00:00:00, was not used"));
    assert!(go(None, Some("00:00:00:00")).entries.is_empty());
}
