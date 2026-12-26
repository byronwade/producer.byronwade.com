//! A plumbing studio as data: an iPhone in front, a Galaxy at 45 degrees, an iPad overhead, a bench, a wall, two lights
//! and a microphone. Give it an empty folder of your own:
//!
//!     cargo run --example my_studio -- C:/somewhere/empty
//!
//! A second run with the same folder only opens what the first one saved.
use serde_json::json;
use std::{
    error::Error,
    f64::consts::{FRAC_PI_4, PI},
    path::Path,
    time::SystemTime,
};
use studio_room::{
    readers::{camera_link, obs},
    *,
};

const YOU: Who = Who::Person;

fn main() -> Result<(), Box<dyn Error>> {
    let Some(folder) = std::env::args().nth(1) else { return Err("Give an empty folder of your own.".into()) };
    let (folder, now) = (Path::new(&folder), SystemTime::UNIX_EPOCH.elapsed()?.as_millis() as Ms);
    println!("Every number here is invented. Nothing is connected, and nothing is controlled.\n");

    let mut devices = OpenDevices::open(&folder.join("devices"))?;
    let rooms = folder.join("rooms");
    if !rooms.exists() {
        find_devices(&mut devices, now)?;
        build(&rooms, devices.registry(), now)?;
        println!("\nSaved and closed. Now the same files again, as after a restart.\n");
        devices = OpenDevices::open(&folder.join("devices"))?;
    }

    // The folder of a room has the name of its id, so files of another room in there are noticed.
    let place = std::fs::read_dir(&rooms)?.next().ok_or("There is no room in this folder.")??;
    let id = place.file_name().to_string_lossy().parse()?;
    let room = OpenRoom::open(&place.path(), id)?;
    for note in devices.notes().iter().chain(room.notes()) {
        println!("Note: {note}");
    }
    let camera = room.room().things().iter().find(|t| t.role == "Main").ok_or("The main camera is gone.")?.id;
    show(&room, devices.registry(), &back(camera, 0.3048));
    println!("\n{}", tell(room.room(), devices.registry()));
    println!("The list of devices");
    for d in devices.registry().list() {
        println!("  {} ({:?})", d.name, d.kind);
    }
    println!("  Lights are not saved here until you decide that they may be.");
    Ok(())
}

/// What the phone program and OBS would hand over.
fn find_devices(devices: &mut OpenDevices, now: Ms) -> Result<(), Box<dyn Error>> {
    let phone = |id: &str, name: &str, role: &str, system: &str| json!({"id": id, "name": name, "role": role, "system": system, "online": true, "stage": null});
    let phones = camera_link::look(&json!([
        phone("1111111111111111", "Front phone", "Main", "iPhone 18 Pro Max"),
        phone("2222222222222222", "Side phone", "Side", "Galaxy S21 Ultra"),
        phone("3333333333333333", "Overhead tablet", "Overhead", "iPad Air 5"),
    ]), now)?;
    let sound = obs::microphones(&json!({"obs_live": true, "microphones": [{"device_id": "{invented}", "name": "Desk microphone"}]}), now);
    for look in [phones, sound] {
        devices.edit(now, |d| d.look(look.clone()))?;
    }
    Ok(())
}

fn build(rooms: &Path, devices: &Registry, now: Ms) -> Result<(), Box<dyn Error>> {
    let room = Room::new("Plumbing studio");
    let mut studio = Studio { open: OpenRoom::create(&rooms.join(room.id().to_string()), room, now)?, now };
    let named = |name: &str| devices.list().iter().find(|d| d.name == name).map(|d| d.id);
    let faces = |to_the_left: f64| -> Quat { [0.0, 0.0, (to_the_left / 2.0).sin(), (to_the_left / 2.0).cos()] };
    let down: Quat = [-FRAC_PI_4.sin(), 0.0, 0.0, FRAC_PI_4.cos()];
    let new = |kind, name: &str, at| Thing { at, ..Thing::new(kind, name) };

    // Places count in meters from the floor under the front camera: right, forward, up. The bench faces the camera.
    let bench = studio.put(Thing {
        turn: Measure::typed(faces(PI), Some(1.0), ""),
        size: Measure::tape([1.8, 0.7, 0.9], 0.01),
        ..new(ThingKind::Bench, "Workbench", Measure::tape([0.0, 1.85, 0.0], 0.02))
    })?;
    let wall = studio.put(Thing {
        turn: Measure::typed(faces(0.0), Some(2.0), ""),
        ..new(ThingKind::Wall, "Wall behind the camera", Measure::typed([0.0, -0.4, 0.0], None, "about 16 in behind the lens"))
    })?;
    let front = studio.put(Thing {
        role: "Main".into(),
        device: named("Front phone"),
        turn: Measure::typed(faces(0.0), Some(2.0), ""),
        relations: vec![Relation { kind: RelationKind::AimsAt, to: bench }],
        ..new(ThingKind::Camera, "Front camera", Measure::tape([0.0, 0.0, 1.4], 0.01))
    })?;
    studio.put(Thing {
        role: "Side".into(),
        device: named("Side phone"),
        turn: Measure::guess(faces(-FRAC_PI_4), Some(5.0), Guess::ByEye),
        ..new(ThingKind::Camera, "Side camera", Measure::guess([-1.1, 0.75, 1.3], Some(0.15), Guess::PictureDepth))
    })?;
    studio.put(Thing {
        role: "Overhead".into(),
        device: named("Overhead tablet"),
        turn: Measure::typed(down, Some(3.0), "straight down"),
        ..new(ThingKind::Camera, "Overhead camera", Measure::tape([0.0, 1.85, 2.05], 0.02))
    })?;
    studio.put(Thing { role: "Key".into(), ..new(ThingKind::Light, "Key light", Measure::guess([-1.3, 0.6, 2.0], Some(0.2), Guess::ByEye)) })?;
    studio.put(Thing { role: "Fill".into(), ..new(ThingKind::Light, "Fill light", Measure::guess([1.4, 0.7, 1.8], Some(0.2), Guess::ByEye)) })?;
    // It stands on the bench and moves along with it.
    studio.put(Thing { parent: Some(bench), device: named("Desk microphone"), ..new(ThingKind::Microphone, "Microphone", Measure::typed([0.35, 0.2, 1.05], Some(0.03), "")) })?;
    studio.put(new(ThingKind::Subject, "You", Measure::guess([0.0, 2.45, 0.0], Some(0.2), Guess::ByEye)))?;
    let lens_to_bench = Distance {
        id: Id::new_v4(),
        from: Spot { thing: front, point: Point::At },
        to: Spot { thing: bench, point: Point::Front },
        along_floor: true,
        length: Measure::tape(1.49, 0.01),
    };
    studio.change(Change::PutDistance { distance: lens_to_bench })?;
    let tripod = Rule::Height { least: Some(0.6), most: Some(1.6) };
    studio.change(Change::PutLimit { limit: Limit::new(front, tripod, "The tripod goes from 60 to 160 cm.") })?;

    let idea = back(front, 0.3048);
    show(&studio.open, devices, &idea);
    println!("You: There's a wall behind it.");
    let wall_behind = Said::NotPossible { rule: None, because: "There's a wall behind it.".into(), in_the_way: Some(wall) };
    if let Some(question) = studio.open.refuse(devices, YOU, &idea, 0, wall_behind, now)? {
        println!("Question: {question}");
    }
    show(&studio.open, devices, &idea);
    println!("No limit speaks against these, up to 30 cm:");
    for free in studio.open.room().free(devices, Who::Assistant, front, 0.3) {
        let far = if free.far > 0.0 { length(free.far) } else { "not at all".into() };
        println!("  {}: {far}", free.way.words);
    }
    Ok(())
}

struct Studio {
    open: OpenRoom,
    now: Ms,
}

impl Studio {
    fn change(&mut self, change: Change) -> Result<(), Stop> {
        self.open.change(YOU, self.open.room().count(), change, self.now)
    }

    fn put(&mut self, thing: Thing) -> Result<Id, Stop> {
        let id = thing.id;
        self.change(Change::Put { thing: Box::new(thing) }).map(|()| id)
    }
}

fn back(camera: Id, far: f64) -> Idea {
    Idea { steps: vec![Step::Move { on: camera, toward: Way::back(), far }], words: format!("Move the front camera back {}.", length(far)) }
}

fn show(open: &OpenRoom, devices: &Registry, idea: &Idea) {
    let answer = open.room().judge(devices, Who::Assistant, idea);
    println!("Idea: {}\nAnswer: {}{}", idea.words, if answer.says == Ruling::No { "No. " } else { "" }, answer.because);
}
