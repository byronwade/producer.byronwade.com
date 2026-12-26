//! Many invented rooms with a hidden truth. The person only knows each number up to its likely error, and the rules
//! only know what the person knows. They must never let a thing go where it really does not fit, and never refuse
//! what surely fits. The geometry here is written a second time on purpose, with matrices.
mod common;
use common::*;
use studio_room::{Ruling::*, *};

type M3 = [[f64; 3]; 3];

struct Dice(u64);
impl Dice {
    fn one(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
    }
    fn between(&mut self, a: f64, b: f64) -> f64 {
        a + (b - a) * self.one()
    }
    fn of<T: Copy>(&mut self, list: &[T]) -> T {
        list[(self.one() * list.len() as f64) as usize]
    }
    fn way(&mut self, flat: f64) -> V3 {
        loop {
            let v = [self.between(-1.0, 1.0), self.between(-1.0, 1.0), self.between(-1.0, 1.0) * flat];
            if size(v) > 0.2 {
                return times(v, 1.0 / size(v));
            }
        }
    }
}

fn size(v: V3) -> f64 {
    v.iter().map(|x| x * x).sum::<f64>().sqrt()
}
fn times(v: V3, k: f64) -> V3 {
    v.map(|x| x * k)
}
fn plus(a: V3, b: V3) -> V3 {
    [0, 1, 2].map(|i| a[i] + b[i])
}
fn dot(a: V3, b: V3) -> f64 {
    (0..3).map(|i| a[i] * b[i]).sum()
}
fn apply(m: &M3, v: V3) -> V3 {
    [0, 1, 2].map(|i| dot(m[i], v))
}
fn flip(m: &M3) -> M3 {
    [0, 1, 2].map(|i| [0, 1, 2].map(|j| m[j][i]))
}
fn matrix([x, y, z, w]: Quat) -> M3 {
    [
        [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y - z * w), 2.0 * (x * z + y * w)],
        [2.0 * (x * y + z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z - x * w)],
        [2.0 * (x * z - y * w), 2.0 * (y * z + x * w), 1.0 - 2.0 * (x * x + y * y)],
    ]
}
fn about(axis: V3, degrees: f64) -> Quat {
    let (s, c) = (degrees.to_radians() / 2.0).sin_cos();
    [axis[0] * s, axis[1] * s, axis[2] * s, c]
}
fn mix(a: Quat, b: Quat) -> Quat {
    let ([ax, ay, az, aw], [bx, by, bz, bw]) = (a, b);
    let q = [aw * bx + ax * bw + ay * bz - az * by, aw * by - ax * bz + ay * bw + az * bx, aw * bz + ax * by - ay * bx + az * bw, aw * bw - ax * bx - ay * by - az * bz];
    let n = q.iter().map(|x| x * x).sum::<f64>().sqrt();
    q.map(|x| x / n)
}

/// How it really is.
#[derive(Clone, Copy)]
struct True {
    at: V3,
    turn: Quat,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum What {
    Camera,
    Stand,
    /// What is in the way.
    Bench,
    /// The phone of the camera under a second name.
    Microphone,
}

#[derive(Clone)]
struct World {
    stand: Option<True>,
    camera: True, // counted from the stand, if there is one
    bench: True,
    /// How much closer the front of the bench and of the stand came because they were turned.
    swung: [f64; 2],
    microphone: True,
    /// It is really a part of the phone and no clip-on, so it takes the camera along.
    built_in: bool,
}

impl World {
    fn camera(&self) -> (V3, M3) {
        let own = matrix(self.camera.turn);
        match self.stand {
            None => (self.camera.at, own),
            Some(s) => {
                let m = matrix(s.turn);
                (plus(s.at, apply(&m, self.camera.at)), flip(&[0, 1, 2].map(|i| apply(&m, [own[0][i], own[1][i], own[2][i]]))))
            }
        }
    }
    /// A level direction of a thing, in the room.
    fn level(&self, what: What, dir: V3) -> V3 {
        let m = match what {
            What::Camera => self.camera().1,
            What::Stand => matrix(self.stand.unwrap().turn),
            What::Bench => matrix(self.bench.turn),
            What::Microphone => matrix(self.microphone.turn),
        };
        let forward = apply(&m, [0.0, 1.0, 0.0]);
        let flat = forward[0].hypot(forward[1]);
        let (s, c) = (-forward[0] / flat, forward[1] / flat);
        [dir[0] * c - dir[1] * s, dir[0] * s + dir[1] * c, dir[2]]
    }
    fn go(&mut self, what: What, way: &Way, far: f64) {
        let by = times(if way.frame == Frame::Room { way.dir } else { self.level(what, way.dir) }, far);
        match (what, &mut self.stand) {
            (What::Bench, _) => self.bench.at = plus(self.bench.at, by),
            (What::Stand, Some(s)) => s.at = plus(s.at, by),
            (What::Microphone, _) if !self.built_in => self.microphone.at = plus(self.microphone.at, by),
            (_, Some(s)) => self.camera.at = plus(self.camera.at, apply(&flip(&matrix(s.turn)), by)),
            (_, None) => self.camera.at = plus(self.camera.at, by),
        }
    }
    fn turn(&mut self, dice: &mut Dice, what: What, to: Quat) {
        if self.built_in && what != What::Bench {
            self.microphone.turn = about([0.0, 0.0, 1.0], dice.between(-180.0, 180.0));
        }
        match what {
            What::Camera => self.camera.turn = to,
            What::Stand => {
                self.stand.as_mut().unwrap().turn = to;
                self.swung[1] += dice.between(-0.3, 0.3);
            }
            What::Bench => {
                self.bench.turn = to;
                self.swung[0] += dice.between(-0.3, 0.3);
            }
            What::Microphone => {
                self.microphone.turn = to;
                if self.built_in {
                    // It turns around another point than the lens.
                    self.camera.turn = mix(about([0.0, 0.0, 1.0], dice.between(-180.0, 180.0)), self.camera.turn);
                    self.camera.at = plus(self.camera.at, times(dice.way(1.0), dice.between(0.0, 0.15)));
                }
            }
        }
    }
}

/// What the person writes down: true up to the error.
fn told(dice: &mut Dice, real: V3, error: f64) -> Measure<V3> {
    let off = dice.between(0.0, error);
    Measure::tape(plus(real, times(dice.way(1.0), off)), error)
}
fn told_turn(dice: &mut Dice, real: Quat, error: f64) -> Measure<Quat> {
    let off = dice.between(0.0, error);
    Measure::tape(mix(about(dice.way(1.0), off), real), error)
}

fn any_way(dice: &mut Dice) -> Way {
    let plain = [[0.0, -1.0, 0.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0, -1.0]];
    let dir = if dice.one() < 0.6 { dice.of(&plain) } else { dice.way(0.5) };
    Way { frame: dice.of(&[Frame::Own, Frame::Room]), dir, words: "some way".into() }
}

fn by_doubt(room: &Room, thing: Id) -> Room {
    by(room, Who::Assistant, Change::Doubt { thing, why: "It looks different in the picture".into() }).unwrap()
}

struct Case {
    world: World,
    room: Room,
    camera: Thing,
    /// Everything that can move, and which thing it is in the room.
    things: Vec<(What, Id)>,
    /// What stops the camera: one wall, or one below it and one above it.
    walls: Vec<Hidden>,
    /// Something was moved, and Studio only knows that this may be so.
    bumped: bool,
}

/// What really stops the camera on one side.
#[derive(Clone, Copy)]
struct Hidden {
    /// Its direction in the room.
    normal: V3,
    /// Where the camera stood.
    from: V3,
    gap: f64,
    /// Without a distance the person allowed 1 cm of play, once. For a height always.
    play: f64,
    /// What is in the way on this side, and where that stood.
    named: Option<(What, V3)>,
}

impl World {
    fn place(&self, what: What) -> V3 {
        match what {
            What::Camera => self.camera().0,
            What::Stand => self.stand.unwrap().at,
            What::Bench => self.bench.at,
            What::Microphone => self.microphone.at,
        }
    }
}

impl Hidden {
    /// How much farther the camera could go.
    fn left(&self, world: &World) -> f64 {
        let closer = self.named.map_or(0.0, |(what, stood)| world.swung[usize::from(what == What::Stand)] - dot(plus(world.place(what), times(stood, -1.0)), self.normal));
        self.gap - closer - dot(plus(world.camera().0, times(self.from, -1.0)), self.normal)
    }
}

/// One room with one limit. `bumped` moves a thing without anybody measuring, and somebody says so.
fn case(dice: &mut Dice, mut bumped: bool) -> Case {
    let tilt = |dice: &mut Dice| mix(about([0.0, 0.0, 1.0], dice.between(-180.0, 180.0)), about([1.0, 0.0, 0.0], dice.between(-75.0, 40.0)));
    let camera = True { at: [dice.between(-2.0, 2.0), dice.between(-2.0, 2.0), dice.between(0.5, 2.0)], turn: tilt(dice) };
    let level = |dice: &mut Dice| about([0.0, 0.0, 1.0], dice.between(-180.0, 180.0));
    let bench = True { at: [dice.between(-2.0, 2.0), dice.between(-2.0, 2.0), 0.0], turn: level(dice) };
    let microphone = True { at: camera.at, turn: level(dice) };
    let mut world = World { stand: None, camera, bench, swung: [0.0; 2], microphone, built_in: dice.one() < 0.7 };
    if dice.one() < 0.4 {
        world.stand = Some(True { at: [dice.between(-2.0, 2.0), dice.between(-2.0, 2.0), 0.0], turn: about([0.0, 0.0, 1.0], dice.between(-180.0, 180.0)) });
        world.camera.at = [dice.between(-0.3, 0.3), dice.between(-0.3, 0.3), dice.between(0.5, 1.8)];
    }
    let (place, angle) = (dice.of(&[0.002, 0.01, 0.05, 0.2]), dice.of(&[0.5, 2.0, 10.0, 30.0]));
    let write = |dice: &mut Dice, thing: &mut Thing, real: True| {
        thing.at = told(dice, real.at, place);
        thing.turn = told_turn(dice, real.turn, angle);
    };
    let stand = world.stand.map(|s| {
        let mut t = Thing::new(ThingKind::Object, "Stand");
        write(dice, &mut t, s);
        t
    });
    let phone = Some(Id::new_v4());
    let mut camera = Thing { parent: stand.as_ref().map(|s| s.id), device: phone, ..Thing::new(ThingKind::Camera, "Camera") };
    write(dice, &mut camera, world.camera);
    let mut bench = Thing::new(ThingKind::Bench, "Bench");
    write(dice, &mut bench, world.bench);
    // Nobody said what it stands on, so nobody can tell whether it is a part of the phone or a clip-on.
    let mut microphone = Thing { device: phone, ..Thing::new(ThingKind::Microphone, "Phone microphone") };
    write(dice, &mut microphone, world.microphone);
    // Sometimes nobody has measured one of them yet when the limit is made, and somebody does it later.
    let whole = camera.clone();
    let late = dice.one() < 0.3;
    if late {
        if dice.one() < 0.5 { camera.at = Measure::unknown("Later") } else { camera.turn = Measure::unknown("Later") }
    }
    let mut room = Room::new("Hidden");
    for t in stand.iter().chain([&camera, &bench, &microphone]) {
        room = put(&room, t);
    }
    let mut things = vec![(What::Camera, camera.id), (What::Bench, bench.id), (What::Microphone, microphone.id)];
    things.extend(stand.as_ref().map(|s| (What::Stand, s.id)));
    // Often it is the bench, and sometimes what the camera stands on.
    let named = (dice.one() < 0.6).then(|| if stand.is_some() && dice.one() < 0.3 { What::Stand } else { What::Bench });
    let name = named.map(|what| things.iter().find(|t| t.0 == what).unwrap().1);
    let hidden = |normal: V3, gap: f64, play: f64, named: Option<What>| Hidden { normal, from: world.camera().0, gap, play, named: named.map(|what| (what, world.place(what))) };
    let mut walls = vec![];
    if dice.one() < 0.7 {
        let way = if dice.one() < 0.7 {
            Way { frame: Frame::Own, dir: dice.of(&[[0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [-1.0, 0.0, 0.0]]), words: "that way".into() }
        } else {
            Way { frame: Frame::Room, dir: dice.of(&[[0.0, -1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]]), words: "that way".into() }
        };
        let gap = if dice.one() < 0.4 { 0.0 } else { dice.between(0.0, 0.6) };
        let error = dice.of(&[0.005, 0.03]);
        let clear = if gap == 0.0 { no_distance() } else { Measure::tape((gap + dice.between(-error, error)).max(0.0), error) };
        let normal = if way.frame == Frame::Room { way.dir } else { world.level(What::Camera, way.dir) };
        walls.push(hidden(normal, gap, if gap == 0.0 { 0.01 } else { 0.0 }, named));
        room = limit(&room, &Limit { in_the_way: name, ..blocked(camera.id, way, clear, "Wall") });
    } else {
        // Whatever holds the camera now also holds it at its present height. With both ends nothing can be named.
        let height = world.camera().0[2];
        let gaps = [dice.between(0.0, 0.8), dice.between(0.0, 0.8)];
        let given = dice.of(&[[true, true], [true, false], [false, true]]);
        let one = given != [true, true];
        for n in (0..2).filter(|n| given[*n]) {
            walls.push(hidden([0.0, 0.0, [-1.0, 1.0][n]], gaps[n], 0.01, named.filter(|_| one)));
        }
        let (least, most) = (given[0].then_some(height - gaps[0]), given[1].then_some(height + gaps[1]));
        room = limit(&room, &Limit { in_the_way: name.filter(|_| one), ..rule(camera.id, Rule::Height { least, most }, "Tripod") });
    }
    if late {
        room = edit(&room, Who::Person, camera.id, |t| (t.at, t.turn) = (whole.at.clone(), whole.turn.clone())).unwrap();
    }
    // By hand or by accident it can go anywhere, but not through a wall.
    let flat = if bumped { 1.0 } else { 0.4 };
    let mut away = times(dice.way(flat), dice.between(0.001, 0.6));
    let through = |away: V3| walls.iter().any(|w| dot(away, w.normal) > w.gap);
    if through(away) {
        away = times(away, -1.0);
    }
    if through(away) {
        away[2] = 0.0; // held from below and from above
    }
    let way = Way::room(if size(away) > 1e-9 { away } else { [1.0, 0.0, 0.0] }, "there");
    if bumped {
        world.go(What::Camera, &way, size(away));
        world.camera.turn = mix(about(dice.way(1.0), dice.between(0.0, 60.0)), world.camera.turn);
        room = by(&room, Who::Assistant, Change::Doubt { thing: camera.id, why: "It looks different in the picture".into() }).unwrap();
    } else if dice.one() < 0.4 {
        world.go(What::Camera, &way, size(away));
        let again = told(dice, world.camera.at, place);
        room = edit(&room, Who::Person, camera.id, |t| t.at = again.clone()).unwrap();
    }
    // What is in the way moves too, and never into the camera. Without its name nobody could know, so then it is not it.
    if let Some(wall) = walls.iter().find(|w| matches!(w.named, Some((What::Bench, _)))).filter(|_| dice.one() < 0.5) {
        let mut by = times(dice.way(if wall.normal[2] == 0.0 { 0.2 } else { 1.0 }), dice.between(0.001, 0.5));
        if -dot(by, wall.normal) > wall.left(&world) {
            by = times(by, -1.0);
        }
        world.go(What::Bench, &Way::room(by, "there"), size(by));
        let again = told(dice, world.bench.at, place);
        let how = dice.of(&[0, 0, 0, 1, 2, 3]);
        bumped |= how == 2;
        room = match how {
            0 => edit(&room, Who::Person, bench.id, |t| t.at = again.clone()).unwrap(),
            1 => person(&room, Change::Moved { thing: bench.id }),
            2 => by_doubt(&room, bench.id),
            _ => {
                let to = level(dice);
                world.bench.turn = to;
                world.swung[0] += dice.between(-0.3, wall.left(&world).clamp(0.0, 0.3));
                let turned = told_turn(dice, to, angle);
                edit(&room, Who::Person, bench.id, |t| (t.at, t.turn) = (again.clone(), turned.clone())).unwrap()
            }
        };
    }
    Case { world, room, camera, things, walls, bumped }
}

impl Case {
    /// How it really stands: does it hit something, and is it surely clear of everything?
    fn truth(&self, world: &World) -> (bool, bool) {
        (self.walls.iter().any(|w| w.left(world) < -w.play - 1e-6), self.walls.iter().all(|w| w.left(world) > 1e-6))
    }
}

#[test]
fn never_a_yes_to_what_does_not_fit_and_never_a_no_to_what_surely_fits() {
    let mut dice = Dice(41);
    let (mut counts, mut wrong) = ([[0u32; 3]; 2], vec![]);
    let rooms = 40_000;
    for n in 0..rooms {
        let bumped = n % 5 == 0;
        let c = case(&mut dice, bumped);
        let small = dice.one() < 0.4;
        let mut idea = Idea { steps: vec![], words: String::new() };
        let on = |dice: &mut Dice| if dice.one() < 0.5 { c.camera.id } else { dice.of(&c.things).1 };
        if small {
            // What a motor or a search does: many equal steps of up to 2 cm.
            let far = dice.between(0.0005, 0.02);
            let times = dice.between(2.0, 60.0) as usize;
            idea.steps = many(on(&mut dice), any_way(&mut dice), far, times).steps;
        } else {
            for _ in 0..dice.of(&[1, 1, 2, 3]) {
                let on = on(&mut dice);
                idea.steps.push(if dice.one() < 0.2 {
                    Step::Turn { on, to: about([0.0, 0.0, 1.0], dice.between(-180.0, 180.0)) }
                } else {
                    Step::Move { on, toward: any_way(&mut dice), far: dice.between(0.02, 0.8) }
                });
            }
        }
        let says = judged(&c.room, &idea);
        counts[usize::from(small)][says as usize] += 1;
        // Once exactly as asked, and once as somebody does it who turns things by hand.
        let (mut asked, mut by_hand) = (c.world.clone(), c.world.clone());
        let (mut hit, mut surely) = (false, true);
        for step in &idea.steps {
            let what = c.things.iter().find(|t| t.1 == step.on()).unwrap().0;
            match step {
                Step::Move { toward, far, .. } => {
                    asked.go(what, toward, *far);
                    by_hand.go(what, toward, *far);
                }
                Step::Turn { to, .. } => {
                    asked.turn(&mut dice, what, *to);
                    let about = mix(about([0.0, 0.0, 1.0], dice.between(-25.0, 25.0)), *to);
                    by_hand.turn(&mut dice, what, about);
                }
                Step::Set { .. } => unreachable!(),
            }
            let (now, then) = (c.truth(&asked), c.truth(&by_hand));
            hit |= now.0 || then.0;
            surely &= now.1;
        }
        let what = |step: &Step| (c.things.iter().find(|t| t.1 == step.on()).unwrap().0, step.clone());
        let told = || format!("{:?}\n{:?}\nin the way: {:?}, on a stand: {}, built in: {}", idea.steps.iter().take(3).map(what).collect::<Vec<_>>(), c.room.limits(), c.walls.iter().map(|w| w.named).collect::<Vec<_>>(), c.world.stand.is_some(), c.world.built_in);
        if says == NoLimit && hit {
            wrong.push(format!("room {n}: a yes, and it does not fit: {}", told()));
        }
        // In a room where something was bumped, a no can be about how it stood before.
        if says == No && surely && !c.bumped {
            wrong.push(format!("room {n}: a no, and it surely fits: {}", told()));
        }
    }
    println!("{rooms} rooms. Large steps [no limit, ask, no]: {:?}. Small steps: {:?}. Wrong: {}", counts[0], counts[1], wrong.len());
    assert!(wrong.is_empty(), "{} wrong answers of {rooms}, the first:\n{}", wrong.len(), wrong[..wrong.len().min(5)].join("\n\n"));
    for [free, ask, no] in counts {
        assert!(free.min(ask).min(no) > 500, "every answer has to occur often: {counts:?}");
    }
}

#[test]
fn step_by_step_with_a_measurement_after_each_never_passes_a_wall() {
    let mut dice = Dice(7);
    let (mut steps, mut stopped) = (0, 0);
    for n in 0..1500 {
        let mut c = case(&mut dice, false);
        let place = match &c.camera.at { Measure::Measured { error, .. } => *error, _ => 0.01 };
        // Straight at the limit, as a search would do it.
        let toward = match &c.room.limits()[0].rule {
            Rule::Blocked { toward, .. } => toward.clone(),
            Rule::Height { most: Some(_), .. } => Way::up(),
            _ => Way::down(),
        };
        let far = dice.between(0.002, 0.03);
        // Or what is in the way comes to it, or both in turns.
        let bench = c.walls.iter().find(|w| matches!(w.named, Some((What::Bench, _)))).copied();
        let who = if bench.is_some() { dice.of(&[[What::Camera; 2], [What::Bench; 2], [What::Camera, What::Bench]]) } else { [What::Camera; 2] };
        for turn in 0..60 {
            let what = who[turn % 2];
            let id = c.things.iter().find(|t| t.0 == what).unwrap().1;
            let way = if what == What::Bench { Way::room(times(bench.unwrap().normal, -1.0), "toward the camera") } else { toward.clone() };
            if judged(&c.room, &go(id, way.clone(), far)) != NoLimit {
                stopped += 1;
                break;
            }
            let fits_before = !c.truth(&c.world).0;
            c.world.go(what, &way, far);
            steps += 1;
            assert!(!(fits_before && c.truth(&c.world).0), "room {n} was let through after {steps} steps: {:?}", c.room.limits());
            let at = if what == What::Bench { c.world.bench.at } else { c.world.camera.at };
            let again = told(&mut dice, at, place);
            c.room = edit(&c.room, Who::Person, id, |t| t.at = again.clone()).unwrap();
        }
    }
    println!("{steps} steps in 1500 rooms, and {stopped} rooms stopped them");
    assert!(steps > 1000 && stopped > 1000);
}

#[test]
fn a_refused_idea_never_comes_back() {
    let mut dice = Dice(99);
    let (mut kinds, mut turned_first, mut turns) = (std::collections::BTreeMap::new(), 0, 0);
    for n in 0..8000 {
        // Whatever is known about the room.
        let known = |dice: &mut Dice| dice.one() < 0.6;
        let mut camera = Thing::new(ThingKind::Camera, "Camera");
        let mut stand = Thing::new(ThingKind::Object, "Stand");
        for t in [&mut stand, &mut camera] {
            if known(&mut dice) { t.at = Measure::tape([dice.between(-2.0, 2.0), 0.0, 1.0], 0.02) }
            if known(&mut dice) { t.turn = Measure::tape(about([0.0, 0.0, 1.0], dice.between(-180.0, 180.0)), 3.0) }
        }
        if dice.one() < 0.5 {
            camera.parent = Some(stand.id);
        }
        let room = room_with(&[&stand, &camera]);
        let mut idea = Idea { steps: vec![], words: String::new() };
        for _ in 0..dice.of(&[1, 1, 2, 3]) {
            let on = dice.of(&[camera.id, camera.id, stand.id]);
            idea.steps.push(if dice.one() < 0.6 {
                Step::Move { on, toward: any_way(&mut dice), far: dice.between(0.002, 0.8) }
            } else {
                Step::Turn { on, to: about([0.0, 0.0, 1.0], dice.between(-180.0, 180.0)) }
            });
        }
        if judged(&room, &idea) != NoLimit {
            continue;
        }
        let step = (dice.one() * idea.steps.len() as f64) as usize;
        let settled = room.refuse(&Registry::default(), &idea, step, &Said::NotPossible { rule: None, because: "It does not go".into(), in_the_way: None }).unwrap();
        let mut after = room.clone();
        for change in settled.changes {
            after = by(&after, Who::Assistant, change).unwrap();
        }
        *kinds.entry(after.limits().len()).or_insert(0) += 1;
        let told = |idea: &Idea| format!("room {n}: {idea:?}\n{:?}", after.limits());
        assert_eq!(judged(&after, &idea), No, "{}", told(&idea));
        // The same beginning, and then something else instead of the step that was refused.
        let instead = |steps: Vec<Step>| Idea { steps: [idea.steps[..step].to_vec(), steps].concat(), words: String::new() };
        let first = &idea.steps[..step];
        if let Step::Turn { on, .. } = idea.steps[step] {
            turns += 1;
            for to in [-170.0, -31.0, 4.0, 77.0] {
                let other = instead(turn(on, about([0.0, 0.0, 1.0], to)).steps);
                assert_ne!(judged(&after, &other), NoLimit, "{}", told(&other));
            }
        }
        // Where it stands when it is refused is known, or the same as now: there were only turns before it.
        if let (true, Step::Move { on, toward, far }) = (first.iter().all(|s| matches!(s, Step::Turn { .. })), &idea.steps[step]) {
            turned_first += usize::from(step > 0);
            assert_eq!(settled.ask, None, "{}", told(&idea));
            for (far, times) in [(far * 1.5, 1), (far * 0.95 + 0.011, 1), (0.03, 1), (0.3, 1), (2.0, 1), (0.15, 2), (0.01, 30)] {
                let other = instead(many(*on, toward.clone(), far, times).steps);
                assert_eq!(judged(&after, &other), No, "{}", told(&other));
            }
            let back = instead(go(*on, Way { dir: toward.dir.map(|x| -x), ..toward.clone() }, 0.3).steps);
            assert_ne!(judged(&after, &back), No, "nobody refused the opposite way: {}", told(&back));
            if step == 0 {
                assert_eq!(judged(&after, &back), NoLimit, "{}", told(&back));
            }
        }
    }
    println!("limits that a refusal made: {kinds:?}. Moves after a turn: {turned_first}. Turns: {turns}");
    assert!(turned_first > 300 && turns > 300);
}

#[test]
fn no_guess_and_no_note_makes_studio_less_careful() {
    let (mut dice, none) = (Dice(5), Registry::default());
    let (mut taken, mut asked, mut wrong) = (0, [0u32; 3], vec![]);
    for n in 0..4000 {
        let c = case(&mut dice, false);
        let ids: Vec<Id> = c.things.iter().map(|t| t.1).collect();
        let (mut room, said) = (c.room.clone(), c.room.limits()[0].clone());
        let guess = |dice: &mut Dice, at: V3, error: Option<f64>| Measure::guess(at, error, dice.of(&[Guess::ByEye, Guess::PictureDepth]));
        // The assistant has guessed where one or two of them stand, and there are tapes that often say something else.
        for _ in 0..dice.of(&[1, 2]) {
            let (on, real) = (dice.of(&ids), dice.way(0.5));
            let known = room.thing(on).unwrap().turn.value().unwrap_or(about([0.0, 0.0, 1.0], 0.0));
            let (at, turn) = (guess(&mut dice, real, Some(0.05)), if dice.one() < 0.5 { Measure::tape(known, 1.0) } else { Measure::guess(known, Some(3.0), Guess::ByEye) });
            room = person(&room, Change::Moved { thing: on });
            room = edit(&room, Who::Program, on, |t| t.turn = turn.clone()).unwrap_or(room);
            room = edit(&room, Who::Assistant, on, |t| t.at = at.clone()).unwrap();
        }
        for _ in 0..2 {
            let (from, to) = (dice.of(&ids), dice.of(&ids));
            let distance = Distance { id: Id::new_v4(), from: Spot { thing: from, point: Point::At }, to: Spot { thing: to, point: Point::At }, along_floor: false, length: Measure::tape(dice.between(0.1, 3.0), 0.01) };
            room = by(&room, Who::Person, Change::PutDistance { distance }).unwrap_or(room);
        }
        // Now the person says it.
        room = limit(&room, &said);
        for _ in 0..6 {
            let on = dice.of(&ids);
            let who = dice.of(&[Who::Assistant, Who::Assistant, Who::Program]);
            let old = room.thing(on).unwrap().at.value();
            // The same place again, a place that fits a tape, or any place.
            let fits = room.distances().iter().find(|d| d.from.thing == on || d.to.thing == on).and_then(|d| {
                let other = if d.from.thing == on { d.to.thing } else { d.from.thing };
                Some(plus(room.pose(other).0?.value, times([1.0, 0.0, 0.0], d.length.value()?)))
            });
            let any = dice.way(1.0);
            let (value, error) = (dice.of(&[old, fits, Some(any)]).unwrap_or(any), dice.of(&[None, Some(0.05), Some(2.0)]));
            let at = guess(&mut dice, value, error);
            let change = match dice.of(&[0, 0, 0, 1, 1, 2]) {
                0 => Change::Put { thing: Box::new(Thing { at, ..room.thing(on).unwrap().clone() }) },
                1 => {
                    let clear = Measure::typed(dice.between(0.0, 2.0), dice.of(&[None, Some(0.01)]), "that");
                    let rule = if dice.one() < 0.7 { Rule::Blocked { toward: any_way(&mut dice), clear, after: Default::default() } } else { Rule::Height { least: Some(dice.between(0.0, 1.0)), most: None } };
                    Change::PutLimit { limit: Limit { in_the_way: Some(dice.of(&ids)), ..Limit::new(on, rule, "It looks like that") } }
                }
                _ => Change::Doubt { thing: on, why: "It looks different in the picture".into() },
            };
            let Ok(after) = by(&room, who, change.clone()) else { continue };
            taken += 1;
            for _ in 0..8 {
                let mut idea = Idea { steps: vec![], words: String::new() };
                for _ in 0..dice.of(&[1, 1, 2]) {
                    let on = dice.of(&ids);
                    idea.steps.push(if dice.one() < 0.2 { Step::Turn { on, to: about([0.0, 0.0, 1.0], dice.between(-180.0, 180.0)) } } else { Step::Move { on, toward: any_way(&mut dice), far: dice.between(0.02, 0.8) } });
                }
                let [was, is] = [&room, &after].map(|room| room.judge(&none, Who::Person, &idea));
                asked[was.says as usize] += 1;
                let shorter = was.says == NoLimit && was.unchecked.iter().any(|t| !is.unchecked.contains(t));
                if is.says == NoLimit && (was.says != NoLimit || shorter) {
                    wrong.push(format!("room {n}: {who:?} {change:?}\n{idea:?}\nbefore: {was:?}\nafter: {is:?}"));
                }
            }
            room = after;
        }
    }
    println!("{taken} guesses, notes and doubts. Before them the answer was [no limit, ask, no]: {asked:?}. Wrong: {}", wrong.len());
    assert!(wrong.is_empty(), "{} wrong, the first:\n{}", wrong.len(), wrong[..wrong.len().min(3)].join("\n\n"));
    assert!(taken > 5000 && asked.iter().all(|n| *n > 2000), "{taken} {asked:?}");
}

/// "at most 41 cm (16 in)" is 0.41.
fn length_after(line: &str, words: &str) -> Option<f64> {
    let mut rest = line.split_once(words)?.1.split(' ');
    let (value, unit) = (rest.next()?.parse::<f64>().unwrap(), rest.next()?.trim_end_matches(['.', ',']));
    Some(value * [("mm", 0.001), ("cm", 0.01), ("m", 1.0)].iter().find(|u| u.0 == unit).unwrap().1)
}

/// What the person reads about a limit is what the answers go by.
#[test]
fn what_is_told_is_what_is_judged() {
    let mut dice = Dice(77);
    let mut read = [0; 4];
    for n in 0..8_000 {
        let c = case(&mut dice, n % 5 == 0);
        let rule = &c.room.limits()[0].rule;
        for line in tell(&c.room, &Registry::default()).lines().map(str::trim).filter(|l| l.starts_with("Camera can") && l.contains(" go ")) {
            let toward = match rule {
                Rule::Blocked { toward, .. } => toward.clone(),
                _ => if line.contains(" go up ") { Way::up() } else { Way::down() },
            };
            let says = |far: f64| judged(&c.room, &go(c.camera.id, toward.clone(), far));
            let yes = if line.contains("still stands as saved") { Ask } else { NoLimit };
            const ROUNDED: f64 = 0.0125; // the words say whole centimeters
            let (kind, fits) = match (length_after(line, "at most "), length_after(line, "within ")) {
                (Some(far), Some(off)) => (0, (far - off <= ROUNDED || says(far - off - ROUNDED) == yes) && says(far + off + ROUNDED) == No),
                (Some(most), None) => (1, line.contains("perhaps not at all") && says(0.002) == Ask && says(most + ROUNDED) == No),
                _ if line.contains("nobody knows how far") => (2, says(0.03) == Ask && says(2.0) == Ask),
                _ => {
                    let own = if let Rule::Blocked { clear: Measure::Measured { error, .. }, .. } = rule { *error } else { 0.01 };
                    (3, says(own.max(0.01) + ROUNDED) == No)
                }
            };
            read[kind] += 1;
            assert!(fits, "room {n}: {line}\n{:?}\n{:?}", rule, c.room.thing(c.camera.id));
        }
    }
    println!("told: a number {}, perhaps nothing {}, nobody knows {}, nothing {}", read[0], read[1], read[2], read[3]);
    assert!(read.iter().all(|n| *n > 400), "{read:?}");
}
