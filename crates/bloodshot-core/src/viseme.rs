//! Character-agnostic 12-viseme Aardman / Preston-Blair lip-sync and blink track engine.
//!
//! Ported from `anomalyco/bloodshot` (`src/character/rig/viseme.blood`, MIT), plus helpers to
//! assign proportional word timing from plain dialogue text and map viseme/blink tracks onto
//! Producer's animation `face` keyframes (`smile`, `open`, `round`, `blink`).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Viseme {
    Rest,
    Mm,
    Fv,
    Th,
    Dd,
    Ch,
    Ee,
    Eh,
    Ah,
    Oh,
    Ooh,
    Aside,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TimedWord {
    pub text: String,
    pub start_s: f32,
    pub end_s: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FaceCue {
    pub viseme: Viseme,
    pub blink: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Options {
    pub lead_in_s: f32,
    pub lead_ms: f32,
    pub pause_s: f32,
    pub blink_interval_s: f32,
    pub seed: u64,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            lead_in_s: 0.0,
            lead_ms: 50.0,
            pause_s: 0.18,
            blink_interval_s: 3.2,
            seed: 1,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct VisemeKey {
    pub time_s: f32,
    pub viseme: Viseme,
    pub jaw: f32,
    pub wide: f32,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct BlinkKey {
    pub time_s: f32,
    pub closed: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VisemeTrack {
    pub fps: u32,
    pub cues: Vec<FaceCue>,
    pub keys: Vec<VisemeKey>,
    pub blinks: Vec<BlinkKey>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct StudioFaceKey {
    pub frame: u32,
    pub smile: f32,
    pub open: f32,
    pub round: f32,
    pub blink: f32,
}

struct VisemeDesc {
    name: &'static str,
    open_vowel: bool,
    blink_cost: i64,
    jaw: f32,
    wide: f32,
    round: f32,
    smile: f32,
}

const VISEME_DESCS: [VisemeDesc; 12] = [
    VisemeDesc { name: "Rest",  open_vowel: false, blink_cost: 0, jaw: 0.0,  wide: 0.0,  round: 0.0,  smile: 0.12 },
    VisemeDesc { name: "Mm",    open_vowel: false, blink_cost: 1, jaw: 0.02, wide: 0.05, round: 0.05, smile: 0.08 },
    VisemeDesc { name: "Fv",    open_vowel: false, blink_cost: 3, jaw: 0.14, wide: 0.25, round: 0.08, smile: 0.10 },
    VisemeDesc { name: "Th",    open_vowel: false, blink_cost: 3, jaw: 0.22, wide: 0.18, round: 0.10, smile: 0.12 },
    VisemeDesc { name: "Dd",    open_vowel: false, blink_cost: 2, jaw: 0.26, wide: 0.20, round: 0.10, smile: 0.12 },
    VisemeDesc { name: "Ch",    open_vowel: false, blink_cost: 3, jaw: 0.24, wide: 0.10, round: 0.55, smile: 0.08 },
    VisemeDesc { name: "Ee",    open_vowel: true,  blink_cost: 7, jaw: 0.34, wide: 0.85, round: 0.05, smile: 0.55 },
    VisemeDesc { name: "Eh",    open_vowel: true,  blink_cost: 7, jaw: 0.52, wide: 0.55, round: 0.12, smile: 0.30 },
    VisemeDesc { name: "Ah",    open_vowel: true,  blink_cost: 9, jaw: 0.85, wide: 0.30, round: 0.20, smile: 0.18 },
    VisemeDesc { name: "Oh",    open_vowel: true,  blink_cost: 9, jaw: 0.68, wide: 0.05, round: 0.82, smile: 0.05 },
    VisemeDesc { name: "Ooh",   open_vowel: true,  blink_cost: 9, jaw: 0.38, wide: 0.0,  round: 0.96, smile: 0.0  },
    VisemeDesc { name: "Aside", open_vowel: false, blink_cost: 4, jaw: 0.08, wide: 0.45, round: 0.05, smile: 0.68 },
];

fn viseme_id(v: Viseme) -> usize {
    match v {
        Viseme::Rest => 0,
        Viseme::Mm => 1,
        Viseme::Fv => 2,
        Viseme::Th => 3,
        Viseme::Dd => 4,
        Viseme::Ch => 5,
        Viseme::Ee => 6,
        Viseme::Eh => 7,
        Viseme::Ah => 8,
        Viseme::Oh => 9,
        Viseme::Ooh => 10,
        Viseme::Aside => 11,
    }
}

pub fn viseme_name(v: Viseme) -> &'static str {
    VISEME_DESCS[viseme_id(v)].name
}

fn is_ascii_vowel(c: u8) -> bool {
    matches!(c, b'a' | b'e' | b'i' | b'o' | b'u')
}

fn is_open_vowel(v: Viseme) -> bool {
    VISEME_DESCS[viseme_id(v)].open_vowel
}

fn viseme_weight(v: Viseme) -> usize {
    if is_open_vowel(v) { 2 } else { 1 }
}

fn push_dedup(out: &mut Vec<Viseme>, v: Viseme) {
    if out.last().copied() != Some(v) {
        out.push(v);
    }
}

fn has_vowel_before(letters: &[u8], end: usize) -> bool {
    letters[..end].iter().any(|&c| is_ascii_vowel(c))
}

fn hash64(k: u64) -> u64 {
    let mut x = (k ^ 0x517cc1b727220a95).wrapping_mul(0x9e3779b97f4a7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
    x ^ (x >> 31)
}

fn rand01(k: u64) -> f32 {
    (hash64(k) >> 40) as f32 / 16_777_216.0
}

fn extract_letters(word: &str) -> (Vec<u8>, bool) {
    let mut letters = Vec::with_capacity(word.len());
    let mut has_apos = false;
    for &b in word.as_bytes() {
        if b.is_ascii_uppercase() {
            letters.push(b + 32);
        } else if b.is_ascii_lowercase() {
            letters.push(b);
        } else if b == b'\'' {
            has_apos = true;
        }
    }
    (letters, has_apos)
}

fn is_to_ooh(ls: &[u8], i: usize) -> bool {
    let n = ls.len();
    if i == 0 || ls[i] != b'o' {
        return false;
    }
    let prev = ls[i - 1];
    if (prev == b't' || prev == b'd') && n == 2 && i == 1 {
        return true;
    }
    if i == 2 && n == 3 && ls[0] == b'w' && ls[1] == b'h' {
        return true;
    }
    if i == 1 && prev == b't' && n >= 4 && ls[2] == b'd' && ls[3] == b'a' {
        return true;
    }
    false
}

fn is_short_oo_word(ls: &[u8]) -> bool {
    ls.starts_with(b"blood") || ls.starts_with(b"flood")
}

fn is_would_word(ls: &[u8]) -> bool {
    ls.starts_with(b"would") || ls.starts_with(b"could") || ls.starts_with(b"should")
}

fn is_silent_l(ls: &[u8], i: usize) -> bool {
    if ls[i] != b'l' {
        return false;
    }
    if i == 2
        && (ls.starts_with(b"talk")
            || ls.starts_with(b"walk")
            || ls.starts_with(b"calm")
            || ls.starts_with(b"palm")
            || ls == b"half"
            || ls == b"calf")
    {
        return true;
    }
    if i == 3
        && (ls.starts_with(b"chalk") || ls.starts_with(b"would") || ls.starts_with(b"could"))
    {
        return true;
    }
    if i == 4 && ls.starts_with(b"should") {
        return true;
    }
    false
}

fn map_digraph(ls: &[u8], i: usize) -> Option<Viseme> {
    let a = ls[i];
    let b = ls[i + 1];
    if a == b't' && b == b'h' {
        return Some(Viseme::Th);
    }
    if (a == b's' || a == b'c') && b == b'h' {
        return Some(Viseme::Ch);
    }
    if a == b'p' && b == b'h' {
        return Some(Viseme::Fv);
    }
    if (a == b'w' && b == b'h') || (a == b'q' && b == b'u') {
        return Some(Viseme::Ooh);
    }
    if (a == b'n' && b == b'g') || (a == b'c' && b == b'k') {
        return Some(Viseme::Dd);
    }
    if (a == b'e' && b == b'e') || (a == b'e' && b == b'a') {
        return Some(Viseme::Ee);
    }
    if a == b'o' && b == b'o' {
        return Some(if is_short_oo_word(ls) {
            Viseme::Ah
        } else {
            Viseme::Ooh
        });
    }
    if a == b'o' && b == b'a' {
        return Some(Viseme::Oh);
    }
    if a == b'o' && b == b'u' {
        return Some(if (i > 0 && ls[i - 1] == b'y') || is_would_word(ls) {
            Viseme::Ooh
        } else {
            Viseme::Oh
        });
    }
    if a == b'o' && b == b'w' {
        return Some(Viseme::Oh);
    }
    if a == b'a' && (b == b'i' || b == b'y') {
        return Some(Viseme::Eh);
    }
    None
}

/// Converts a single English word (ignoring punctuation/case) to a deduplicated viseme list.
pub fn word_visemes(word: &str) -> Vec<Viseme> {
    let (raw, has_apos) = extract_letters(word);
    let mut out = Vec::new();
    if raw.is_empty() {
        return out;
    }
    let n = raw.len();
    let silent_e = n > 2
        && raw[n - 1] == b'e'
        && !is_ascii_vowel(raw[n - 2])
        && raw[n - 2] != b'l'
        && raw[n - 2] != b'y'
        && has_vowel_before(&raw, n - 1);
    let end = if silent_e { n - 1 } else { n };
    let mut i = 0;
    while i < end {
        let c = raw[i];
        if c == b'y' && i + 2 < end && raw[i + 1] == b'o' && raw[i + 2] == b'u' {
            push_dedup(&mut out, Viseme::Ee);
            push_dedup(&mut out, Viseme::Ooh);
            i += 3;
            continue;
        }
        if i + 1 < end {
            if let Some(dv) = map_digraph(&raw, i) {
                push_dedup(&mut out, dv);
                i += 2;
                continue;
            }
        }
        if matches!(c, b'm' | b'b' | b'p') {
            push_dedup(&mut out, Viseme::Mm);
        } else if matches!(c, b'f' | b'v') {
            push_dedup(&mut out, Viseme::Fv);
        } else if c == b'l' {
            if !is_silent_l(&raw, i) {
                push_dedup(&mut out, Viseme::Dd);
            }
        } else if c == b'r' {
            push_dedup(&mut out, Viseme::Dd);
        } else if c == b'w' {
            push_dedup(&mut out, Viseme::Ooh);
        } else if c == b'j' {
            push_dedup(&mut out, Viseme::Ch);
        } else if c == b'a' {
            push_dedup(
                &mut out,
                if silent_e && i + 2 == end {
                    Viseme::Eh
                } else {
                    Viseme::Ah
                },
            );
        } else if c == b'e' {
            let short_open = end <= 2 && i + 1 == end;
            push_dedup(&mut out, if short_open { Viseme::Ee } else { Viseme::Eh });
        } else if c == b'i' {
            let long_i = end == 1
                || (has_apos && i == 0 && end == 2)
                || (silent_e && i + 2 == end);
            push_dedup(&mut out, if long_i { Viseme::Ah } else { Viseme::Ee });
        } else if c == b'o' {
            push_dedup(
                &mut out,
                if is_to_ooh(&raw, i) {
                    Viseme::Ooh
                } else {
                    Viseme::Oh
                },
            );
        } else if c == b'u' {
            push_dedup(&mut out, Viseme::Ooh);
        } else if c == b'y' {
            let no_vowel = !has_vowel_before(&raw, i);
            let is_last = i + 1 == end;
            push_dedup(
                &mut out,
                if is_last && no_vowel {
                    Viseme::Ah
                } else {
                    Viseme::Ee
                },
            );
        } else if c == b'h' {
            if i + 1 == end || !is_ascii_vowel(raw[i + 1]) {
                push_dedup(&mut out, Viseme::Dd);
            }
        } else {
            push_dedup(&mut out, Viseme::Dd);
        }
        i += 1;
    }
    out
}

fn round_frame(t_s: f32, fps: usize, limit: usize) -> usize {
    if t_s <= 0.0 {
        return 0;
    }
    ((t_s * fps as f32 + 0.5) as usize).min(limit)
}

fn sample_weighted(vs: &[Viseme], k: usize, span: usize, total_w: usize) -> Viseme {
    let target = (2 * k + 1) * total_w;
    let mut acc = 0usize;
    for &v in vs {
        acc += viseme_weight(v);
        if target <= 2 * acc * span {
            return v;
        }
    }
    *vs.last().unwrap_or(&Viseme::Rest)
}

fn enforce_bilabials(track: &mut [FaceCue], vs: &[Viseme], s0: usize, span: usize, total_w: usize) {
    let mut acc = 0usize;
    for &v in vs {
        let w = viseme_weight(v);
        if v == Viseme::Mm {
            let mid = 2 * acc + w;
            let rel = ((mid * span) / (2 * total_w)).min(span - 1);
            let lo = rel.saturating_sub(1);
            let hi = (rel + 1).min(span - 1);
            let found = (lo..=hi).any(|c| track[s0 + c].viseme == Viseme::Mm);
            if !found {
                track[s0 + rel].viseme = Viseme::Mm;
            }
        }
        acc += w;
    }
}

fn carry_viseme(vs: &[Viseme], span: usize) -> Viseme {
    if vs.is_empty() {
        return Viseme::Rest;
    }
    if span == 1 && vs[0] == Viseme::Mm && vs.len() > 1 {
        return vs[1];
    }
    let last = vs[vs.len() - 1];
    if last != Viseme::Mm {
        last
    } else if vs.len() > 1 {
        vs[vs.len() - 2]
    } else {
        Viseme::Dd
    }
}

fn blink_cost(v: Viseme) -> i64 {
    VISEME_DESCS[viseme_id(v)].blink_cost
}

fn insert_blinks(track: &mut [FaceCue], fps: usize, opts: Options) {
    let n = track.len();
    if n < 6 || opts.blink_interval_s <= 0.1 {
        return;
    }
    let hold = if fps >= 12 { 2 } else { 1 };
    let search = ((0.45 * fps as f32 + 0.5) as usize).max(1);
    let min_gap = (hold + 2).max(fps);
    let first_t = opts.lead_in_s
        + 0.45 * opts.blink_interval_s * (0.75 + 0.40 * rand01(opts.seed.wrapping_add(17)));
    let mut cursor = first_t;
    let mut last_blink = 0usize;
    let mut has_prev = false;
    let mut idx = 0u64;
    let dur_s = n as f32 / fps as f32;
    while cursor < dur_s - 0.25 {
        let center = round_frame(cursor, fps, n - 1);
        let lo = center.saturating_sub(search).max(2);
        let hi_limit = n.saturating_sub(hold + 2);
        let hi = (center + search).min(hi_limit);
        if lo <= hi {
            let mut best = center;
            let mut best_score = i64::MAX;
            let mut picked = false;
            for (c, cue) in track.iter().enumerate().take(hi + 1).skip(lo) {
                if has_prev && c < last_blink + min_gap {
                    continue;
                }
                let dist = c.abs_diff(center) as i64;
                let score = blink_cost(cue.viseme) * 10 + dist;
                if score < best_score {
                    best_score = score;
                    best = c;
                    picked = true;
                }
            }
            if picked {
                for b in 0..hold {
                    if best + b < n {
                        track[best + b].blink = true;
                    }
                }
                last_blink = best;
                has_prev = true;
            }
        }
        idx += 1;
        let jitter = 0.85
            + 0.30 * rand01(opts.seed.wrapping_add(idx.wrapping_mul(131)).wrapping_add(7));
        cursor += opts.blink_interval_s * jitter;
    }
}

/// Assigns proportional word timestamps across `[start_s, end_s]` from plain dialogue text.
pub fn words_from_script(script: &str, start_s: f32, end_s: f32) -> Vec<TimedWord> {
    let tokens: Vec<&str> = script
        .split_whitespace()
        .filter(|w| w.bytes().any(|b| b.is_ascii_alphanumeric()))
        .collect();
    if tokens.is_empty() || !(end_s > start_s) {
        return Vec::new();
    }
    let weights: Vec<f32> = tokens
        .iter()
        .map(|w| {
            let len = w.chars().filter(|c| c.is_ascii_alphabetic()).count().max(1) as f32;
            let pause = if w.ends_with(['.', '!', '?']) {
                1.8
            } else if w.ends_with([',', ';', ':']) {
                0.9
            } else {
                0.0
            };
            len + 1.0 + pause
        })
        .collect();
    let total: f32 = weights.iter().sum();
    let span = end_s - start_s;
    let mut cursor = start_s;
    let mut out = Vec::with_capacity(tokens.len());
    for (token, w) in tokens.into_iter().zip(weights) {
        let dur = span * (w / total);
        let pause_tail = if token.ends_with(['.', '!', '?']) {
            (dur * 0.28).min(0.22)
        } else if token.ends_with([',', ';', ':']) {
            (dur * 0.16).min(0.12)
        } else {
            0.0
        };
        let end = (cursor + dur - pause_tail).max(cursor + 0.04).min(end_s);
        out.push(TimedWord {
            text: token.to_owned(),
            start_s: cursor,
            end_s: end,
        });
        cursor += dur;
    }
    out
}

/// Builds an exposure-rate `VisemeTrack` spanning `dur_s` seconds at `fps`.
pub fn build_track(words: &[TimedWord], dur_s: f32, fps: u32, options: Options) -> VisemeTrack {
    if !(dur_s > 0.0) || fps == 0 {
        return VisemeTrack {
            fps,
            cues: Vec::new(),
            keys: Vec::new(),
            blinks: Vec::new(),
        };
    }
    let fps_u = fps as usize;
    let count = ((dur_s * fps as f32 + 0.999) as usize).max(1);
    let mut cues = vec![
        FaceCue {
            viseme: Viseme::Rest,
            blink: false,
        };
        count
    ];
    let lead_s = options.lead_ms * 0.001;
    let mut has_prev = false;
    let mut prev_end_s = 0.0_f32;
    let mut prev_s1 = 0usize;
    let mut prev_carry = Viseme::Rest;

    for w in words {
        let vs = word_visemes(&w.text);
        if vs.is_empty() {
            continue;
        }
        let t0 = options.lead_in_s + w.start_s - lead_s;
        let t1_raw = options.lead_in_s + w.end_s.max(w.start_s + 0.02) - lead_s;
        if t0 >= dur_s || t1_raw <= 0.0 {
            continue;
        }
        let mut s0 = round_frame(t0, fps_u, count - 1);
        if has_prev && s0 < prev_s1 {
            if prev_s1 >= count {
                continue;
            }
            s0 = prev_s1;
        }
        let s1 = (s0 + 1).max(round_frame(t1_raw, fps_u, count));
        if has_prev && s0 > prev_s1 {
            let gap_s = w.start_s - prev_end_s;
            if gap_s >= 0.0 && gap_s <= options.pause_s {
                let onset_glide = !is_open_vowel(vs[0]) || vs[0] == Viseme::Ee;
                for (g, cue) in cues.iter_mut().enumerate().take(s0).skip(prev_s1) {
                    let anticipate = g + 1 == s0
                        && (s0 - prev_s1 >= 2 || (onset_glide && vs[0] != prev_carry));
                    cue.viseme = if anticipate { vs[0] } else { prev_carry };
                }
            }
        }
        let span = s1 - s0;
        let total_w: usize = vs.iter().map(|&v| viseme_weight(v)).sum();
        for (k, cue) in cues.iter_mut().skip(s0).take(span).enumerate() {
            cue.viseme = sample_weighted(&vs, k, span, total_w);
        }
        if span == 1 && vs.len() >= 2 && has_prev && cues[s0].viseme == prev_carry {
            cues[s0].viseme = vs[0];
        }
        enforce_bilabials(&mut cues, &vs, s0, span, total_w);
        has_prev = true;
        prev_end_s = w.end_s;
        prev_s1 = s1;
        prev_carry = carry_viseme(&vs, span);
    }

    insert_blinks(&mut cues, fps_u, options);

    let mut keys = Vec::new();
    let mut blinks = Vec::new();
    let mut last_v: Option<Viseme> = None;
    let mut last_b = false;
    for (i, cue) in cues.iter().enumerate() {
        let t = i as f32 / fps as f32;
        if last_v != Some(cue.viseme) {
            let d = &VISEME_DESCS[viseme_id(cue.viseme)];
            keys.push(VisemeKey {
                time_s: t,
                viseme: cue.viseme,
                jaw: d.jaw,
                wide: d.wide,
            });
            last_v = Some(cue.viseme);
        }
        if cue.blink != last_b {
            blinks.push(BlinkKey {
                time_s: t,
                closed: if cue.blink { 1.0 } else { 0.0 },
            });
            last_b = cue.blink;
        }
    }

    VisemeTrack {
        fps,
        cues,
        keys,
        blinks,
    }
}

/// Applies an `Aside` smirk expression across `[at_s, at_s + hold_s)`, keeping blinks intact.
pub fn set_aside(track: &mut VisemeTrack, at_s: f32, hold_s: f32) {
    let n = track.cues.len();
    if n == 0 || track.fps == 0 || !(hold_s > 0.0) {
        return;
    }
    let fps_u = track.fps as usize;
    let s0 = round_frame(at_s, fps_u, n);
    let s1 = round_frame(at_s + hold_s, fps_u, n);
    for cue in track.cues.iter_mut().take(s1).skip(s0) {
        cue.viseme = Viseme::Aside;
    }
}

/// Maps a `VisemeTrack` onto Producer's animation `face` keyframes (`frame` in
/// `1..=total_frames`, `smile`/`open`/`round`/`blink` in `0.0..=1.0`, capped at `max_keys`).
pub fn to_studio_face_keys(
    track: &VisemeTrack,
    fps: u32,
    total_frames: u32,
    max_keys: usize,
) -> Vec<StudioFaceKey> {
    if track.cues.is_empty() || fps == 0 || total_frames == 0 || max_keys == 0 {
        return Vec::new();
    }
    let cap = max_keys.min(128);
    let mut raw: Vec<StudioFaceKey> = Vec::new();
    let mut prev: Option<(Viseme, bool)> = None;
    for (i, cue) in track.cues.iter().enumerate() {
        let frame = (i as u32 + 1).min(total_frames);
        let state = (cue.viseme, cue.blink);
        let is_edge = i == 0 || i + 1 == track.cues.len();
        if !is_edge && prev == Some(state) {
            continue;
        }
        if raw.last().is_some_and(|k| k.frame == frame) {
            raw.pop();
        }
        let d = &VISEME_DESCS[viseme_id(cue.viseme)];
        raw.push(StudioFaceKey {
            frame,
            smile: d.smile.clamp(0.0, 1.0),
            open: d.jaw.clamp(0.0, 1.0),
            round: d.round.clamp(0.0, 1.0),
            blink: if cue.blink { 1.0 } else { 0.0 },
        });
        prev = Some(state);
    }
    if raw.len() <= cap {
        return raw;
    }
    if cap == 1 {
        return vec![raw[0]];
    }
    let mut sampled = Vec::with_capacity(cap);
    let last_idx = raw.len() - 1;
    let mut prev_frame = 0u32;
    for k in 0..cap {
        let idx = (k * last_idx) / (cap - 1);
        let item = raw[idx];
        if item.frame <= prev_frame {
            continue;
        }
        prev_frame = item.frame;
        sampled.push(item);
    }
    sampled
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_classic_english_words_to_expected_visemes() {
        assert_eq!(word_visemes("mom"), vec![Viseme::Mm, Viseme::Oh, Viseme::Mm]);
        assert_eq!(word_visemes("pop"), vec![Viseme::Mm, Viseme::Oh, Viseme::Mm]);
        assert!(word_visemes("five").contains(&Viseme::Fv));
        assert_eq!(word_visemes("think")[0], Viseme::Th);
        assert!(word_visemes("moon").contains(&Viseme::Ooh));
        assert!(word_visemes("blood").contains(&Viseme::Ah));
        assert_eq!(word_visemes("..."), Vec::<Viseme>::new());
    }

    #[test]
    fn track_has_anticipation_bilabials_and_blinks() {
        let words = vec![
            TimedWord { text: "Hello".into(), start_s: 0.4, end_s: 0.9 },
            TimedWord { text: "mom".into(), start_s: 1.0, end_s: 1.4 },
            TimedWord { text: "today".into(), start_s: 1.6, end_s: 2.2 },
        ];
        let track = build_track(&words, 4.0, 24, Options::default());
        assert!(track.cues.len() >= 96);
        // Anticipation shifts onset earlier by 50 ms (~frame 8 instead of frame 10).
        assert_ne!(track.cues[8].viseme, Viseme::Rest);
        // Bilabial Mm must be present during "mom".
        assert!(track.cues[22..36].iter().any(|c| c.viseme == Viseme::Mm));
        // Over 4 seconds with default 3.2 s blink interval, at least one blink occurs.
        assert!(track.cues.iter().any(|c| c.blink));
        assert!(!track.keys.is_empty());
    }

    #[test]
    fn words_from_script_and_studio_face_keys_stay_bounded_and_ordered() {
        let words = words_from_script("Hello studio, welcome to Bloodshot!", 0.2, 4.5);
        assert_eq!(words.len(), 5);
        for pair in words.windows(2) {
            assert!(pair[0].end_s <= pair[1].start_s + 0.001);
        }
        let track = build_track(&words, 5.0, 24, Options::default());
        let keys = to_studio_face_keys(&track, 24, 120, 128);
        assert!(!keys.is_empty() && keys.len() <= 128);
        let mut prev_f = 0;
        for k in &keys {
            assert!((1..=120).contains(&k.frame));
            assert!(k.frame > prev_f);
            prev_f = k.frame;
            for v in [k.smile, k.open, k.round, k.blink] {
                assert!((0.0..=1.0).contains(&v) && v.is_finite());
            }
        }
    }
}
