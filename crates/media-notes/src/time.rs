//! Frame rates and timecode. Positions are whole frames of the movie.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rate {
    pub num: i64,
    pub den: i64,
}

impl Rate {
    /// "25" or "30000/1001", as a saved movie writes it.
    pub fn parse(text: &str) -> Option<Rate> {
        let (a, b) = text.split_once('/').unwrap_or((text, "1"));
        let (num, den) = (a.trim().parse().ok()?, b.trim().parse().ok()?);
        (num > 0 && den > 0 && num <= 1_000_000 && den <= 10_000 && num >= den).then_some(Rate { num, den })
    }
    pub fn fps(self) -> f64 {
        self.num as f64 / self.den as f64
    }
    /// The whole number that timecode counts to: 30 for 29.97.
    pub fn nominal(self) -> i64 {
        (self.num + self.den - 1) / self.den
    }
    pub fn seconds(self, frame: i64) -> f64 {
        frame as f64 / self.fps()
    }
    pub fn frame(self, seconds: f64) -> i64 {
        (seconds * self.fps()).round() as i64
    }
    /// Labels skipped each minute in drop-frame timecode, for the rates that have it.
    fn dropped(self) -> Option<i64> {
        (self.den == 1001 && self.nominal() % 30 == 0).then(|| self.nominal() / 15)
    }
    pub fn can_drop(self) -> bool {
        self.dropped().is_some()
    }

    /// The frame that a timecode label names, counted from 00:00:00:00.
    pub fn from_label(self, h: i64, m: i64, s: i64, f: i64, drop: bool) -> Result<i64, String> {
        let n = self.nominal();
        if m > 59 || s > 59 {
            return Err("Minutes and seconds in a timecode stop at 59".into());
        }
        if f >= n {
            return Err(format!("Frame {f} does not exist at {n} frames a second"));
        }
        let minutes = h * 60 + m;
        let count = (minutes * 60 + s) * n + f;
        if !drop {
            return Ok(count);
        }
        let skip = self.dropped().ok_or("This frame rate has no drop-frame timecode")?;
        if s == 0 && f < skip && m % 10 != 0 {
            return Err(format!("Drop-frame timecode skips {h:02}:{m:02}:00;{f:02}"));
        }
        Ok(count - skip * (minutes - minutes / 10))
    }

    pub fn label(self, frame: i64, drop: bool) -> String {
        let (n, mut f) = (self.nominal(), frame.max(0));
        let skip = self.dropped().filter(|_| drop);
        if let Some(d) = skip {
            let ten = 600 * n - 9 * d;
            let (tens, rest) = (f / ten, f % ten);
            f += 9 * d * tens + if rest >= 60 * n { d * ((rest - 60 * n) / (60 * n - d) + 1) } else { 0 };
        }
        let s = f / n;
        let wide = if n > 100 { 3 } else { 2 };
        let mark = if skip.is_some() { ';' } else { ':' };
        format!("{:02}:{:02}:{:02}{mark}{:0wide$}", s / 3600, s / 60 % 60, s % 60, f % n)
    }

    /// Time as a player shows it: 1:05 or 1:05.48.
    pub fn clock(self, frame: i64) -> String {
        let hundredths = (self.seconds(frame.max(0)) * 100.).round() as i64;
        let (s, part) = (hundredths / 100, hundredths % 100);
        let clock = if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) };
        if part == 0 { clock } else { format!("{clock}.{part:02}") }
    }
}

/// How to read a written time, and what it is measured against.
#[derive(Clone, Copy, Debug)]
pub struct Clock {
    pub rate: Rate,
    pub length: i64,
    /// The label of the first frame, as a frame count without and with drop-frame.
    pub start: (i64, i64),
    /// None: a semicolon means drop-frame and a colon does not.
    pub drop: Option<bool>,
}

/// One written time as a frame of the movie. It may lie outside the movie.
#[derive(Clone, Debug, PartialEq)]
pub struct Read {
    pub frame: i64,
    /// Said when the text could have meant something else.
    pub note: Option<String>,
}

/// Fields of a written time such as 1:02.5 or 00:01:20;12. None if it does not look like a time.
fn fields(text: &str) -> Option<(Vec<i64>, f64, bool)> {
    let text = text.strip_prefix(':').map_or(text.to_string(), |t| format!("0:{t}"));
    let drop = text.contains(';');
    let text = text.replace(';', ":");
    let (main, part) = match text.rsplit_once(['.', ',']) {
        Some((m, p)) if (1..=6).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit()) => (m.to_string(), format!("0.{p}").parse().ok()?),
        Some(_) => return None,
        None => (text, 0.),
    };
    let list: Vec<&str> = main.split(':').collect();
    if !(2..=4).contains(&list.len()) || list.iter().any(|p| p.is_empty() || p.len() > 3 || !p.bytes().all(|b| b.is_ascii_digit())) {
        return None;
    }
    // 16:9 and 4:3 are shapes. Seconds and frames always have two digits.
    if list[1..].iter().any(|p| p.len() < 2) || (list.len() < 4 && list[1..].iter().any(|p| p.len() > 2)) || (part > 0. && list.len() == 4) {
        return None;
    }
    Some((list.iter().map(|p| p.parse().unwrap()).collect(), part, drop))
}

pub fn looks_like_time(text: &str) -> bool {
    fields(text).is_some()
}

impl Clock {
    /// Read a written time. `Ok(None)` means that this is not a time at all.
    pub fn read(&self, text: &str) -> Result<Option<Read>, String> {
        let Some((n, part, semicolon)) = fields(text) else { return Ok(None) };
        let rate = self.rate;
        let frame = |frame| Ok(Some(Read { frame, note: None }));
        let elapsed = |h: i64, m: i64, s: i64| rate.frame((h * 3600 + m * 60 + s) as f64 + part);
        match n[..] {
            [m, s] if s < 60 => frame(elapsed(0, m, s)),
            [_, _] => Err(format!("{text} is not a time, because seconds stop at 59")),
            [a, b, c] if !semicolon => {
                // 01:20:10 is hours, minutes and seconds, unless only minutes, seconds and frames fit the movie.
                let hours = (b < 60 && c < 60).then(|| elapsed(a, b, c));
                if let Some(f) = hours.filter(|f| *f <= self.length) {
                    return frame(f);
                }
                let short = if part == 0. { rate.from_label(0, a, b, c, false).ok() } else { None };
                match (short.filter(|f| *f <= self.length && a < 60), hours) {
                    (Some(f), _) => Ok(Some(Read { frame: f, note: Some(format!("Read {text} as minutes, seconds and frames, because the movie is shorter than {a} hours")) })),
                    (None, Some(f)) => {
                        // A program that starts at one hour, written without frames.
                        let from_start = f - rate.frame(self.start.0 as f64 / rate.nominal() as f64);
                        frame(if self.start.0 > 0 && from_start >= 0 { from_start } else { f })
                    }
                    (None, None) => Err(format!("{text} is not a time that exists")),
                }
            }
            [a, b, c] => self.label(0, a, b, c, true, text),
            [h, m, s, f] => self.label(h, m, s, f, semicolon, text),
            _ => Ok(None),
        }
    }

    fn label(&self, h: i64, m: i64, s: i64, f: i64, semicolon: bool, text: &str) -> Result<Option<Read>, String> {
        let drop = self.drop.unwrap_or(semicolon);
        if drop && !self.rate.can_drop() {
            if self.drop.is_some() {
                return Err("This frame rate has no drop-frame timecode".into());
            }
            let frame = self.since_start(self.rate.from_label(h, m, s, f, false)?, false);
            return Ok(Some(Read { frame, note: Some(format!("Read {text} as normal timecode, because this frame rate has no drop-frame")) }));
        }
        Ok(Some(Read { frame: self.since_start(self.rate.from_label(h, m, s, f, drop)?, drop), note: None }))
    }

    /// Timecode counts from the movie's own start label. A lower number can only be time from the beginning.
    fn since_start(&self, count: i64, drop: bool) -> i64 {
        let start = self.first(drop);
        if count >= start { count - start } else { count }
    }

    pub fn show(&self, frame: i64) -> String {
        let drop = self.drop.unwrap_or(false) && self.rate.can_drop();
        self.rate.label(frame + self.first(drop), drop)
    }
    fn first(&self, drop: bool) -> i64 {
        if drop { self.start.1 } else { self.start.0 }
    }
}
