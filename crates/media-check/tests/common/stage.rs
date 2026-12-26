//! Made-up film scenes: a furnished set, a person who moves, grain, a slightly unsteady camera and compression.
#![allow(dead_code)]
use super::low;
use serde_json::{json, Value};
use std::{collections::HashMap, io::Write, path::{Path, PathBuf}, process::{Command, Stdio}};

pub const W: usize = 640;
pub const H: usize = 360;
pub const FPS: f64 = 24.;
/// Set beyond the edge of the frame, for camera movement.
const EDGE: usize = 40;

pub struct Dice(pub u64);
impl Dice {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    pub fn unit(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }
    pub fn between(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * self.unit()
    }
    pub fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Prop {
    pub at: (f32, f32),
    pub size: (f32, f32),
    pub color: [f32; 3],
}

/// One camera position on one set, and what the person in front of it does.
#[derive(Clone)]
pub struct Take {
    pub set: u64,
    pub camera: u64,
    pub who: u64,
    pub props: Vec<Prop>,
    pub gain: f32,
    pub tint: [f32; 3],
    pub offset: (f32, f32),
    pub drift: f32,
    pub grain: f32,
    /// Where the person stands, and how far they sway, in pixels.
    pub stand: f32,
    pub sway: f32,
    /// Pixels each second.
    pub walk: f32,
    pub mirror: bool,
    pub seed: u64,
}

fn noise(seed: u64, x: f32, y: f32) -> f32 {
    let at = |i: i64, j: i64| {
        let mut d = Dice(seed ^ (i as u64).wrapping_mul(0x1F1F_1F1F_3571) ^ (j as u64).wrapping_mul(0x7A5D_39EA_E667));
        d.unit()
    };
    let (i, j) = (x.floor(), y.floor());
    let (u, v) = (x - i, y - j);
    let (u, v) = (u * u * (3. - 2. * u), v * v * (3. - 2. * v));
    let (i, j) = (i as i64, j as i64);
    (at(i, j) * (1. - u) + at(i + 1, j) * u) * (1. - v) + (at(i, j + 1) * (1. - u) + at(i + 1, j + 1) * u) * v
}

type Image = Vec<[f32; 3]>;
const BW: usize = W + 2 * EDGE;
const BH: usize = H + 2 * EDGE;

/// The empty set. Everything here follows from the numbers, so two takes share every plank.
fn backdrop(t: &Take) -> Image {
    let seed = t.set.wrapping_mul(7919) ^ t.camera.wrapping_mul(104_729);
    let mut d = Dice(seed);
    let wall: [f32; 3] = std::array::from_fn(|_| d.between(0.25, 0.6));
    let floor: [f32; 3] = std::array::from_fn(|_| d.between(0.12, 0.35));
    let line = BH as f32 * d.between(0.62, 0.78);
    let lamp = (d.between(0., BW as f32), d.between(0., BH as f32 * 0.4));
    let mut out: Image = Vec::with_capacity(BW * BH);
    for y in 0..BH {
        for x in 0..BW {
            let (fx, fy) = (x as f32, y as f32);
            let n = noise(seed, fx / 60., fy / 60.) * 0.16 + noise(seed ^ 1, fx / 13., fy / 13.) * 0.1 + noise(seed ^ 2, fx / 3., fy / 3.) * 0.07 - 0.16;
            let light = 0.75 + 0.5 / (1. + ((fx - lamp.0).powi(2) + (fy - lamp.1).powi(2)) / 40_000.);
            let base = if fy < line { wall } else { floor };
            let plank = if fy >= line && ((fx + (fy - line) * 0.6) as i32).rem_euclid(47) < 2 { -0.08 } else { 0. };
            out.push(base.map(|c| (c + n + plank) * light));
        }
    }
    let mut block = |x0: f32, y0: f32, w: f32, h: f32, c: [f32; 3], s: u64| {
        for y in y0.max(0.) as usize..((y0 + h).max(0.) as usize).min(BH) {
            for x in x0.max(0.) as usize..((x0 + w).max(0.) as usize).min(BW) {
                let edge = (x as f32 - x0).min(x0 + w - x as f32).min(y as f32 - y0).min(y0 + h - y as f32);
                let shade = if edge < 2. { 0.6 } else { 1. - 0.25 * (y as f32 - y0) / h };
                let grain = noise(s, x as f32 / 4., y as f32 / 9.) * 0.12 - 0.06;
                out[y * BW + x] = c.map(|v| (v + grain) * shade);
            }
        }
    };
    for i in 0..14 {
        let (w, h) = (d.between(30., 130.), d.between(30., 120.));
        let c: [f32; 3] = std::array::from_fn(|_| d.between(0.08, 0.75));
        block(d.between(-20., BW as f32 - 20.), d.between(20., BH as f32 - 60.), w, h, c, seed ^ (i + 9));
    }
    for (i, p) in t.props.iter().enumerate() {
        block(p.at.0 + EDGE as f32, p.at.1 + EDGE as f32, p.size.0, p.size.1, p.color, seed ^ (i as u64 + 77));
    }
    out
}

impl Take {
    pub fn new(set: u64, camera: u64, who: u64, d: &mut Dice) -> Self {
        Take { set, camera, who, props: vec![], gain: 1. + d.between(-0.03, 0.03), tint: [1.; 3], offset: (d.between(-2., 2.), d.between(-1.5, 1.5)), drift: d.between(0., 0.8),
            grain: d.between(0.008, 0.02), stand: d.between(0.38, 0.62) * W as f32, sway: d.between(0.3, 6.), walk: 0., mirror: false, seed: d.next() }
    }

    fn draw(&self, back: &Image, t: f32, out: &mut Vec<u8>) {
        let mut d = Dice(self.seed ^ ((t * 1000.) as u64).wrapping_mul(31));
        let wave = |f: f32, p: f32| (t * f * std::f32::consts::TAU + p).sin();
        let phase = (self.seed % 97) as f32;
        let (dx, dy) = (self.offset.0 + self.drift * wave(0.31, phase), self.offset.1 + self.drift * wave(0.23, phase + 2.));
        let mut who = Dice(self.who.wrapping_mul(6151));
        let coat: [f32; 3] = std::array::from_fn(|_| who.between(0.08, 0.7));
        let skin = [who.between(0.45, 0.8), who.between(0.32, 0.6), who.between(0.25, 0.5)];
        let cx = self.stand + self.walk * t + self.sway * (wave(0.4, phase) + 0.5 * wave(0.9, phase + 1.));
        let nod = self.sway * 0.6 * wave(0.7, phase + 3.);
        let hand = (cx + 48. + 26. * wave(0.8, phase), 250. + 30. * wave(0.55, phase + 4.));
        let gamma = self.gain.powf(1. / 2.2);
        let mut row = vec![[0f32; 3]; W];
        for y in 0..H {
            for (x, p) in row.iter_mut().enumerate() {
                let (sx, sy) = (x as f32 + EDGE as f32 + dx, y as f32 + EDGE as f32 + dy);
                let (i, j) = (sx as usize, sy as usize);
                let (u, v) = (sx - i as f32, sy - j as f32);
                let at = |i: usize, j: usize, k: usize| back[j * BW + i][k];
                *p = std::array::from_fn(|k| (at(i, j, k) * (1. - u) + at(i + 1, j, k) * u) * (1. - v) + (at(i, j + 1, k) * (1. - u) + at(i + 1, j + 1, k) * u) * v);
                let (fx, fy) = (x as f32 - dx, y as f32 - dy);
                let mut paint = |far: f32, c: [f32; 3]| {
                    let a = ((1. - far) * 14.).clamp(0., 1.);
                    for k in 0..3 { p[k] = p[k] * (1. - a) + c[k] * a }
                };
                let round = |ax: f32, ay: f32, rx: f32, ry: f32| ((fx - ax) / rx).powi(2) + ((fy - ay) / ry).powi(2);
                let fold = 0.05 * ((fx - cx) * 0.35 + (fy * 0.08).sin() * 3.).sin();
                paint(round(cx, 330., 74., 135.), coat.map(|c| c + fold));
                paint(round(cx + nod, 158., 34., 44.), skin.map(|c| c - 0.0025 * (fx - cx)));
                paint(round(cx + nod, 128., 37., 24.), [0.1, 0.08, 0.07]);
                paint(round(cx + nod - 12., 156., 4., 3.), [0.05; 3]);
                paint(round(cx + nod + 12., 156., 4., 3.), [0.05; 3]);
                paint(round(hand.0, hand.1, 15., 13.), skin);
            }
            for x in 0..W {
                let p = row[if self.mirror { W - 1 - x } else { x }];
                for (light, tint) in p.iter().zip(self.tint) {
                    let g = (d.unit() + d.unit() + d.unit() - 1.5) * 2. * self.grain;
                    out.push(((light * gamma * tint + g).clamp(0., 1.) * 255.) as u8);
                }
            }
        }
    }
}

/// A shot in a finished edit.
#[derive(Clone)]
pub struct Piece {
    pub take: Take,
    pub name: String,
    pub start: f32,
    pub seconds: f32,
    pub scene: usize,
    pub shot: String,
    /// Words said in it.
    pub says: Vec<String>,
    pub title: Option<String>,
}

pub struct Reel {
    pub file: PathBuf,
    pub cuts: Vec<Value>,
    pub titles: Vec<Value>,
    pub words: Vec<Value>,
}

fn encoder(file: &Path, crf: u32) -> std::process::Child {
    let mut c = Command::new("ffmpeg");
    c.args(["-hide_banner", "-nostdin", "-v", "error", "-n", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", &format!("{W}x{H}"), "-r", "24", "-i", "pipe:0", "-threads", "2", "-pix_fmt", "yuv420p", "-c:v", "libx264", "-preset", "veryfast", "-crf", &crf.to_string(), "-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709"]).arg(file).stdin(Stdio::piped());
    low(&mut c).spawn().unwrap()
}

/// Record one take as a source file.
pub fn record(take: &Take, seconds: f32, file: &Path) {
    let back = backdrop(take);
    let mut child = encoder(file, 20);
    let mut pipe = child.stdin.take().unwrap();
    let mut frame = Vec::with_capacity(W * H * 3);
    for n in 0..(seconds as f64 * FPS).round() as usize {
        frame.clear();
        take.draw(&back, n as f32 / FPS as f32, &mut frame);
        pipe.write_all(&frame).unwrap();
    }
    drop(pipe);
    assert!(child.wait().unwrap().success());
}

/// Cut the pieces together in one compressed file, with everything that a person would know about the edit.
pub fn reel(pieces: &[Piece], file: &Path, d: &mut Dice) -> Reel {
    let mut child = encoder(file, 18 + d.below(9) as u32);
    let mut pipe = child.stdin.take().unwrap();
    let (mut cuts, mut titles, mut words, mut n) = (vec![], vec![], vec![], 0usize);
    let mut sets: HashMap<String, Image> = HashMap::new();
    let mut frame = Vec::with_capacity(W * H * 3);
    for (i, p) in pieces.iter().enumerate() {
        let back = sets.entry(format!("{}-{}-{:?}", p.take.set, p.take.camera, p.take.props)).or_insert_with(|| backdrop(&p.take));
        let from = n as f64 / FPS;
        for k in 0..(p.seconds as f64 * FPS).round() as usize {
            frame.clear();
            p.take.draw(back, p.start + k as f32 / FPS as f32, &mut frame);
            if let Some(t) = &p.title {
                // Bars where the letters would be.
                for (c, _) in t.chars().enumerate().filter(|c| c.1 != ' ') {
                    for y in 296..318 { for x in 60 + c * 14..70 + c * 14 { if x < W { frame[(y * W + x) * 3..][..3].fill(240) } } }
                }
            }
            pipe.write_all(&frame).unwrap();
            n += 1;
        }
        let to = n as f64 / FPS;
        cuts.push(json!({"id": format!("c{i}"), "start": from, "end": to, "scene": (p.scene + 1).to_string(), "shot": p.shot, "source": p.name, "source_start": p.start}));
        if let Some(t) = &p.title {
            titles.push(json!({"text": t, "start": from, "end": to, "box": [60. / W as f64, 296. / H as f64, t.len() as f64 * 14. / W as f64, 22. / H as f64]}));
        }
        let said: Vec<&str> = p.says.iter().flat_map(|l| l.split_whitespace()).collect();
        let step = (to - from - 0.2) / said.len().max(1) as f64;
        words.extend(said.iter().enumerate().map(|(k, w)| json!({"text": w, "start": from + 0.1 + k as f64 * step, "end": from + 0.1 + (k as f64 + 0.9) * step, "confidence": 0.9})));
    }
    drop(pipe);
    assert!(child.wait().unwrap().success());
    Reel { file: file.into(), cuts, titles, words }
}

const LINES: &[&str] = &[
    "I left the keys on the kitchen table like you asked.", "Nobody has been down to the harbor since the storm.", "You could have told me about the letter before dinner.",
    "The train to the coast leaves at seven thirty.", "She never said a word about the money.", "We should wait until your brother gets home.",
    "If the lights go out again, stay by the window.", "I counted twelve boats this morning and only nine came back.", "He promised me the roof would be fixed by spring.",
    "Do you remember the song they played at the wedding?", "There is a map inside the blue book on the shelf.", "I don't think the doctor believes a single thing you told him.",
    "Everyone in this town knows what happened at the mill.", "Put the radio on and close the door behind you.", "That was my father's coat, and I want it back.",
    "The snow will cover the road before midnight.", "You were supposed to bring the photographs with you.", "I heard somebody walking around upstairs last night.",
    "My sister painted that picture when she was fifteen.", "They are going to sell the house whether we like it or not.", "Take the dog with you and don't stop at the bridge.",
    "What did the captain say when you showed him the ring?", "The engine makes a strange noise every time it rains.", "I have to be at the station before the shops open.",
    "It took us three days to find the other half of the ticket.", "Your mother would have laughed at a hat like that.", "We buried the box under the old apple tree.",
    "There were two glasses on the counter when I came in.", "Ask the teacher why the clock stopped at four.", "I would rather sleep in the car than spend a night in there.",
];
const SHORT: &[&str] = &["No.", "What?", "I know.", "Come on.", "All right.", "Not tonight."];
const TITLES: &[&str] = &["Harbor Road", "Three Days Later", "Eleanor Whitfield", "Winter 1962", "The Old Mill", "Chapter Two", "Marcus Bellamy", "Northern Station"];

/// What the generator meant to make: the script, and an edit that follows it.
pub struct Story {
    pub script: Value,
    pub pieces: Vec<Piece>,
}

/// A clean edit. Scenes are cut between camera positions, with second takes, walks, short answers and a title.
pub fn story(d: &mut Dice) -> Story {
    let mut lines: Vec<&str> = LINES.to_vec();
    for i in (1..lines.len()).rev() { lines.swap(i, d.below(i + 1)) }
    let mut titles: Vec<&str> = TITLES.to_vec();
    for i in (1..titles.len()).rev() { titles.swap(i, d.below(i + 1)) }
    let (mut scenes, mut pieces) = (vec![], vec![]);
    for (scene, card) in titles.iter().enumerate().take(3) {
        let set = d.next() % 1_000_000;
        let people = [d.next() % 9999, d.next() % 9999];
        let props: Vec<Vec<Prop>> = (0..3).map(|_| (0..3).map(|i| Prop { at: (40. + i as f32 * 190. + d.between(0., 60.), d.between(40., 100.)), size: (d.between(24., 46.), d.between(26., 50.)), color: std::array::from_fn(|_| d.between(0.05, 0.95)) }).collect()).collect();
        let master = |d: &mut Dice, camera: usize| {
            let mut t = Take::new(set, camera as u64, people[camera % 2], d);
            t.props = props[camera].clone();
            t
        };
        // Two takes from each side of the talk, and one from farther away.
        let takes: Vec<Take> = [0, 0, 1, 1, 2].iter().map(|c| master(d, *c)).collect();
        let mut used = [0.3f32; 5];
        let (mut elements, mut shots) = (vec![], vec![json!({"id": format!("{}A", scene + 1), "description": "Wide"})]);
        let mut add = |d: &mut Dice, k: usize, seconds: f32, says: Vec<String>, title: Option<String>, pieces: &mut Vec<Piece>| {
            let shot = format!("{}{}", scene + 1, ["B", "B", "C", "C", "A"][k]);
            pieces.push(Piece { take: takes[k].clone(), name: format!("s{scene}k{k}.mov"), start: used[k], seconds, scene, shot, says, title });
            used[k] += seconds + d.between(0.1, 1.5);
        };
        let title = card;
        elements.push(json!({"kind": "action", "text": format!("SUPER: \"{title}\"")}));
        add(d, 4, 2.2, vec![], Some(title.to_string()), &mut pieces);
        for turn in 0..4 {
            let mut say = vec![lines.pop().unwrap().to_string()];
            if d.below(3) == 0 { say.push(SHORT[d.below(SHORT.len())].to_string()) }
            for l in &say { elements.push(json!({"kind": "dialogue", "speaker": (["ELEANOR", "MARCUS"][turn % 2]), "text": l})) }
            // An actor changes a small word, and the listener mishears one now and then.
            let heard = say.iter().map(|l| {
                let mut out = Vec::new();
                for w in l.split_whitespace() {
                    if w.len() <= 3 && d.below(12) == 0 { continue }
                    out.push(if w.len() > 5 && d.below(14) == 0 { &w[..w.len() - 1] } else { w });
                }
                out.join(" ")
            }).collect();
            let k = (turn % 2) * 2 + d.below(2);
            let long = d.between(1.7, 2.8);
            add(d, k, long, heard, None, &mut pieces);
        }
        shots.push(json!({"id": format!("{}B", scene + 1), "description": "Eleanor"}));
        shots.push(json!({"id": format!("{}C", scene + 1), "description": "Marcus"}));
        scenes.push(json!({"id": format!("s{}", scene + 1), "number": (scene + 1).to_string(), "heading": format!("INT. ROOM {} - DAY", scene + 1), "elements": elements, "shots": shots}));
    }
    Story { script: json!({"scenes": scenes}), pieces }
}

pub fn settings(s: &Story, r: &Reel) -> Value {
    json!({"video": r.file, "cuts": r.cuts, "titles": r.titles, "script": s.script, "transcript": {"words": r.words}})
}
