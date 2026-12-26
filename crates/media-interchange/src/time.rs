//! Exact time. Seconds are fractions, timeline positions are whole frames, and nothing here rounds without saying so.
use media_core::Result;
use std::{
    cmp::Ordering,
    ops::{Add, Div, Mul, Sub},
};

/// A fraction of whole numbers, used for seconds and for speeds. An impossible result (overflow or
/// division by zero) becomes BAD and stays BAD, and `ok` catches it before it reaches a timeline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Time {
    pub num: i128,
    pub den: i128,
}

const BAD: Time = Time { num: 0, den: 0 };

impl Time {
    pub const ZERO: Time = Time { num: 0, den: 1 };
    pub const ONE: Time = Time { num: 1, den: 1 };

    pub fn new(num: i128, den: i128) -> Time {
        if den == 0 || num == i128::MIN || den == i128::MIN {
            return BAD;
        }
        let (mut a, mut b) = (num.abs(), den.abs());
        while b != 0 {
            (a, b) = (b, a % b);
        }
        let sign = if den < 0 { -1 } else { 1 };
        Time { num: sign * num / a, den: sign * den / a }
    }

    fn checked(num: Option<i128>, den: Option<i128>) -> Time {
        num.zip(den).map_or(BAD, |(n, d)| Time::new(n, d))
    }

    /// The value, or an error if it is out of range for any real edit.
    pub fn ok(self) -> Result<Time> {
        let fits = self.den > 0 && self.den <= u32::MAX as i128 && self.num.abs() <= 10_000_000 * self.den;
        fits.then_some(self).ok_or_else(|| "This file holds a time that is out of range".into())
    }

    /// The value, or when only its fraction is too fine, the nearest hundredth of a frame. True means unchanged.
    pub fn fit(self, rate: Rate) -> Result<(Time, bool)> {
        self.ok().map(|t| (t, true)).or_else(|e| {
            let fine = Rate::new(rate.num.saturating_mul(100), rate.den);
            Ok((fine.time(fine.frames(self).map_err(|_| e)?.0).ok()?, false))
        })
    }

    /// A speed, or when only its fraction is too fine, the nearest millionth. A slow clip never becomes a freeze.
    pub fn fit_speed(self) -> Result<(Time, bool)> {
        self.ok().map(|t| (t, true)).or_else(|e| {
            let fine = self * Time::new(1_000_000, 1);
            let n = Rate::new(1, 1).frames(fine).map_err(|_| e)?.0;
            let n = if n == 0 { self.num.signum() as i64 } else { n };
            Ok((Time::new(n as i128, 1_000_000).ok()?, false))
        })
    }

    pub fn abs(self) -> Time {
        Time { num: self.num.abs(), den: self.den }
    }

    pub fn f64(self) -> f64 {
        self.num as f64 / self.den as f64
    }

    /// Plain decimal text such as "-12.5", exactly.
    pub fn decimal(text: &str) -> Option<Time> {
        let text = text.trim();
        let digits = text.trim_start_matches(['-', '+']);
        let (whole, part) = digits.split_once('.').unwrap_or((digits, ""));
        let good = |s: &str| s.len() <= 12 && s.bytes().all(|b| b.is_ascii_digit());
        if text.len() - digits.len() > 1 || whole.len() + part.len() == 0 || !good(whole) || !good(part) {
            return None;
        }
        let n: i128 = format!("{whole}{part}").parse().ok()?;
        Some(Time::new(if text.starts_with('-') { -n } else { n }, 10i128.pow(part.len() as u32)))
    }

    /// A percentage as a fraction. One cut to 3 or more decimals, such as 33.3333, is read as the small
    /// fraction it came from.
    pub fn percent(text: &str) -> Option<Time> {
        let exact = Time::decimal(text)? / Time::new(100, 1);
        let places = text.trim().split_once('.').map_or(0, |p| p.1.len() as u32);
        if places < 3 {
            return Some(exact);
        }
        let near = |d: i128| Time::new((exact * Time::new(d, 1)).f64().round() as i128, d);
        Some((1..=30).map(near).find(|t| (*t - exact).abs() <= Time::new(1, 200 * 10i128.pow(places))).unwrap_or(exact))
    }

    /// The simplest fraction for a decimal another app stored, and whether it is that number exactly.
    pub fn nearest(value: f64) -> Option<(Time, bool)> {
        if !value.is_finite() || value.abs() > 1e10 {
            return None;
        }
        let (mut x, mut a, mut b) = (value.abs(), (0i128, 1i128), (1i128, 0i128));
        loop {
            let n = x.floor();
            let c = (n as i128 * b.0 + a.0, n as i128 * b.1 + a.1);
            if c.1 > 100_000 {
                break;
            }
            (a, b) = (b, c);
            let near = (b.0 as f64 / b.1 as f64 - value.abs()).abs() <= 1e-10 * value.abs().max(1.);
            if near || x - n < 1e-12 {
                break;
            }
            x = 1. / (x - n);
        }
        let t = Time::new(if value < 0. { -b.0 } else { b.0 }, b.1);
        Some((t, (t.f64() - value).abs() <= 1e-9 * value.abs().max(1.)))
    }
}

impl Add for Time {
    type Output = Time;
    fn add(self, o: Time) -> Time {
        let num = self.num.checked_mul(o.den).zip(o.num.checked_mul(self.den)).and_then(|(a, b)| a.checked_add(b));
        Time::checked(num, self.den.checked_mul(o.den))
    }
}
impl Sub for Time {
    type Output = Time;
    fn sub(self, o: Time) -> Time {
        self + Time { num: -o.num, den: o.den }
    }
}
impl Mul for Time {
    type Output = Time;
    fn mul(self, o: Time) -> Time {
        Time::checked(self.num.checked_mul(o.num), self.den.checked_mul(o.den))
    }
}
impl Div for Time {
    type Output = Time;
    fn div(self, o: Time) -> Time {
        Time::checked(self.num.checked_mul(o.den), self.den.checked_mul(o.num))
    }
}
impl PartialOrd for Time {
    fn partial_cmp(&self, o: &Time) -> Option<Ordering> {
        let d = *self - *o;
        (d.den != 0).then(|| d.num.cmp(&0))
    }
}

/// Frames each second, as a fraction: 29.97 is 30000/1001.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rate {
    pub num: u32,
    pub den: u32,
}

impl Rate {
    pub fn new(num: u32, den: u32) -> Rate {
        let t = Time::new(num.max(1) as i128, den.max(1) as i128);
        Rate { num: t.num as u32, den: t.den as u32 }
    }

    /// A whole rate, or its NTSC version slowed by 1000/1001.
    pub fn ntsc(base: u32, ntsc: bool) -> Rate {
        if ntsc { Rate::new(base.saturating_mul(1000), 1001) } else { Rate::new(base, 1) }
    }

    /// Recognize a rate written as a decimal. Editors shorten 23.976 and 29.97 in several ways.
    pub fn from_f64(value: f64) -> Result<Rate> {
        if !(0.999..=400_000.).contains(&value) {
            return Err(format!("{value} is not a usable frame rate"));
        }
        for base in [24, 30, 48, 60, 90, 96, 120, 240] {
            let exact = base as f64 * 1000. / 1001.;
            if (value - exact).abs() <= 0.0051 {
                return Ok(Rate::ntsc(base, true));
            }
        }
        let t = if (value - value.round()).abs() < 1e-6 {
            Time::new(value.round() as i128, 1)
        } else {
            Time::new((value * 1000.).round() as i128, 1000)
        };
        Ok(Rate::new(t.num as u32, t.den as u32))
    }

    pub fn fps(self) -> Time {
        Time::new(self.num as i128, self.den as i128)
    }

    /// The whole number timecode counts to: 30 for 29.97.
    pub fn nominal(self) -> i64 {
        self.num.div_ceil(self.den) as i64
    }

    /// Sound is often timed in samples, at 44100 or 48000 a second, which are not frames.
    pub fn is_frames(self) -> bool {
        self.nominal() <= 1000
    }

    pub fn is_ntsc(self) -> bool {
        self.den == 1001
    }

    pub fn can_drop(self) -> bool {
        self.is_ntsc() && self.nominal() % 30 == 0
    }

    pub fn time(self, frames: i64) -> Time {
        Time::new(frames as i128, 1) / self.fps()
    }

    /// The nearest whole frame, and whether the time fell exactly on it.
    pub fn frames(self, time: Time) -> Result<(i64, bool)> {
        let x = time * self.fps();
        if x.den == 0 || x.num.abs() / x.den > 1 << 42 {
            return Err("This file holds a time that is out of range".into());
        }
        let twice = x.num * 2 + x.den;
        Ok((twice.div_euclid(x.den * 2) as i64, x.den == 1))
    }

    pub fn label(self) -> String {
        let text = format!("{:.3}", self.num as f64 / self.den as f64);
        let text = text.trim_end_matches('0').trim_end_matches('.');
        format!("{text} fps")
    }

    /// SMPTE timecode, wrapping at 24 hours.
    pub fn timecode(self, frame: i64, drop: bool) -> String {
        let n = self.nominal();
        let drop = drop && self.can_drop();
        let mut f = frame.rem_euclid(self.day(drop));
        if drop {
            // Labels, not frames, are skipped: 2 (or 4) at each minute except every tenth.
            let skip = n / 15;
            let (ten, minute) = (600 * n - 9 * skip, 60 * n - skip);
            let (tens, rest) = (f / ten, f % ten);
            f += tens * 9 * skip + if rest < 60 * n { 0 } else { ((rest - 60 * n) / minute + 1) * skip };
        }
        let mark = if drop { ';' } else { ':' };
        let (s, f) = (f / n, f % n);
        format!("{:02}:{:02}:{:02}{mark}{f:02}", s / 3600, s / 60 % 60, s % 60)
    }

    pub fn day(self, drop: bool) -> i64 {
        let n = self.nominal();
        86400 * n - if drop && self.can_drop() { 1296 * n / 15 } else { 0 }
    }

    /// The frame a timecode names. Labels that drop-frame skips are refused, not guessed.
    pub fn parse(self, text: &str, drop: bool) -> Result<i64> {
        let bad = || format!("\"{}\" is not a timecode at {}", text.chars().take(40).collect::<String>(), self.label());
        let mut part = [0i64; 4];
        let mut count = 0;
        for p in text.trim().split([':', ';', '.', ',']) {
            if count == 4 || p.is_empty() || p.len() > 3 || !p.bytes().all(|b| b.is_ascii_digit()) {
                return Err(bad());
            }
            part[count] = p.parse().map_err(|_| bad())?;
            count += 1;
        }
        let ([h, m, s, f], n) = (part, self.nominal());
        if count != 4 || h > 23 || m > 59 || s > 59 || f >= n {
            return Err(bad());
        }
        let total = ((h * 60 + m) * 60 + s) * n + f;
        if !(drop && self.can_drop()) {
            return Ok(total);
        }
        let skip = n / 15;
        if m % 10 != 0 && s == 0 && f < skip {
            return Err(format!("{text} does not exist in drop-frame timecode"));
        }
        let minutes = h * 60 + m;
        Ok(total - skip * (minutes - minutes / 10))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drop_frame_matches_the_published_counts() {
        let (r30, r60) = (Rate::ntsc(30, true), Rate::ntsc(60, true));
        for (rate, text, frame) in [
            (r30, "00:00:59;29", 1799),
            (r30, "00:01:00;02", 1800),
            (r30, "00:10:00;00", 17982),
            (r30, "01:00:00;00", 107892),
            (r60, "00:01:00;04", 3600),
            (r60, "00:10:00;00", 35964),
            (r60, "01:00:00;00", 215784),
        ] {
            assert_eq!(rate.parse(text, true).unwrap(), frame, "{text}");
            assert_eq!(rate.timecode(frame, true), text);
        }
        assert!(r30.parse("00:01:00;01", true).is_err());
        assert!(r60.parse("00:01:00;03", true).is_err());
        assert!(r30.parse("00:01:00:01", false).is_ok());
        assert_eq!(r30.timecode(1800, false), "00:01:00:00");
    }

    #[test]
    fn every_frame_of_a_day_has_one_label() {
        for rate in [Rate::ntsc(30, true), Rate::ntsc(60, true)] {
            for f in 0..rate.day(true) {
                assert_eq!(rate.parse(&rate.timecode(f, true), true).unwrap(), f);
            }
            assert_eq!(rate.timecode(rate.day(true), true), "00:00:00;00");
        }
    }

    #[test]
    fn rates_and_fractions_are_exact() {
        for v in [23.976, 23.98, 24000. / 1001.] {
            assert_eq!(Rate::from_f64(v).unwrap(), Rate::ntsc(24, true));
        }
        assert_eq!(Rate::from_f64(29.97).unwrap(), Rate::new(30000, 1001));
        assert_eq!(Rate::from_f64(24.).unwrap(), Rate::new(24, 1));
        assert!(Rate::from_f64(f64::NAN).is_err() && Rate::from_f64(0.).is_err());
        assert_eq!(Time::nearest(1. / 3.).unwrap(), (Time::new(1, 3), true));
        assert_eq!(Time::nearest(-1.5).unwrap(), (Time::new(-3, 2), true));
        assert_eq!(Time::nearest(1.001).unwrap(), (Time::new(1001, 1000), true));
        let hour = Rate::ntsc(30, true).time(107892);
        assert_eq!(Rate::ntsc(30, true).frames(hour).unwrap(), (107892, true));
        assert_eq!(Time::percent("33.3333"), Some(Time::new(1, 3)));
        assert_eq!(Time::percent("66.667"), Some(Time::new(2, 3)));
        for (text, exact) in [("50", (1, 2)), ("99.9", (999, 1000)), ("33.33", (3333, 10000)), ("47.1234", (471234, 1000000)), ("100.0000", (1, 1))] {
            assert_eq!(Time::percent(text), Some(Time::new(exact.0, exact.1)), "{text}");
        }
        let fine = Time::new(103 * 1001 * 471234, 30000 * 1000000);
        assert!(fine.ok().is_err());
        let (near, same) = fine.fit(Rate::ntsc(30, true)).unwrap();
        assert!(!same && (near - fine).abs() <= Rate::ntsc(30, true).time(1) / Time::new(200, 1));
        assert_eq!(Time::new(-4712345678, 10_000_000_000).fit_speed().unwrap(), (Time::new(-471235, 1_000_000), false));
        assert_eq!(Time::new(1, 1 << 40).fit_speed().unwrap().0, Time::new(1, 1_000_000));
        assert!(BAD.fit_speed().is_err() && Time::new(1 << 60, 1).fit_speed().is_err());
        assert!(Time::new(1 << 60, 1).fit(Rate::new(25, 1)).is_err() && BAD.fit(Rate::new(25, 1)).is_err());
        let big = Time::new(i64::MAX as i128, 7);
        assert!((big * big * big).ok().is_err());
        assert!((Time::ONE / Time::ZERO).ok().is_err());
    }
}
