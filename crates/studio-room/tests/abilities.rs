//! REAL-02: every device says what it can really do, and who says so. No value here comes from a real device.
mod common;
use common::*;
use studio_room::*;

fn camera() -> (Registry, Id) {
    let mut devices = Registry::default();
    devices.look(look("camera-link", End::Complete, vec![seen(DeviceKind::Camera, KeyIs::Pairing, "p1", "Phone")])).unwrap();
    let id = devices.find("camera-link", "p1").unwrap();
    (devices, id)
}

fn picture(width: u32, height: u32, fps: f64) -> Setting {
    Setting::Picture(Picture { width, height, fps: Some(fps) })
}

fn tried(asked: Setting, works: Option<bool>, when: Ms) -> Tried {
    Tried { got: works.map(|_| asked.clone()), asked, works, why: String::new(), when }
}

fn tests(list: Vec<Tried>, when: Ms) -> Ability {
    let mut row = ability(Word::Picture, "back camera", Answer::Yes, Some(Shape::Tried { list }), Source::Frames);
    row.known.when = when;
    row
}

#[test]
fn the_mark_comes_from_who_said_it() {
    use Source::*;
    for by in [File, Frames, Meter] {
        assert_eq!(by.mark(), Mark::Measured);
    }
    for by in [Maker, Standard, Device, Driver, Browser, Person] {
        assert_eq!(by.mark(), Mark::Documented);
    }
    assert_eq!(Nobody.mark(), Mark::Unknown);
    // A row without an answer is unknown, whoever wrote it.
    assert_eq!(ability(Word::Focus, "", Answer::Unknown, None, Browser).mark(), Mark::Unknown);
    // The file has no field for the mark, so nobody can write "measured" into it.
    let mut row = serde_json::to_value(ability(Word::Focus, "", Answer::Yes, None, Browser)).unwrap();
    assert!(row.get("mark").is_none());
    row["mark"] = "measured".into();
    assert!(serde_json::from_value::<Ability>(row).is_err());
}

#[test]
fn every_word_of_the_request_has_a_line_from_the_start() {
    let (devices, id) = camera();
    let sheet = devices.row(id).unwrap().sheet();
    use Word::*;
    for word in [Picture, Format, Focus, Exposure, WhiteBalance, Zoom, RecordedPicture, Storage, Battery, Power] {
        let line = sheet.iter().find(|l| l.what == What::Word(word)).unwrap_or_else(|| panic!("no line for {word:?}"));
        assert_eq!((line.mark, line.words.as_str()), (Mark::Unknown, "Not known"), "{word:?}");
    }
    let mut lights = Registry::default();
    lights.look(look("key-light", End::Complete, vec![seen(DeviceKind::Light, KeyIs::Serial, "1", "Light")])).unwrap();
    let sheet = lights.list()[0].sheet();
    for word in [Level, ColorTemperature, Channels, Power] {
        assert!(sheet.iter().any(|l| l.what == What::Word(word) && l.mark == Mark::Unknown), "{word:?}");
    }
}

#[test]
fn an_hdmi_camera_shows_a_picture_and_no_focus_slider() {
    let mut devices = Registry::default();
    devices.look(look("windows-camera", End::Complete, vec![seen(DeviceKind::Camera, KeyIs::Port, "card", "Capture card")])).unwrap();
    let card = devices.find("windows-camera", "card").unwrap();
    let list = vec![picture(1920, 1080, 60.0)];
    devices.learn(Who::Program, card, vec![ability(Word::Picture, "", Answer::Yes, Some(Shape::Choices { list }), Source::Driver)], T0).unwrap();
    let camera = devices.add(Who::Person, DeviceKind::Camera, "Cinema camera", "Main", T0).unwrap();
    devices.plug(Who::Person, camera, Some(Through { device: card, input: "HDMI".into() })).unwrap();
    let row = devices.row(camera).unwrap();
    assert_eq!((row.picture, row.controls()), (Some(card), vec![]));
    assert!(row.sheet().iter().any(|l| l.what == What::Word(Word::Focus) && l.words == "Not known"));
}

#[test]
fn a_control_needs_a_yes_a_way_to_set_it_and_a_link_that_is_there_now() {
    let (mut devices, id) = camera();
    let zoom = |answer, set| Ability { set, ..ability(Word::Zoom, "", answer, Some(Shape::Range { min: 1.0, max: 5.0, step: None }), Source::Device) };
    for (row, controls) in [
        (zoom(Answer::Yes, None), 0),
        (Ability { value: None, ..zoom(Answer::No, None) }, 0),
        (Ability { value: None, ..zoom(Answer::Unknown, None) }, 0),
        (zoom(Answer::Yes, Some(Reply::Device)), 1),
    ] {
        devices.learn(Who::Program, id, vec![row], T0).unwrap();
        assert_eq!(devices.row(id).unwrap().controls().len(), controls);
    }
    for (end, seen) in [(End::Complete, vec![]), (End::Partial, vec![]), (End::Failed("No answer".into()), vec![])] {
        let mut gone = devices.clone();
        gone.look(look("camera-link", end, seen)).unwrap();
        assert_eq!(gone.row(id).unwrap().controls(), vec![], "a slider must not stand for something that is not there");
    }
}

#[test]
fn after_pairing_again_the_link_that_is_there_now_counts() {
    let (mut devices, old) = camera();
    let zoom = |max| settable(Word::Zoom, Shape::Range { min: 1.0, max, step: None });
    let recorded = ability(Word::RecordedPicture, "", Answer::Yes, Some(Shape::Fact { value: picture(3840, 2160, 30.0) }), Source::File);
    devices.learn(Who::Program, old, vec![zoom(5.0), recorded], T0).unwrap();
    devices.look(look("camera-link", End::Complete, vec![seen(DeviceKind::Camera, KeyIs::Pairing, "p2", "Phone")])).unwrap();
    let new = devices.find("camera-link", "p2").unwrap();
    devices.same(Who::Person, new, old).unwrap();
    assert_eq!(devices.row(old).unwrap().controls(), vec![], "the old pairing could zoom, and it is gone");
    devices.learn(Who::Program, new, vec![zoom(3.0)], T0).unwrap();
    let row = devices.row(old).unwrap();
    let controls = row.controls();
    assert_eq!((controls.len(), controls[0].entry), (1, new));
    assert_eq!(controls[0].ability.value, Some(Shape::Range { min: 1.0, max: 3.0, step: None }));
    // What the old pairing recorded is still true for this phone.
    let (entry, fact) = row.fact("", Word::RecordedPicture).unwrap();
    assert_eq!((entry.id, fact.mark()), (old, Mark::Measured));
    // Apart again, each has its own facts.
    devices.split(Who::Person, new).unwrap();
    assert!(devices.row(new).unwrap().fact("", Word::RecordedPicture).is_none());
}

#[test]
fn a_short_test_keeps_the_numbers_of_the_full_one() {
    let (mut devices, id) = camera();
    let recorded = ability(Word::RecordedPicture, "back camera", Answer::Yes, Some(Shape::Fact { value: picture(3840, 2160, 29.9) }), Source::File);
    let (uhd, hd, slow) = (picture(3840, 2160, 30.0), picture(1920, 1080, 60.0), picture(1280, 720, 30.0));
    devices.learn(Who::Program, id, vec![recorded, tests(vec![tried(uhd.clone(), Some(true), 10), tried(hd.clone(), Some(true), 10), tried(slow.clone(), Some(true), 10)], 10)], T0).unwrap();
    // The second test stops early: one size again, one that could not be counted, and no recording.
    devices.learn(Who::Program, id, vec![tests(vec![tried(uhd.clone(), Some(false), 20), tried(hd.clone(), None, 20)], 20)], T0).unwrap();
    let row = devices.row(id).unwrap();
    assert_eq!(row.fact("back camera", Word::RecordedPicture).unwrap().1.mark(), Mark::Measured);
    let Some(Shape::Tried { list }) = &row.fact("back camera", Word::Picture).unwrap().1.value else { panic!() };
    let works = |s: &Setting| list.iter().find(|t| t.asked == *s).map(|t| (t.works, t.when));
    assert_eq!([works(&uhd), works(&hd), works(&slow)], [Some((Some(false), 20)), Some((Some(true), 10)), Some((Some(true), 10))]);
    assert_eq!(list.len(), 3);
    // An old report that is read late changes nothing.
    let before = devices.clone();
    devices.learn(Who::Program, id, vec![tests(vec![tried(uhd, Some(true), 5)], 5)], T0).unwrap();
    assert_eq!(devices, before);
}

#[test]
fn a_dead_zone_stays_dead_until_someone_says_or_measures_otherwise() {
    let mut devices = Registry::default();
    devices.look(look("art-net", End::Complete, vec![seen(DeviceKind::Light, KeyIs::Serial, "A", "Light array")])).unwrap();
    let id = devices.find("art-net", "A").unwrap();
    let profile = |when| -> Vec<Ability> {
        (1..=48)
            .map(|n| {
                let mut row = settable(Word::Level, Shape::Range { min: 0.0, max: 100.0, step: None });
                row.part = format!("zone {n}");
                row.set = Some(Reply::Never);
                row.known = Known { by: Source::Maker, name: "Profile".into(), when, report: String::new() };
                row
            })
            .collect()
    };
    let controls = |devices: &Registry| devices.row(id).unwrap().controls().len();
    devices.learn(Who::Program, id, profile(1), T0).unwrap();
    assert_eq!(controls(&devices), 48);
    let mut dead = ability(Word::Level, "zone 17", Answer::No, None, Source::Person);
    dead.known.when = 2;
    assert!(devices.learn(Who::Program, id, vec![dead.clone()], T0).is_err(), "a program cannot speak for the person");
    devices.learn(Who::Person, id, vec![dead], T0).unwrap();
    devices.learn(Who::Program, id, profile(3), T0).unwrap();
    assert_eq!((controls(&devices), devices.row(id).unwrap().fact("zone 17", Word::Level).unwrap().1.answer), (47, Answer::No));
    // A meter saw it light up later.
    let mut lit = ability(Word::Level, "zone 17", Answer::Yes, None, Source::Meter);
    lit.known.when = 4;
    devices.learn(Who::Program, id, vec![lit], T0).unwrap();
    assert_eq!(controls(&devices), 48);
}

#[test]
fn what_somebody_types_is_never_a_measurement() {
    use Source::*;
    let (devices, id) = camera();
    let may = |who, by| {
        let row = ability(Word::RecordedPicture, "", Answer::Yes, Some(Shape::Fact { value: picture(3840, 2160, 30.0) }), by);
        devices.clone().learn(who, id, vec![row], T0).is_ok()
    };
    for by in [File, Frames, Meter, Device, Driver, Browser] {
        assert_eq!([Who::Person, Who::Program, Who::Assistant].map(|who| may(who, by)), [false, true, false], "{by:?}");
    }
    // A person can say what they know, and what a manual says.
    assert_eq!([Person, Maker, Standard].map(|by| may(Who::Person, by)), [true; 3]);
    assert_eq!([Person, Maker, Standard].map(|by| may(Who::Program, by)), [false, true, true]);
    assert_eq!([Person, Maker, Standard].map(|by| may(Who::Assistant, by)), [false; 3]);
}

#[test]
fn a_fact_says_where_it_comes_from_and_when() {
    let (devices, id) = camera();
    let says = |by, name: &str, when| {
        let mut row = ability(Word::Zoom, "", Answer::Yes, Some(Shape::Range { min: 1.0, max: 10.0, step: None }), by);
        row.known = Known { by, name: name.into(), when, report: String::new() };
        devices.clone().learn(Who::Program, id, vec![row], T0)
    };
    for paper in [Source::Maker, Source::Standard] {
        assert!(says(paper, "Manual, page 41", T0).is_ok());
        assert!(says(paper, " ", T0).unwrap_err().contains("page"), "a document that nobody can look up");
    }
    assert!(says(Source::Device, "", T0).is_ok(), "a device is there to be asked again");
    assert!(says(Source::Device, "", 0).is_err(), "nobody can say when");
}

#[test]
fn a_wrong_clock_does_not_freeze_a_fact() {
    const DAY: Ms = 86_400_000;
    let (mut devices, id) = camera();
    let recorded = |by, width, when| {
        let mut row = ability(Word::RecordedPicture, "", Answer::Yes, Some(Shape::Fact { value: picture(width, 1080, 30.0) }), by);
        row.known.when = when;
        row
    };
    let sound = |when| Ability { what: What::Word(Word::RecordedSound), value: None, ..recorded(Source::File, 1, when) };
    let hd = picture(1920, 1080, 60.0);
    let shows = |devices: &Registry| match &devices.row(id).unwrap().fact("", Word::RecordedPicture).unwrap().1.value {
        Some(Shape::Fact { value: Setting::Picture(p) }) => p.width,
        other => panic!("{other:?}"),
    };
    let works = |devices: &Registry| match &devices.row(id).unwrap().fact("back camera", Word::Picture).unwrap().1.value {
        Some(Shape::Tried { list }) => list[0].works,
        other => panic!("{other:?}"),
    };
    // One day the PC was 400 days ahead.
    let ahead = T0 + 400 * DAY;
    devices.learn(Who::Program, id, vec![recorded(Source::File, 1000, ahead), sound(ahead), tests(vec![tried(hd.clone(), Some(false), ahead)], ahead)], ahead).unwrap();
    let wrong = devices.clone();

    // The next tests count, and so does the word of the person.
    devices.learn(Who::Program, id, vec![recorded(Source::File, 1920, T0 + DAY), tests(vec![tried(hd.clone(), Some(true), T0 + DAY)], T0 + DAY)], T0 + DAY + 5).unwrap();
    assert_eq!((shows(&devices), works(&devices)), (1920, Some(true)));
    let mut typed = wrong.clone();
    typed.learn(Who::Person, id, vec![recorded(Source::Person, 2000, T0 + DAY)], T0 + DAY).unwrap();
    assert_eq!(shows(&typed), 2000);
    // Nobody knows any more when the old ones were, and the sheet does not make a date up.
    let when = |devices: &Registry, by| devices.row(id).unwrap().entries.iter().flat_map(|e| &e.abilities).find(|a| a.known.by == by && a.word() == Some(Word::RecordedPicture)).unwrap().known.when;
    assert_eq!((when(&typed, Source::File), when(&typed, Source::Person)), (0, T0 + DAY));
    // What nobody has said anything new about keeps its date.
    assert_eq!(devices.row(id).unwrap().fact("", Word::RecordedSound).unwrap().1.known.when, ahead);

    // The report itself can come from the wrong clock and be read when it is right again. It was not made later than now.
    let mut late = wrong.clone();
    late.learn(Who::Program, id, vec![recorded(Source::File, 1280, ahead)], T0 + 2 * DAY).unwrap();
    assert_eq!((shows(&late), when(&late, Source::File)), (1280, T0 + 2 * DAY));
    late.learn(Who::Program, id, vec![recorded(Source::File, 720, T0 + 3 * DAY)], T0 + 3 * DAY).unwrap();
    assert_eq!(shows(&late), 720);

    // The same phone, paired again: what the old pairing said on that day does not count more either.
    let mut again = wrong.clone();
    again.look(look("camera-link", End::Complete, vec![seen(DeviceKind::Camera, KeyIs::Pairing, "p2", "Phone")])).unwrap();
    let new = again.find("camera-link", "p2").unwrap();
    again.same(Who::Person, new, id).unwrap();
    again.learn(Who::Program, new, vec![recorded(Source::File, 1920, T0 + DAY)], T0 + DAY).unwrap();
    assert_eq!(shows(&again), 1920);

    // A clock that is behind is no better: what comes in last was said last.
    devices.learn(Who::Program, id, vec![recorded(Source::File, 640, 1000)], 1000).unwrap();
    assert_eq!(shows(&devices), 640);
}

#[test]
fn a_provider_that_forgot_to_convert_is_refused() {
    let (mut devices, id) = camera();
    let range = |what, min, max| ability(what, "", Answer::Yes, Some(Shape::Range { min, max, step: None }), Source::Device);
    let fact = |what, value| ability(what, "", Answer::Yes, Some(Shape::Fact { value }), Source::Device);
    let number = Setting::Number;
    let wrong = [
        range(Word::Level, 0.0, 255.0),
        range(Word::ColorTemperature, 143.0, 344.0), // mired
        range(Word::Zoom, 5.0, 1.0),
        range(Word::Zoom, 1.0, f64::INFINITY),
        range(Word::Torch, 0.0, 1.0),
        fact(Word::Battery, number(f64::NAN)),
        fact(Word::Battery, Setting::On(true)),
        fact(Word::Focus, Setting::Text("sharp".into())),
        fact(Word::RecordedPicture, picture(0, 0, 0.0)),
        ability(Word::Zoom, "", Answer::Yes, Some(Shape::Switch {}), Source::Device),
        ability(Word::Zoom, "", Answer::Yes, None, Source::Nobody),
        ability(Word::Zoom, "", Answer::No, None, Source::Nobody),
        Ability { set: Some(Reply::Echo), ..fact(Word::Battery, number(50.0)) },
        Ability { set: Some(Reply::Echo), ..ability(Word::Zoom, "", Answer::Unknown, None, Source::Browser) },
        Ability { what: What::Other("zoom_ratio".into()), ..settable(Word::Zoom, Shape::Range { min: 1.0, max: 5.0, step: None }) },
        Ability { what: What::Other(" ".into()), ..ability(Word::Zoom, "", Answer::Yes, None, Source::Device) },
    ];
    for row in wrong {
        let words = format!("{row:?}");
        assert!(devices.learn(Who::Program, id, vec![row], T0).is_err(), "{words}");
    }
    assert!(devices.row(id).unwrap().entries[0].abilities.is_empty(), "a refused row leaves nothing behind");
    let good = [
        range(Word::Level, 1.0, 100.0),
        range(Word::ColorTemperature, 2907.0, 6993.0),
        fact(Word::Focus, Setting::Text("auto".into())),
        Ability { what: What::Other("zoom_ratio".into()), ..range(Word::Zoom, 1.0, 5.0) },
    ];
    devices.learn(Who::Program, id, good.to_vec(), T0).unwrap();
    assert!(devices.learn(Who::Assistant, id, good.to_vec(), T0).is_err(), "the assistant does not decide what a device can do");
}

#[test]
fn the_battery_is_told_live_and_never_saved() {
    let (mut devices, id) = camera();
    let half = Shape::Fact { value: Setting::Number(50.0) };
    assert!(devices.learn(Who::Program, id, vec![ability(Word::Battery, "", Answer::Yes, Some(half), Source::Browser)], T0).is_err());
    let mut phone = seen(DeviceKind::Camera, KeyIs::Pairing, "p1", "Phone");
    phone.live.now.insert(Word::Battery, Kept { value: Setting::Number(50.0), known: known(Source::Browser) });
    devices.look(look("camera-link", End::Partial, vec![phone])).unwrap();
    let battery = |d: &Registry| d.row(id).unwrap().sheet().into_iter().find(|l| l.what == What::Word(Word::Battery)).unwrap().words;
    assert!(battery(&devices).starts_with("Now 50 %"), "{}", battery(&devices));
    let saved: Registry = serde_json::from_str(&serde_json::to_string(&devices).unwrap()).unwrap();
    assert_eq!(battery(&saved), "Not known");
}

#[test]
fn a_word_that_studio_does_not_know_is_shown_and_never_a_control() {
    let (mut devices, id) = camera();
    let odd = Ability { what: What::Other("bokeh".into()), ..ability(Word::Zoom, "", Answer::Yes, Some(Shape::Fact { value: Setting::Number(3.0) }), Source::Device) };
    devices.learn(Who::Program, id, vec![odd], T0).unwrap();
    let row = devices.row(id).unwrap();
    assert!(row.sheet().iter().any(|l| l.what == What::Other("bokeh".into()) && l.words.contains('3')));
    assert_eq!(row.controls(), vec![]);
    let text = serde_json::to_string(&devices).unwrap();
    assert_eq!(serde_json::from_str::<Registry>(&text).unwrap().find("camera-link", "p1"), Some(id));
}

#[test]
fn setting_something_shows_what_came_back() {
    let number = Setting::Number;
    let last = Kept { value: number(1.0), known: known(Source::Device) };
    let show = |outcome: Outcome, reply| outcome.shown(&number(2.0), reply, Some(&last));
    let sent = show(Outcome::Sent, Reply::Never);
    assert_eq!((sent.value, sent.mark), (Some(number(2.0)), Mark::Unknown));
    assert!(sent.words.contains("cannot answer"), "{}", sent.words);
    let other = show(Outcome::Reads(number(1.8)), Reply::Device);
    assert_eq!((other.value, other.mark), (Some(number(1.8)), Mark::Documented));
    assert!(other.words.contains("1.8") && other.words.contains('2'), "it is not what was asked for: {}", other.words);
    let echo = show(Outcome::Reads(number(2.0)), Reply::Echo);
    assert!(echo.mark == Mark::Documented && echo.words.contains("Not checked"), "{}", echo.words);
    assert_eq!(show(Outcome::Seen(number(2.0)), Reply::Device).mark, Mark::Measured);
    let refused = show(Outcome::Refused("The phone is locked".into()), Reply::Device);
    assert_eq!((refused.value, refused.words.contains("The phone is locked")), (Some(number(1.0)), true));
    let silent = show(Outcome::Silent, Reply::Device);
    assert_eq!((silent.value, silent.mark, silent.words.as_str()), (None, Mark::Unknown, "Not known. Check the device."));
}
