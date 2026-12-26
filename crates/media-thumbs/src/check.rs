//! Does a finished picture still work at the size people really see it?
use crate::{color, formats::{Format, SMALL}, layers::Painted, picture::{resize, Area, Picture}, sight};
use media_core::round;
use serde_json::{json, Value};

/// Capitals shorter than this, in pixels at the small size, are a strain to read.
const TALL: f64 = 9.;
/// The web's rule for text of ordinary size. Tiny pictures need no less.
const CONTRAST: f64 = 4.5;
/// A letter can lose this much and still be read.
pub const TOO_SMALL: &str = "The title is too small to read in a list of videos. Use fewer words.";
const HIDDEN: f64 = 0.2;
/// The share of a face that may differ from the real frame.
const CHANGED: f64 = 0.02;

pub struct Review {
    pub problems: Vec<String>,
    pub cautions: Vec<String>,
    /// A face that was found is not what the camera saw.
    pub face_changed: bool,
    pub report: Value,
    pub contrast: f64,
}

pub fn small(p: &Picture) -> Picture {
    p.sized(p.whole(), SMALL, (SMALL * p.h + p.w / 2) / p.w)
}

/// Contrast between letters and what lies right around them, where it is weakest: a tenth of the letter pixels are worse than this.
fn weakest(small: &Picture, cover: &[u8]) -> Option<f64> {
    let light: Vec<f64> = (0..small.w * small.h).map(|i| color::luma(small.at(i % small.w, i / small.w))).collect();
    // Thin strokes never fill a whole small pixel, so take the fullest ones there are.
    let full = cover.iter().copied().max().filter(|m| *m > 60)? as f64 * 0.75;
    let mut all: Vec<f64> = Vec::new();
    for i in (0..cover.len()).filter(|i| cover[*i] as f64 >= full) {
        let (x, y) = (i % small.w, i / small.w);
        let (mut sum, mut n) = (0., 0.);
        for q in y.saturating_sub(3)..(y + 4).min(small.h) {
            for p in x.saturating_sub(3)..(x + 4).min(small.w) {
                if cover[q * small.w + p] < 16 {
                    sum += light[q * small.w + p];
                    n += 1.;
                }
            }
        }
        if n > 0. {
            all.push(color::contrast(light[i], sum / n));
        }
    }
    all.sort_by(f64::total_cmp);
    all.get(all.len() / 10).copied()
}

fn plain(t: &str) -> Vec<String> {
    t.split_whitespace().map(|w| w.chars().filter(|c| c.is_alphanumeric()).flat_map(|c| c.to_lowercase()).collect::<String>()).filter(|w| !w.is_empty()).collect()
}

/// How many words of the titles Windows can read in the small picture. Enlarged first, as an eye close to a screen would.
fn read_back(small: &Picture, titles: &str) -> Option<(usize, usize)> {
    let big = small.sized(small.whole(), small.w * 4, small.h * 4);
    let found = plain(&sight::read(&big)?.join(" "));
    let all = found.concat();
    let words = plain(titles);
    Some((words.iter().filter(|w| found.contains(w) || (w.chars().count() > 3 && all.contains(*w))).count(), words.len()))
}

pub fn review(f: &Format, p: &Painted, read: bool) -> Review {
    let (w, h) = (f.w as f64, f.h as f64);
    let tiny = small(&p.picture);
    let k = SMALL as f64 / w;
    let (mut problems, mut cautions) = (Vec::new(), Vec::new());
    let mut titles = Vec::new();
    let mut least = f64::MAX;
    for t in &p.titles {
        let cover = resize::<1>(&t.cover, f.w, f.h, Area::new(0., 0., w, h), tiny.w, tiny.h);
        let contrast = weakest(&tiny, &cover).unwrap_or(1.);
        least = least.min(contrast);
        let tall = t.cap * k;
        if tall < TALL {
            problems.push(TOO_SMALL.into());
        }
        if contrast < CONTRAST {
            problems.push("The title does not stand out enough from the picture behind it".into());
        }
        if t.hidden > HIDDEN {
            problems.push("A letter of the title is hidden behind the subject".into());
        }
        let allowed = f.title.times(w, h).grown(2.);
        if t.around.shared(&allowed).size() < t.around.size() - 1. {
            problems.push("The title is too close to the edge".into());
        }
        // Judged by ink, so an empty corner of the title's box is fine.
        let ink: f64 = t.cover.iter().map(|v| *v as f64).sum();
        for (a, what) in f.covered {
            let a = a.times(w, h);
            let under: f64 = (a.y as usize..(a.bottom() as usize).min(f.h)).map(|y| t.cover[y * f.w + a.x as usize..y * f.w + (a.right() as usize).min(f.w)].iter().map(|v| *v as f64).sum::<f64>()).sum();
            if under > ink * 0.002 {
                problems.push(format!("Part of the title is under {what}"));
            }
        }
        titles.push(json!({"layer": t.id, "lines": t.text, "font": t.font, "font_size": t.size, "capital_height_at_small_size": round(tall), "weakest_contrast": round(contrast), "most_hidden_letter": round(t.hidden)}));
    }
    for face in &p.faces {
        let inner = face.at.grown(-face.at.w * 0.06);
        if face.changed > CHANGED {
            problems.push("A face does not look as it does in the real picture. Something covers it, or shows through it.".into());
        }
        if inner.shared(&Area::new(0., 0., w, h)).size() < inner.size() * 0.9 {
            problems.push("A face is cut off at the edge".into());
        }
        if let Some((_, what)) = f.covered.iter().find(|(a, _)| a.times(w, h).shared(&inner).size() > inner.size() * 0.12) {
            problems.push(format!("Part of a face is under {what}"));
        }
    }
    for s in &p.shown {
        let main = &s.faces[..s.main];
        let part = main.iter().filter(|v| (0.02..0.85).contains(*v)).count();
        let gone = main.iter().filter(|v| **v < 0.02).count();
        if part > 0 {
            problems.push("A face is cut off at the edge".into());
        }
        if gone > 0 {
            cautions.push(format!("{gone} of the {} people in the picture {} not in this design", s.main, if gone == 1 { "is" } else { "are" }));
        }
        if s.keep.is_some_and(|k| k < 0.93) && gone == 0 {
            cautions.push(if s.main > 0 { "Part of a head is cut off at the edge" } else { "Part of the subject is cut off at the edge" }.into());
        }
    }
    if !p.solid {
        cautions.push("A picture here is see-through, so people in it do not look as they do in the real frame".into());
    }
    let read = if read { read_back(&tiny, &p.titles.iter().map(|t| t.text.join(" ")).collect::<Vec<_>>().join(" ")) } else { None };
    // Two faces with one fault are one message.
    for list in [&mut problems, &mut cautions] {
        let mut seen = std::collections::HashSet::new();
        list.retain(|p| seen.insert(p.clone()));
    }
    Review {
        contrast: least,
        report: json!({
            "small_width": SMALL, "titles": titles, "faces": p.faces.len(), "enlarged": round(p.enlarged),
            "words_read_at_small_size": read.map(|r| json!({"read": r.0, "of": r.1})),
        }),
        problems,
        cautions,
        face_changed: p.faces.iter().any(|f| f.changed > CHANGED),
    }
}
