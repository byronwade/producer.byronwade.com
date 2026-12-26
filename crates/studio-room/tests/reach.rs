//! What a setting reaches besides the thing that it names, and what may happen to a device that a take is using.
mod common;
use common::*;
use studio_room::{
    Ruling::{Ask, No, NoLimit},
    *,
};

const ALL: [Who; 3] = [Who::Person, Who::Assistant, Who::Program];

/// One phone that is a camera and a microphone here, and the plug that it gets its power from. The sound level belongs
/// to its microphone alone. No such provider exists yet.
struct Studio {
    devices: Registry,
    camera: Thing,
    microphone: Thing,
    plug: Thing,
}

fn picture(width: u32, height: u32) -> Setting {
    Setting::Picture(Picture { width, height, fps: Some(30.0) })
}

fn auto() -> Setting {
    Setting::Text("auto".into())
}

impl Studio {
    fn new() -> Studio {
        let mut devices = Registry::default();
        devices.look(look("invented", End::Complete, vec![seen(DeviceKind::Camera, KeyIs::Serial, "P1", "Front phone")])).unwrap();
        devices.look(look("plugs", End::Complete, vec![seen(DeviceKind::Sensor, KeyIs::Serial, "S1", "Smart plug")])).unwrap();
        let [phone, outlet] = [("invented", "P1"), ("plugs", "S1")].map(|(provider, key)| devices.find(provider, key).unwrap());
        let modes = || Shape::Choices { list: vec![auto(), Setting::Text("manual".into())] };
        let rows = vec![
            settable(Word::Power, Shape::Switch {}),
            settable(Word::Zoom, Shape::Range { min: 1.0, max: 5.0, step: None }),
            settable(Word::Picture, Shape::Choices { list: vec![picture(1280, 720)] }),
            settable(Word::Format, Shape::Choices { list: vec![Setting::Text("mp4".into())] }),
            settable(Word::Iso, modes()),
            settable(Word::Exposure, modes()),
            Ability { part: "microphone".into(), ..settable(Word::Gain, Shape::Range { min: -20.0, max: 20.0, step: None }) },
        ];
        devices.learn(Who::Program, phone, rows, T0).unwrap();
        devices.learn(Who::Program, outlet, vec![settable(Word::Power, Shape::Switch {})], T0).unwrap();
        let plug = Thing { device: Some(outlet), ..Thing::new(ThingKind::Sensor, "Smart plug") };
        Studio {
            devices,
            camera: Thing { device: Some(phone), part: "back camera".into(), relations: vec![powered_by(&plug)], ..front() },
            microphone: Thing { device: Some(phone), part: "microphone".into(), ..thing(ThingKind::Microphone, "Phone microphone", [0.0, -1.2, 1.4]) },
            plug,
        }
    }

    fn room(&self) -> Room {
        room_with(&[&self.plug, &self.camera, &self.microphone])
    }

    /// The same studio while a take or a test runs on one of its devices.
    fn working(&self, provider: &str, key: &str, kind: DeviceKind) -> Registry {
        let mut devices = self.devices.clone();
        let mut busy = seen(kind, KeyIs::Serial, key, "");
        busy.live.connection = Connection::InUse;
        devices.look(look(provider, End::Complete, vec![busy])).unwrap();
        devices
    }
}

fn powered_by(plug: &Thing) -> Relation {
    Relation { kind: RelationKind::PoweredBy, to: plug.id }
}

fn off(on: &Thing) -> Idea {
    set(on.id, Word::Power, Setting::On(false))
}

#[test]
fn the_plug_is_no_way_around_a_lock_on_the_power() {
    let s = Studio::new();
    let room = s.room();
    let says = |room: &Room, idea: &Idea| ALL.map(|who| room.judge(&s.devices, who, idea).says);
    assert_eq!(says(&room, &off(&s.plug)), [NoLimit; 3]);

    let edited = |id: Id, change: fn(&mut Thing)| edit(&room, Who::Person, id, change).unwrap();
    let locked: fn(&mut Thing) = |t| t.locks = [Hold::Setting(Word::Power)].into();
    let hands_off: fn(&mut Thing) = |t| t.switches.ai = false;
    // The camera itself, and the microphone that is the same phone and so has the same power.
    for held in [edited(s.camera.id, locked), edited(s.camera.id, hands_off), edited(s.microphone.id, locked)] {
        assert_eq!(says(&held, &off(&s.plug)), [NoLimit, No, No]);
    }
    let why = edited(s.camera.id, locked).judge(&s.devices, Who::Assistant, &off(&s.plug)).because;
    assert!(why.contains("Front camera is locked"), "{why}");
    // What is impossible is impossible for everybody.
    let same = off(&s.camera).steps[0].clone();
    for impossible in [Rule::Fixed { what: Hold::Setting(Word::Power) }, Rule::NotThis { step: same }] {
        assert_eq!(says(&limit(&room, &rule(s.camera.id, impossible, "It takes ten minutes to start")), &off(&s.plug)), [No; 3]);
    }
    // A plug in a plug, and two that are wrongly said to feed each other.
    let strip = Thing { device: Some(Id::new_v4()), ..Thing::new(ThingKind::Sensor, "Power strip") };
    let chained = put(&edited(s.camera.id, locked), &strip);
    let chained = edit(&chained, Who::Person, s.plug.id, |t| t.relations = vec![powered_by(&strip)]).unwrap();
    assert_eq!(chained.judge(&s.devices, Who::Assistant, &off(&strip)).says, No);
    let round = edit(&chained, Who::Person, strip.id, |t| t.relations = vec![powered_by(&s.plug)]).unwrap();
    assert_eq!(round.judge(&s.devices, Who::Assistant, &off(&strip)).says, No);

    // Only the power goes through a cable, and only from the plug to what hangs on it.
    let on_the_plug = edited(s.plug.id, locked);
    assert_eq!(says(&on_the_plug, &off(&s.camera)), [NoLimit; 3]);
    let beside = edit(&edited(s.camera.id, locked), Who::Person, s.camera.id, |t| t.relations = vec![Relation { kind: RelationKind::BelongsTo, to: s.plug.id }]).unwrap();
    assert_eq!(says(&beside, &off(&s.plug)), [NoLimit; 3]);
}

#[test]
fn what_is_switched_off_in_studio_is_not_reached_by_its_other_name() {
    let s = Studio::new();
    let room = s.room();
    let words = |room: &Room, on: &Thing| -> Vec<Word> { room.controls(&s.devices, on.id).iter().filter_map(|c| c.ability.word()).collect() };
    assert!(words(&room, &s.microphone).contains(&Word::Power) && words(&room, &s.microphone).contains(&Word::Gain));

    let unused = edit(&room, Who::Person, s.camera.id, |t| t.switches.enabled = false).unwrap();
    let says = |idea: &Idea| ALL.map(|who| unused.judge(&s.devices, who, idea).says);
    assert_eq!(says(&off(&s.microphone)), [No; 3]);
    assert!(unused.judge(&s.devices, Who::Person, &off(&s.microphone)).because.contains("Front camera is switched off in Studio"));
    // Its own part is still there, and a screen shows no control that would be refused.
    assert_eq!(says(&set(s.microphone.id, Word::Gain, Setting::Number(3.0))), [NoLimit; 3]);
    assert_eq!(words(&unused, &s.microphone), [Word::Gain]);
    // The plug is the person's own. Nobody else takes the power from a device that Studio must not use.
    assert_eq!(says(&off(&s.plug)), [NoLimit, No, No]);
}

#[test]
fn an_automatic_exposure_meets_what_was_said_about_the_iso() {
    let s = Studio::new();
    let room = s.room();
    let says = |room: &Room, what, to: &str| ALL.map(|who| room.judge(&s.devices, who, &set(s.camera.id, what, Setting::Text(to.into()))).says);
    for (what, other) in [(Word::Exposure, Word::Iso), (Word::Iso, Word::Exposure)] {
        assert_eq!(says(&room, what, "auto"), [NoLimit; 3]);
        // The camera then chooses both, and nobody knows what it chooses.
        let at_most = limit(&room, &rule(s.camera.id, Rule::Range { what: other, least: None, most: Some(800.0) }, "It gets grainy"));
        assert_eq!((says(&at_most, what, "auto"), says(&at_most, what, "manual")), ([Ask; 3], [NoLimit; 3]), "{what:?}");
        let locked = edit(&room, Who::Person, s.camera.id, |t| t.locks = [Hold::Setting(other)].into()).unwrap();
        assert_eq!((says(&locked, what, "auto"), says(&locked, what, "manual")), ([NoLimit, No, No], [NoLimit; 3]), "{what:?}");
        // Also through the other name of the phone.
        let locked = edit(&room, Who::Person, s.microphone.id, |t| t.locks = [Hold::Setting(other)].into()).unwrap();
        assert_eq!(says(&locked, what, "auto"), [NoLimit, No, No]);
    }
    let zoom = limit(&room, &rule(s.camera.id, Rule::Range { what: Word::Zoom, least: None, most: Some(2.0) }, "It gets soft"));
    assert_eq!(says(&zoom, Word::Exposure, "auto"), [NoLimit; 3]);
}

#[test]
fn a_running_take_is_asked_about_first() {
    let s = Studio::new();
    let room = s.room();
    let small = set(s.camera.id, Word::Picture, picture(1280, 720));
    let format = set(s.camera.id, Word::Format, Setting::Text("mp4".into()));
    let zoom = set(s.camera.id, Word::Zoom, Setting::Number(2.0));
    let gain = set(s.microphone.id, Word::Gain, Setting::Number(3.0));
    let says = |devices: &Registry, idea: &Idea| {
        ALL.map(|who| {
            let verdict = room.judge(devices, who, idea);
            assert_eq!(verdict.enough_for_a_machine(), verdict.says == NoLimit);
            verdict.says
        })
    };
    let everything = [&off(&s.camera), &small, &format, &off(&s.microphone), &off(&s.plug), &zoom, &gain];
    for idea in everything {
        assert_eq!(says(&s.devices, idea), [NoLimit; 3], "{idea:?}");
    }
    assert_eq!([&s.camera, &s.microphone, &s.plug].map(|t| room.in_use(&s.devices, t.id)), [false; 3]);

    // Whatever would end or spoil the file is asked about, whoever it comes from and by whatever name.
    let take = s.working("invented", "P1", DeviceKind::Camera);
    assert_eq!(take.row(s.camera.device.unwrap()).unwrap().connection(), Connection::InUse);
    for idea in &everything[..5] {
        assert_eq!(says(&take, idea), [Ask; 3], "{idea:?}");
    }
    // A hand on the zoom is the person's own business during a take, and nobody else's.
    for idea in &everything[5..] {
        assert_eq!(says(&take, idea), [NoLimit, Ask, Ask], "{idea:?}");
    }
    let why = room.judge(&take, Who::Assistant, &off(&s.plug)).because;
    assert!(why.contains("Front camera is in use"), "{why}");
    assert_eq!([&s.camera, &s.microphone, &s.plug].map(|t| room.in_use(&take, t.id)), [true; 3]);
    // A no stays a no.
    let locked = edit(&room, Who::Person, s.camera.id, |t| t.locks = [Hold::Setting(Word::Power)].into()).unwrap();
    assert_eq!(locked.judge(&take, Who::Assistant, &off(&s.plug)).says, No);
}

#[test]
fn a_camera_behind_a_card_is_in_use_when_the_card_is() {
    let mut s = Studio::new();
    s.devices.look(look("cards", End::Complete, vec![seen(DeviceKind::Camera, KeyIs::Port, "C1", "Capture card")])).unwrap();
    let card = s.devices.find("cards", "C1").unwrap();
    s.devices.plug(Who::Person, s.camera.device.unwrap(), Some(Through { device: card, input: String::new() })).unwrap();
    let room = s.room();
    assert_eq!(room.judge(&s.devices, Who::Assistant, &off(&s.camera)).says, NoLimit);
    let take = s.working("cards", "C1", DeviceKind::Camera);
    assert_eq!([&s.camera, &s.plug].map(|t| room.judge(&take, Who::Assistant, &off(t)).says), [Ask; 2]);
    assert!(take.in_use(card) && take.in_use(s.camera.device.unwrap()) && !take.in_use(s.plug.device.unwrap()));
}

#[test]
fn a_take_that_studio_records_itself_is_asked_about_too() {
    let mut s = Studio::new();
    let (room, phone) = (s.room(), s.camera.device.unwrap());
    // DroidCam reaches this one through Wi-Fi, so only a scene has ever named it.
    let through_wifi = seen(DeviceKind::Camera, KeyIs::Address, "192.0.2.20:4747", "Phone through DroidCam");
    s.devices.uses(vec![Use { provider: "droidcam".into(), source: "Side".into(), device: through_wifi }], T0);
    let side = s.devices.find("droidcam", "192.0.2.20:4747").unwrap();
    let side_camera = Thing { device: Some(side), ..thing(ThingKind::Camera, "Side camera", [1.5, -1.5, 1.4]) };
    let room = put(&room, &side_camera);
    let says = |devices: &Registry| ALL.map(|who| room.judge(devices, who, &off(&s.plug)).says);
    let told = |devices: &Registry| tell(&room, devices).matches("(in use)").count();

    // No list of OBS says what is being recorded, and each look replaces what the last one said.
    s.devices.recording(vec![phone, side]);
    for end in [End::Complete, End::Partial, End::Failed("It does not answer.".into())] {
        s.devices.look(look("invented", end, vec![seen(DeviceKind::Camera, KeyIs::Serial, "P1", "Front phone")])).unwrap();
        assert!(s.devices.in_use(phone) && s.devices.in_use(side) && room.in_use(&s.devices, s.plug.id));
        assert_eq!((says(&s.devices), told(&s.devices)), ([Ask; 3], 3), "both cameras and the microphone");
    }
    // A phone that has gone is not called present because of that.
    s.devices.look(look("invented", End::Complete, vec![])).unwrap();
    assert_eq!((s.devices.row(phone).unwrap().connection(), told(&s.devices)), (Connection::Away, 1));

    s.devices.recording(vec![]);
    assert!(!s.devices.in_use(phone) && !s.devices.in_use(side));
    assert_eq!((says(&s.devices), told(&s.devices)), ([NoLimit; 3], 0));
}

#[test]
fn a_switch_during_a_take_asks_once_and_then_does_it() {
    let s = Studio::new();
    let row = s.devices.row(s.camera.device.unwrap());
    type Flip = fn(&mut Switches);
    let wishes = |change: Flip, recording| {
        let mut next = s.camera.switches.clone();
        change(&mut next);
        s.camera.wishes(&next, row.as_ref(), recording)
    };
    let changes: [(Flip, Vec<Wish>); 3] = [
        (|n| n.enabled = false, vec![Wish::StopUsing]),
        (|n| n.power = Some(Power::Off), vec![Wish::Power(false)]),
        (|n| (n.enabled, n.power) = (false, Some(Power::Off)), vec![Wish::StopUsing, Wish::Power(false)]),
    ];
    for (change, then) in changes {
        assert_eq!(wishes(change, true), [Wish::AskBeforeStopping]);
        assert_eq!(wishes(change, false), then, "what the app does after a yes");
    }
    // Neither of these ends a take.
    assert_eq!(wishes(|n| n.power = Some(Power::On), true), [Wish::Power(true)]);
    assert_eq!(wishes(|n| n.records = Some(false), true), [Wish::NextTake(false)]);
}
