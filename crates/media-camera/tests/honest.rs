//! "Sure" has to mean something. Random rooms, lenses and moves are filmed and solved, and
//! everything called sure is held against the truth. CAMERA_SHOTS=100..140 films others.
mod common;
use common::*;
use serde_json::{json, Value};

const SIZE: (usize, usize) = (640, 360);
const FRAMES: usize = 90;

struct Rng(u64);
impl Rng {
    fn unit(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        (z ^ (z >> 31)) as f64 / u64::MAX as f64
    }
    fn range(&mut self, a: f64, b: f64) -> f64 {
        a + (b - a) * self.unit()
    }
}

struct Take {
    room: Vec<Block>,
    fov: f64,
    travel: f64,
    kind: &'static str,
    /// Some lenses bend lines a little, and some shots have something moving in them.
    bend: f64,
    mover: Option<Block>,
    path: Box<dyn Fn(usize) -> (V, V, f64)>,
}
impl Take {
    fn view(&self, i: usize) -> View {
        let (eye, look, roll) = (self.path)(i);
        View { roll, bend: self.bend, ..View::new(eye, look, self.fov) }
    }
    fn blocks(&self, i: usize) -> Vec<Block> {
        let mut all = self.room.clone();
        all.extend(self.mover.map(|m| Block { low: add(m.low, [1., 0.2, 0.], i as f64 * 0.02), high: add(m.high, [1., 0.2, 0.], i as f64 * 0.02), ..m }));
        all
    }
    /// How far the camera at a picture is from what it sees at a pixel. The nearest and the
    /// furthest answer within a pixel and a half, because a mark on an edge belongs to either.
    fn depth(&self, i: usize, q: (f64, f64)) -> (f64, f64) {
        let v = self.view(i);
        let a = v.axes();
        let f = SIZE.0 as f64 / 2. / (v.fov.to_radians() / 2.).tan();
        let blocks = self.blocks(i);
        let all = (0..9).map(|k| {
            let (x, y) = (q.0 + (k % 3) as f64 * 1.5 - 1.5 - SIZE.0 as f64 / 2., q.1 + (k / 3) as f64 * 1.5 - 1.5 - SIZE.1 as f64 / 2.);
            first_hit(&blocks, v.eye, unit(add(add([a[2][0] * f, a[2][1] * f, a[2][2] * f], a[0], x), a[1], y))).0
        });
        all.fold((f64::MAX, 0.), |r, d| (r.0.min(d), f64::max(r.1, d)))
    }
}

fn take(seed: u64) -> Take {
    let mut r = Rng(seed.wrapping_mul(7919));
    let b = |low, high, look| Block { low, high, look };
    let base = 20 + seed as u32 * 16;
    let back = r.range(6., 11.);
    let mut room = vec![b([-40., -40., -0.2], [40., 40., 0.], base), b([-14., back, 0.], [14., back + 0.3, 6.], base + 1)];
    if r.unit() < 0.5 {
        room.push(b([-6.3, -9., 0.], [-6., 12., 5.], base + 2));
    }
    for k in 0..3 + (r.unit() * 5.) as u32 {
        let (x, y) = (r.range(-4., 4.), r.range(1.6, back - 1.5));
        room.push(b([x, y, 0.], [x + r.range(0.4, 1.6), y + r.range(0.4, 1.2), r.range(0.4, 2.4)], base + 3 + k));
    }
    let fov = [r.range(28., 45.), r.range(45., 65.), r.range(65., 95.)][(r.unit() * 3.) as usize];
    let travel = 0.3 * 13f64.powf(r.unit());
    let kind = ["slide", "forward", "arc", "handheld"][(r.unit() * 4.) as usize];
    let (x, y, z) = (r.range(-1., 1.), r.range(-4.5, -2.5), r.range(1.2, 2.));
    let (to, turn, drop) = ([r.range(-0.6, 0.6), 4., r.range(0.2, 0.9)], r.range(-0.8, 0.8), r.range(-0.3, 0.3));
    let bob: Vec<f64> = (0..6).map(|_| r.range(4., 14.)).collect();
    let path = move |i: usize| {
        let (k, t) = (i as f64 / (FRAMES - 1) as f64, i as f64 / 30.);
        let look = [to[0] + turn * k, to[1], to[2]];
        let side = travel * (k - 0.5);
        match kind {
            "slide" => ([x + side, y, z + drop * k * travel * 0.3], look, 0.),
            "forward" => ([x + 0.15 * side, y + side * 0.8, z], look, 0.),
            "arc" => {
                let (far, a) = (4. - y, side / (4. - y));
                ([x + far * a.sin(), 4. - far * a.cos(), z], look, 0.)
            }
            _ => {
                let s = |a: usize| 0.012 * (t * bob[a]).sin() + 0.007 * (t * bob[a + 1]).cos();
                ([x + side + s(0), y + 0.4 * side + s(2), z + s(4)], [look[0] + 2. * s(1), look[1], look[2] + 2. * s(3)], 0.015 * (t * 2.).sin())
            }
        }
    };
    let hard = r.unit();
    let bend = if hard < 0.25 { r.range(-0.006, 0.006) } else { 0. };
    let (mx, my) = (r.range(-2.5, 0.), r.range(0.5, 2.));
    let mover = (hard > 0.7).then_some(b([mx, my, 0.1], [mx + 1.2, my + 0.5, 1.4], base + 14));
    Take { room, fov, travel, kind, bend, mover, path: Box::new(path) }
}

/// What was said to be sure, and how far off it really was, in percent.
#[derive(Default)]
struct Tally {
    sure: Vec<f64>,
    unsure: Vec<f64>,
}
impl Tally {
    fn add(&mut self, said: &Value, off: f64) {
        // One line for every pick, to be counted by kind: how, sure, doubt, real error, miss.
        println!("@ {} {} {} {off:.2} {}", said["by"].to_string().replace(' ', "-"), said["sure"], said["distance_doubt_percent"], said["miss_pixels"]);
        assert!(said["sure"] == false || said["distance_doubt_percent"].is_number(), "{said}");
        if said["sure"] == true { self.sure.push(off) } else { self.unsure.push(off) }
    }
    fn join(&mut self, o: Tally) {
        self.sure.extend(o.sure);
        self.unsure.extend(o.unsure);
    }
    fn good(list: &[f64]) -> usize {
        list.iter().filter(|e| **e < 5.).count()
    }
    fn say(&self) -> String {
        let worst = |l: &[f64]| l.iter().copied().fold(0., f64::max);
        format!("sure {}/{} right, worst {:.1}%; unsure {}/{} right, worst {:.0}%",
            Tally::good(&self.sure), self.sure.len(), worst(&self.sure), Tally::good(&self.unsure), self.unsure.len(), worst(&self.unsure))
    }
}

/// Without a process of its own, which costs more than the work on a busy machine.
fn run(preset: &str, folder: std::path::PathBuf, ask: Value) -> Result<Value, String> {
    media_core::run(media_camera::JOBS, preset, &folder, &ask)
}

fn judge(t: &Take, set: &Set, name: &str, mut lens: Value) -> Option<[Tally; 3]> {
    lens["file"] = json!(set.file);
    let out = |n: &str| set.folder.path().join(format!("{name}-{n}"));
    let s = match run("camera_solve", out("solve"), lens) {
        Ok(s) => s,
        Err(e) => {
            println!("   {name}: refused, {}", &e[..e.len().min(60)]);
            return None;
        }
    };
    // Whole pixels, as a mouse gives, in two pictures.
    let pick = |i: usize, p: V| t.view(i).see(p, SIZE.0, SIZE.1).map(|q| json!({"frame": i, "x": q.0.round(), "y": q.1.round()})).unwrap();
    let clear = |i: usize, p: V| [i - 12, i, i + 12].iter().all(|i| t.view(*i).clear(p, &t.blocks(*i), SIZE));
    let mut r = Rng(5);
    let mut spots: Vec<(usize, V)> = vec![];
    for n in 0..4000 {
        let (i, p) = (30 * (1 + n % 2), [r.range(-4., 4.), r.range(-1.5, 6.), 0.]);
        if spots.len() < 12 && clear(i, p) && spots.iter().all(|s| long(sub(s.1, p)) > 0.5) {
            spots.push((i, p));
        }
    }
    let ground = spots.len().min(4);
    for b in &t.room[2..] {
        for (x, i) in [(b.low[0], 30), (b.high[0], 60)] {
            let p = [x, b.low[1], b.high[2]];
            if clear(i, p) && spots.len() < 19 {
                spots.push((i, p));
            }
        }
    }
    let eye = |c: &Value, i: usize| [0, 1, 2].map(|k| c["camera"][i][k].as_f64().unwrap());
    let way = |f: &dyn Fn(usize) -> V| (0..FRAMES).map(|i| long(sub(f(i), f(0)))).fold(0., f64::max);
    let real_way = way(&|i| t.view(i).eye);
    let mut all = [Tally::default(), Tally::default(), Tally::default()];

    // Given as ground, picks may lie anywhere: that turns the scene, and changes no distance.
    let mut many = |from: &Value, name: &str, tally: usize| {
        let mut asked = Vec::new();
        for (n, (i, p)) in spots.iter().enumerate().skip(ground) {
            let (mut v, j) = (pick(*i, *p), 90 - i);
            if n % 3 == 2 && t.view(j).clear(*p, &t.blocks(j), SIZE) {
                v["also"] = pick(j, *p);
            }
            // One that cannot be measured stops the job, so they are asked for one by one after that.
            asked.push((v, *i, *p));
        }
        let whole = run("camera_place", out(name), json!({"solve": from["files"]["camera"], "ground": asked.iter().map(|a| &a.0).collect::<Vec<_>>()}));
        let groups: Vec<_> = if whole.is_ok() { vec![(whole, asked)] } else {
            asked.into_iter().enumerate().map(|(n, a)| (run("camera_place", out(&format!("{name}{n}")), json!({"solve": from["files"]["camera"], "origin": a.0})), vec![a])).collect()
        };
        for (g, asked) in groups {
            let Ok(g) = g else { continue };
            let c = load(&g["files"]["camera"]);
            // Before anything is known about size, distances are measured against how far the camera went.
            let k = if tally == 1 { 1. } else { real_way / way(&|i| eye(&c, i)) };
            for ((_, i, p), said) in asked.iter().zip(g["picks"].as_array().unwrap()) {
                // The size is fixed by now, so a pick is where the scene file has it.
                let far = said["distance"].as_f64().unwrap();
                all[tally].add(said, (far * k / long(sub(t.view(*i).eye, *p)) - 1.).abs() * 100.);
            }
        }
    };
    many(&s, "free", 0);
    // Then as a person would: some ground, and a ruler on it.
    if ground == 4 {
        let g: Vec<Value> = spots[..4].iter().map(|(i, p)| pick(*i, *p)).collect();
        let far = (1..4).max_by(|a, b| long(sub(spots[*a].1, spots[0].1)).total_cmp(&long(sub(spots[*b].1, spots[0].1)))).unwrap();
        let placed = run("camera_place", out("ground"), json!({"solve": s["files"]["camera"], "ground": g, "origin": g[0],
            "scale": {"from": g[0], "to": g[far], "meters": long(sub(spots[0].1, spots[far].1))}}));
        if let Ok(placed) = placed {
            many(&placed, "ruler", 1);
        }
    }
    // Numbered points, twenty at a time.
    let scene = load(&s["files"]["camera"]);
    let points = scene["points"].as_array().unwrap();
    let list: Vec<usize> = (0..points.len()).step_by((points.len() / 60).max(1)).collect();
    let k = real_way / way(&|i| eye(&scene, i));
    for (n, part) in list.chunks(20).enumerate().filter(|p| p.1.len() == 20) {
        let ask: Vec<Value> = part.iter().map(|n| json!({"point": n})).collect();
        let Ok(g) = run("camera_place", out(&format!("p{n}")), json!({"solve": s["files"]["camera"], "ground": ask})) else { continue };
        for (n, said) in part.iter().zip(g["picks"].as_array().unwrap()) {
            let p = &points[*n];
            let v = |k: usize| p[k].as_f64().unwrap();
            let i = ((v(4) + v(5)) / 2.) as usize;
            let at = [v(0), v(1), v(2)];
            let (near, far) = t.depth(i, seen_by(&scene, i, at));
            let got = long(sub(at, eye(&scene, i))) * k;
            all[2].add(said, if got < near { 1. - got / near } else if got > far { got / far - 1. } else { 0. } * 100.);
        }
    }
    println!("   {name}: lens {} doubt {}% {}", s["lens"]["fov_degrees"], s["lens"]["doubt_percent"],
        s["warnings"].as_array().unwrap().iter().map(|w| w.as_str().unwrap().chars().take(34).collect::<String>()).collect::<Vec<_>>().join(" | "));
    println!("      picks {}\n      ruler {}\n      points {}", all[0].say(), all[1].say(), all[2].say());
    Some(all)
}

#[test]
fn what_is_called_sure_is_right() {
    let range = std::env::var("CAMERA_SHOTS").unwrap_or("1..6".into());
    let (a, b) = range.split_once("..").unwrap();
    let mut sum = [Tally::default(), Tally::default(), Tally::default()];
    let (mut shots, mut any, mut bad) = (0, 0, 0);
    for seed in a.parse::<u64>().unwrap()..b.parse().unwrap() {
        let t = take(seed);
        println!("shot {seed}: {} of {:.2} m, lens {:.1}, bend {:.3}, {}", t.kind, t.travel, t.fov, t.bend, if t.mover.is_some() { "with a mover" } else { "still" });
        let set = set(&format!("honest-{seed}"), SIZE, FRAMES, |i| (t.view(i), t.blocks(i)));
        // The lens unknown, right, wrong, and wrong but to be refined.
        let wrong = t.fov * if seed / 4 % 2 == 0 { 1.25 } else { 0.8 };
        let lenses = [("none", json!({})), ("right", json!({"fov_degrees": t.fov})), ("wrong", json!({"fov_degrees": wrong})), ("refine", json!({"fov_degrees": wrong, "refine_lens": true}))];
        let all = std::env::var_os("CAMERA_ALL").is_some();
        for (name, lens) in lenses.into_iter().skip(if all { 0 } else { seed as usize % 4 }).take(if all { 4 } else { 1 }) {
            shots += 1;
            let Some(all) = judge(&t, &set, name, lens) else { continue };
            let (count, good) = all.iter().fold((0, 0), |r, t| (r.0 + t.sure.len(), r.1 + Tally::good(&t.sure)));
            any += (count > 0) as usize;
            bad += (good * 100 < count * 95) as usize;
            sum.iter_mut().zip(all).for_each(|(s, a)| s.join(a));
        }
    }
    println!("{shots} solves, {any} with something sure, {bad} of them under 95%");
    // With nothing sure there would be nothing to judge.
    assert!(any > 0 || range != "1..6");
    let mut whole = Tally::default();
    for (name, t) in ["picks", "ruler", "points"].iter().zip(sum) {
        println!("{name}: {}", t.say());
        assert!(Tally::good(&t.sure) * 100 >= t.sure.len() * 95, "{name}");
        whole.join(t);
    }
    // Never being sure would pass too, and be no use.
    assert!(whole.sure.len() > 20, "{}", whole.say());
}
