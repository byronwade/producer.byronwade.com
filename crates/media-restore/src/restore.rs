//! Clean up noisy or soft footage.
use crate::{
    denoise::{self, Near, Noise, Tables},
    frame::{Frame, Plane},
    job::{self, Common, Plan, View, Work},
    motion::{search, Field, Pyramid},
    number, round, sharpen, Result,
};
use serde_json::{json, Value};
use std::{collections::BTreeMap, path::Path};

/// Below this the picture is already clean, and touching it could only do harm.
const QUIET: f32 = 0.6;

pub struct Restore {
    pub depth: u32,
    pub threads: usize,
    /// 1 removes exactly the noise that was measured.
    pub strength: f32,
    pub fixed: Option<f32>,
    pub deblur: f32,
    pub width: Option<f32>,
    /// Frames used on each side.
    pub around: usize,
    pub tables: Tables,
    pub looks: BTreeMap<usize, Pyramid>,
    pub fields: BTreeMap<(usize, usize), Field>,
    pub noise: BTreeMap<usize, Noise>,
    pub echo: BTreeMap<usize, Option<(f32, bool)>>,
    pub blur: BTreeMap<usize, Option<f32>>,
}

impl Restore {
    pub fn new(depth: u32, threads: usize) -> Restore {
        Restore {
            depth, threads, strength: 1., fixed: None, deblur: 0., width: None, around: 2, tables: Tables::default(),
            looks: BTreeMap::new(), fields: BTreeMap::new(), noise: BTreeMap::new(), echo: BTreeMap::new(), blur: BTreeMap::new(),
        }
    }
    fn field(&mut self, view: &View, a: usize, b: usize) {
        if self.fields.contains_key(&(a, b)) {
            return;
        }
        for i in [a, b] {
            self.looks.entry(i).or_insert_with(|| Pyramid::new(view.frame(i), self.depth, true));
        }
        let unit = (1u32 << (self.depth - 8)) as f32;
        let (p, q) = ((&self.looks[&a], &view.frame(a).planes[0]), (&self.looks[&b], &view.frame(b).planes[0]));
        let field = search(p, q, unit, self.threads);
        self.fields.insert((a, b), field);
    }
    fn measured(&mut self, view: &View, i: usize) -> Noise {
        if let Some(n) = self.noise.get(&i) {
            return *n;
        }
        let other = if view.together(i, i + 1) { i + 1 } else if i > 0 && view.together(i - 1, i) { i - 1 } else { i };
        let n = if other == i {
            Noise::default()
        } else {
            self.field(view, i, other);
            denoise::measure(view.frame(i), view.frame(other), &self.fields[&(i, other)], self.depth)
        };
        self.noise.insert(i, n);
        n
    }
    /// How far what changes around this picture is new each time, as noise is, instead of rolling on, as water does.
    fn echo(&mut self, view: &View, close: &[usize]) -> Option<(f32, bool)> {
        let mut list = Vec::new();
        for j in close.iter().copied().filter(|j| *j > 0 && view.together(j - 1, j + 1)) {
            if !self.echo.contains_key(&j) {
                self.field(view, j, j - 1);
                self.field(view, j, j + 1);
                let near = |k: usize| (&**view.frame(k), &self.fields[&(j, k)]);
                let echo = denoise::echo(view.frame(j), near(j - 1), near(j + 1));
                self.echo.insert(j, echo);
            }
            list.extend(self.echo[&j]);
        }
        // Encoders hide noise in some pictures and not in others. One picture that clearly holds noise is enough,
        // but not beside one that changed unevenly: a cut may have been missed there.
        list.into_iter().reduce(|a, b| (a.0.max(b.0), a.1 && b.1))
    }
    /// Frames of this shot within `reach` of `i`.
    fn close(view: &View, i: usize, reach: usize) -> Vec<usize> {
        (i.saturating_sub(reach)..=i + reach).filter(|j| view.together(i, *j)).collect()
    }
}

impl Work for Restore {
    fn reach(&self) -> (usize, usize) {
        (3, 3)
    }
    fn make(&mut self, view: &View, i: usize, _part: f64) -> Result<(Frame, Value)> {
        self.looks.retain(|k, _| *k + 3 >= i);
        self.fields.retain(|k, _| k.0 + 3 >= i);
        self.noise.retain(|k, _| *k + 3 >= i);
        self.echo.retain(|k, _| *k + 3 >= i);
        self.blur.retain(|k, _| *k + 3 >= i);
        let frame = view.frame(i).clone();
        let close = Self::close(view, i, 2);
        let mut noise = match self.fixed {
            Some(level) => Noise::flat(level),
            None => {
                // The middle value over five frames, so one odd frame cannot make the strength jump.
                let list: Vec<Noise> = close.iter().map(|j| self.measured(view, *j)).collect();
                let middle = |get: &dyn Fn(&Noise) -> f32| {
                    let mut v: Vec<f32> = list.iter().map(get).collect();
                    v.sort_by(f32::total_cmp);
                    v[v.len() / 2]
                };
                Noise { luma: std::array::from_fn(|k| middle(&|n| n.luma[k])), chroma: std::array::from_fn(|k| middle(&|n| n.chroma[k])),
                    busy: list.iter().filter(|n| n.busy).count() * 2 > list.len() }
            }
        };
        let highest = |n: &Noise| n.luma.iter().chain(&n.chroma).fold(0f32, |a, b| a.max(*b));
        let mut unsure = false;
        if self.fixed.is_none() && highest(&noise) >= QUIET {
            // Between water and plain noise the person is told, and also when nothing could be checked, as in a shot of
            // two pictures. Strong changes well below noise are left alone, because softening water shows, and weak ones
            // when they clearly roll on.
            match self.echo(view, &close) {
                Some((e, even)) if even && e >= denoise::SURE => {}
                Some((e, _)) if e < 0. || e < 0.4 && noise.mean() >= 4. => noise = Noise { busy: true, ..Noise::default() },
                _ => unsure = true,
            }
        }
        let (level, peak) = (noise.mean(), highest(&noise));
        let active = self.strength > 0. && (self.fixed.is_some_and(|f| f > 0.) || peak >= QUIET);
        let mut done = if active {
            let quiet = |v: f32| if self.fixed.is_none() && v < QUIET { 0. } else { v * self.strength };
            let remove = Noise { luma: noise.luma.map(|v| v * self.strength), chroma: noise.chroma.map(quiet), busy: false };
            let near: Vec<usize> = close.iter().copied().filter(|j| *j != i && j.abs_diff(i) <= self.around).collect();
            for j in &near {
                self.field(view, i, *j);
            }
            let near: Vec<Near> = near.iter().map(|j| Near { frame: view.frame(*j), field: &self.fields[&(i, *j)], order: *j as i32 - i as i32 }).collect();
            denoise::clean(&self.tables, &frame, &near, &remove, self.depth, self.threads)
        } else {
            (*frame).clone()
        };
        let unit = (1u32 << (self.depth - 8)) as f32;
        let mut width = None;
        for j in &close {
            if !self.blur.contains_key(j) {
                let w = sharpen::measure(&view.frame(*j).planes[0], unit, level, self.threads);
                self.blur.insert(*j, w);
            }
        }
        let mut list: Vec<f32> = close.iter().filter_map(|j| self.blur[j]).collect();
        list.sort_by(f32::total_cmp);
        if !list.is_empty() {
            width = Some(list[list.len() / 2]);
        }
        if self.deblur > 0. {
            if let Some(w) = self.width.or(width) {
                let left = if active { level * 0.35 } else { level };
                done.planes[0] = sharpen::deblur(&done.planes[0], w, self.deblur, left, unit, ((1u32 << self.depth) - 1) as f32, self.threads);
            }
        }
        Ok((done, json!([round(level as f64), width.map(|w| round(w as f64)), active, noise.busy, unsure && active])))
    }
}

fn middle(mut list: Vec<f64>) -> Option<f64> {
    list.sort_by(f64::total_cmp);
    list.get(list.len() / 2).copied()
}

pub fn run(folder: &Path, config: &Value) -> Result<Value> {
    job::with_source(folder, config, |src| {
        let common = Common::read(config, src, &["denoise", "noise", "deblur", "blur", "speed"])?;
        let around = match config["speed"].as_str() {
            None if config["speed"].is_null() => 2,
            Some("best") => 2,
            Some("fast") => 1,
            _ => return Err("speed must be best or fast".into()),
        };
        let given = |key: &str, low: f64, high: f64| -> Result<Option<f32>> {
            Ok(if config[key].is_null() || config[key] == "auto" { None } else { Some(number(config, key, 0., low, high)? as f32) })
        };
        let mut work = Restore {
            strength: 2. * number(config, "denoise", 0.5, 0., 1.)? as f32,
            fixed: given("noise", 0., 50.)?,
            deblur: number(config, "deblur", 0., 0., 1.)? as f32,
            width: given("blur", 0.3, 4.)?,
            around,
            ..Restore::new(src.layout.depth, common.threads)
        };
        let done = job::run(folder, config, src, &common, &Plan::same(src, common.style(src), "restored"), &mut work)?;
        let mut r = done.fields;
        let noise = middle(done.notes.iter().filter_map(|n| n[0].as_f64()).collect()).unwrap_or(0.);
        let blur = middle(done.notes.iter().filter_map(|n| n[1].as_f64()).collect());
        let cleaned = done.notes.iter().filter(|n| n[2] == true).count();
        let mut advice = Vec::new();
        let busy = done.notes.iter().filter(|n| n[3] == true).count();
        if busy > 0 {
            let part = if busy == done.notes.len() { "this video".to_owned() } else { format!("{busy} frames of this video") };
            advice.push(format!("Small details move all over {part}, such as water, snow, rain, leaves or glitter. Noise cannot be told apart from them with certainty, so they were not cleaned. If there is real noise, set noise by hand, for example to 4, and check a preview."));
        }
        let unsure = done.notes.iter().filter(|n| n[4] == true).count();
        if unsure > 0 {
            advice.push(format!("On {unsure} frames it is not certain that what was removed was noise. It could be film grain or fine movement, such as small waves, or the shot is too short to check. Compare a preview, and set noise to 0 if the original looks better."));
        }
        if cleaned == 0 && busy == 0 && work.deblur == 0. {
            advice.push("This footage is already clean, so the picture was left as it is.".to_owned());
        }
        if noise > 9. {
            advice.push("This is very noisy. A learned noise reducer would keep more fine detail. If it is really clean choppy water, set noise to 0.".into());
        }
        if blur.is_some_and(|b| b > 0.8) && work.deblur == 0. {
            advice.push("The picture looks soft. Try deblur at 1 on a preview.".into());
        }
        if work.deblur > 0. && work.width.is_none() && blur.is_some_and(|b| b < 0.7) {
            advice.push("The edges already look sharp. Deblur can make them harsh, so compare a preview first.".into());
        }
        if blur.is_some_and(|b| b > 1.6) {
            advice.push("This is too blurred to bring back fully. Lost detail is not invented here. A learned model can guess it, but may change faces and text.".into());
        }
        r["preset"] = json!("restore");
        r["measured_noise"] = json!(noise);
        r["measured_blur"] = json!(blur);
        r["frames_cleaned"] = json!(cleaned);
        r["frames_too_busy_to_measure"] = json!(busy);
        r["frames_unsure"] = json!(unsure);
        r["advice"] = json!(advice);
        r["generative"] = json!(false);
        r["review_required"] = json!(true);
        Ok(r)
    })
}

/// For tests and tuning: how much of plane `p` differs from `q`.
pub fn mean_change(p: &Plane, q: &Plane) -> f64 {
    p.px.iter().zip(&q.px).map(|(a, b)| a.abs_diff(*b) as f64).sum::<f64>() / p.px.len() as f64
}
