//! Following one subject from frame to frame, in either direction in time.
use crate::{
    matcher::{alike, anywhere, beside, in_view, near, Grid, Place, Pyramid, Shape},
    Rect,
};
use std::collections::VecDeque;

/// Below this the subject counts as out of sight.
pub const SEEN: f64 = 0.5;
/// Picking the subject up again needs a clearer match than keeping it.
const AGAIN: f64 = 0.74;
/// The same subject keeps its colors. In levels out of 255.
const HUE: f64 = 7.;
/// Someone in the same color but lighter or darker differs by more than this overall, and by more
/// than this from part to part. Another exposure of the same person passes the second.
const LIGHT: (f64, f64) = (0.09, 0.05);
/// Something beside the subject that matches its look this well may be taken for it.
const TWIN: f64 = 0.8;
/// The look has changed if, since so many frames ago, it matches less than this, or its color, brightness
/// or the brightness from part to part moved by more than this. The first catches a sudden change, the second a slow one.
const CHANGED: [(usize, f64, f64, f64, f64); 2] = [(3, 0.85, 4., 0.07, 0.04), (12, 0.6, 7., 0.2, 0.065)];
/// After this many frames without a reason for doubt, the next one is told apart from the last.
const QUIET: usize = 15;
/// The runner-up must be this much worse, or the two cannot be told apart.
const CLEAR: f64 = 0.05;

pub struct Follower {
    size: (usize, usize),
    shape: Shape,
    place: Place,
    speed: (f64, f64),
    first: Grid,
    recent: Grid,
    /// Clearly different views of the subject met on the way.
    views: Vec<Grid>,
    hidden: usize,
    /// Frames left before a renewed match is trusted.
    trial: usize,
    past_cut: bool,
    trust: Trust,
    /// Its looks in the last few frames, oldest first.
    looks: VecDeque<Grid>,
    frame: usize,
    /// When there was last a reason for doubt.
    last: usize,
}

/// Why this may be someone else. Nothing here proves that it is not: this only sees looks.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Why {
    Again,
    Faint,
    Twin,
    Changed,
}

impl Why {
    pub fn reason(self) -> &'static str {
        match self {
            Why::Again => "It was out of sight and was picked up again only by its looks.",
            Why::Faint => "The match was faint.",
            Why::Twin => "Something that looks much the same was close to it.",
            Why::Changed => "The look of what was followed changed.",
        }
    }
}

/// A reason for doubt and the frame it began, counted along the run.
pub type Doubt = (Why, usize);

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Trust {
    /// Followed without a break from a box that a person drew. Decides which of two runs is kept.
    pub unbroken: bool,
    /// The latest one. It stays until a person draws a box.
    pub doubt: Option<Doubt>,
}

impl Trust {
    pub const BOXED: Trust = Trust { unbroken: true, doubt: None };
    pub const NONE: Trust = Trust { unbroken: false, doubt: None };
}

pub struct Step {
    pub place: Rect,
    /// How well the picture matches. It says nothing about who it is.
    pub confidence: f64,
    pub found: bool,
    pub trust: Trust,
    /// Frames just reported as found that turned out to be wrong.
    pub undo: usize,
    /// Something of the subject's shape and color, but not of its brightness, so not taken for it.
    pub unsure: Option<Rect>,
}

const TRIAL: usize = 5;

impl Follower {
    pub fn new(p: &Pyramid, size: (usize, usize), at: Rect, before: Option<&Follower>, trust: Trust) -> Follower {
        let (w, h) = (size.0 as f64, size.1 as f64);
        let shape = Shape::new(at.w * w, at.h * h);
        let place = Place { x: at.cx() * w, y: at.cy() * h, scale: 1. };
        let first = shape.look(p, place);
        // A corrected box may be cut differently, so only same-shaped views carry over.
        let views = before.filter(|b| (b.shape.w / b.shape.h / (at.w * w / (at.h * h)) - 1.).abs() < 0.1 && b.first.same(&first)).map_or(vec![], |b| vec![b.first.clone()]);
        Follower { size, shape, place, speed: (0., 0.), recent: first.clone(), first, views, hidden: 0, trial: 0, past_cut: false, trust, looks: VecDeque::new(), frame: 0, last: 0 }
    }

    fn rect(&self, p: Place) -> Rect {
        let (w, h) = (self.size.0 as f64, self.size.1 as f64);
        let (bw, bh) = (self.shape.w * p.scale / w, self.shape.h * p.scale / h);
        Rect { x: p.x / w - bw / 2., y: p.y / h - bh / 2., w: bw, h: bh }
    }

    fn judge(&self, p: &Pyramid, at: Place, score: f64) -> (f64, f64, Grid) {
        let look = self.shape.look(p, at);
        let seen = in_view(&self.recent, &look, &self.shape).max(in_view(&self.first, &look, &self.shape));
        // The box itself must be mostly inside the picture too.
        let r = self.rect(at);
        let inside = r.common(&Rect { x: 0., y: 0., w: 1., h: 1. }) / (r.w * r.h);
        ((score.clamp(0., 1.) * (0.55 + 0.45 * seen) * (0.4 + 0.6 * inside)).min(1.), seen * inside, look)
    }

    fn colors_match(&self, look: &Grid) -> bool {
        self.views.iter().chain([&self.first]).any(|v| v.hue(look, &self.shape) < HUE)
    }

    fn light_matches(&self, look: &Grid) -> bool {
        self.views.iter().chain([&self.first]).any(|v| {
            let (more, uneven) = v.light(look);
            v.hue(look, &self.shape) < HUE && (more.abs() < LIGHT.0 || uneven < LIGHT.1)
        })
    }

    fn doubt(&mut self, why: Why) {
        if self.trust.doubt.is_none() || why == Why::Again || self.frame - self.last > QUIET {
            self.trust.doubt = Some((why, self.frame));
        }
        self.last = self.frame;
    }

    /// Something alike beside it, or another look than a moment ago.
    fn look_around(&mut self, p: &Pyramid, at: Place, look: &Grid) {
        if self.frame.is_multiple_of(3) && beside(p, look, &self.shape, at) > TWIN {
            self.doubt(Why::Twin);
        }
        let changed = CHANGED.iter().any(|(ago, same, hue, light, uneven)| {
            let Some(old) = self.looks.len().checked_sub(*ago).map(|i| &self.looks[i]) else { return false };
            let (more, part) = old.light(look);
            alike(old, look, &self.shape) < *same || old.hue(look, &self.shape) > *hue || more.abs() > *light || part > *uneven
        });
        if changed {
            self.doubt(Why::Changed);
        }
        self.looks.push_back(look.clone());
        if self.looks.len() > CHANGED[1].0 {
            self.looks.pop_front();
        }
    }

    pub fn step(&mut self, p: &Pyramid, cut: bool) -> Step {
        self.frame += 1;
        let old = self.place;
        let mut mixed = self.first.clone();
        mixed.blend(&self.recent, 0.5);
        if cut {
            // Another camera: position, speed and size all start over.
            (self.speed, self.past_cut, self.hidden, self.trial) = ((0., 0.), true, self.hidden.max(1), 0);
        }
        let mut best: Option<(Place, f64, f64, Grid)> = None;
        if !self.past_cut {
            let ahead = Place { x: old.x + self.speed.0, y: old.y + self.speed.1, scale: old.scale };
            let (at, score) = near(p, std::slice::from_ref(&mixed), &self.shape, ahead, 12, &[0.96, 1., 1.04], 0.12);
            let (c, seen, look) = self.judge(p, at, score);
            best = Some((at, c, seen, look));
        }
        let mut jumped = false;
        let weak = best.as_ref().is_none_or(|b| b.1 < SEEN);
        // Looking everywhere is slow, so after the first few frames do it on every third.
        if weak && (cut || self.hidden < 4 || self.hidden.is_multiple_of(3)) {
            let mut looks = vec![mixed, self.first.clone()];
            looks.extend(self.views.iter().cloned());
            let scales: &[f64] = if self.past_cut { &[0.5, 0.63, 0.79, 1., 1.26, 1.59, 2.] } else { &[0.75, 0.87, 1., 1.15, 1.33] };
            let mut list = anywhere(p, &looks, &self.shape, old.scale, scales);
            if !self.past_cut {
                // A half hidden subject can pass for a small one. In one shot, size changes slowly.
                let most = 0.1 + 0.005 * self.hidden as f64;
                list.retain(|b| (b.0.scale / old.scale).ln().abs() < most);
            }
            let rival = list.get(1).map_or(0., |r| r.1);
            jumped = true;
            best = list.first().filter(|b| b.1 > rival + CLEAR).map(|b| {
                let (c, seen, look) = self.judge(p, b.0, b.1);
                (b.0, c, seen, look)
            });
        }
        let renewed = self.hidden > 0 || jumped;
        let limit = if renewed { AGAIN } else { SEEN };
        let confidence = best.as_ref().map_or(0., |b| b.1);
        let close = best.filter(|b| b.1 >= limit && (!renewed || self.colors_match(&b.3)));
        let unsure = close.as_ref().filter(|b| renewed && !self.light_matches(&b.3)).map(|b| self.rect(b.0));
        let Some((at, confidence, seen, look)) = close.filter(|_| unsure.is_none()) else {
            let undo = if self.trial > 0 { TRIAL - self.trial + 1 } else { 0 };
            (self.trial, self.hidden) = (0, self.hidden + 1 + undo);
            if !self.past_cut {
                // Carry on at the same pace for a while, as a walker behind a pole would.
                let fade = if self.hidden > 12 { 0.94 } else { 1. };
                self.speed = (self.speed.0 * fade, self.speed.1 * fade);
                let (w, h) = (self.size.0 as f64, self.size.1 as f64);
                self.place = Place { x: (old.x + self.speed.0).clamp(0., w), y: (old.y + self.speed.1).clamp(0., h), scale: old.scale };
            }
            return Step { place: self.rect(self.place), confidence: confidence.min(SEEN - 0.01), found: false, trust: Trust::NONE, undo, unsure };
        };
        // Out of sight even once, or too faint to be picked up again, it may be someone else from here on.
        if renewed || confidence < AGAIN {
            self.trust.unbroken = false;
            self.doubt(if renewed { Why::Again } else { Why::Faint });
        }
        if renewed {
            self.looks.clear();
            (self.hidden, self.trial, self.past_cut) = (0, TRIAL, false);
            self.place = at;
            self.speed = (0., 0.);
        } else {
            self.trial = self.trial.saturating_sub(1);
            let ease = |now: f64, was: f64, speed: f64| speed * 0.6 + (now - was) * 0.4;
            // Something sliding in front makes the visible part seem to slow down.
            if seen > 0.8 {
                self.speed = (ease(at.x, old.x, self.speed.0), ease(at.y, old.y, self.speed.1));
            }
            // Size is noisier than position, so take part of each change.
            self.place = Place { scale: old.scale * (at.scale / old.scale).powf(0.6), ..at };
        }
        self.look_around(p, at, &look);
        if confidence > 0.72 && seen > 0.85 && self.trial == 0 {
            self.recent.blend(&look, 0.1);
            let new = |v: &Grid| alike(v, &look, &self.shape) < 0.75;
            if self.views.len() < 5 && new(&self.first) && self.views.iter().all(new) {
                self.views.push(look);
            }
        }
        Step { place: self.rect(self.place), confidence, found: true, trust: self.trust, undo: 0, unsure: None }
    }
}
