//! Exact frame rates and SMPTE timecode, with drop-frame.
use crate::Result;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Rate {
    pub num: u64,
    pub den: u64,
}

/// Rates that players and editing programs know.
const STANDARD: [Rate; 14] = {
    const fn r(num: u64, den: u64) -> Rate {
        Rate { num, den }
    }
    [r(24000, 1001), r(24, 1), r(25, 1), r(30000, 1001), r(30, 1), r(48000, 1001), r(48, 1), r(50, 1), r(60000, 1001), r(60, 1), r(100, 1),
        r(120000, 1001), r(120, 1), r(240, 1)]
};

impl Rate {
    pub fn parse(text: &str) -> Option<Rate> {
        let (num, den) = match text.split_once('/') {
            Some((n, d)) => (n.trim().parse().ok()?, d.trim().parse().ok()?),
            None => {
                let v: f64 = text.trim().parse().ok()?;
                let near = |r: f64| (v - r).abs() < 0.006;
                // 23.976, 29.97, 47.952 and 59.94 are short for exact fractions.
                match [24u64, 30, 48, 60, 120].into_iter().find(|n| near(*n as f64 * 1000. / 1001.) && !near(*n as f64)) {
                    Some(n) => (n * 1000, 1001),
                    None if v.fract() == 0. && v > 0. => (v as u64, 1),
                    None => ((v * 1000.).round() as u64, 1000),
                }
            }
        };
        let (mut a, mut b): (u64, u64) = (num, den);
        while b > 0 {
            (a, b) = (b, a % b);
        }
        // In lowest terms, so that equal rates compare equal.
        let rate = Rate { num: num / a.max(1), den: den / a.max(1) };
        (num > 0 && den > 0 && (1. ..=240.).contains(&rate.value())).then_some(rate)
    }
    /// The same standard rate, or else the next one up, so that no picture has to be dropped.
    pub fn standard(self) -> Rate {
        let near = |r: &&Rate| (r.value() / self.value() - 1.).abs() < 0.0004;
        *STANDARD.iter().find(near).or(STANDARD.iter().find(|r| r.value() > self.value())).unwrap_or(&STANDARD[13])
    }
    pub fn value(self) -> f64 {
        self.num as f64 / self.den as f64
    }
    pub fn text(self) -> String {
        format!("{}/{}", self.num, self.den)
    }
    /// Whole frames counted in each timecode second.
    pub fn nominal(self) -> u64 {
        (self.value().round() as u64).max(1)
    }
    /// Sound samples that belong to this many frames.
    pub fn samples(self, frames: u64, hz: u64) -> u64 {
        ((frames as u128 * hz as u128 * self.den as u128 * 2 + self.num as u128) / (self.num as u128 * 2)) as u64
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Timecode {
    /// Frames since 00:00:00:00.
    pub frame: u64,
    pub drop: bool,
    pub rate: Rate,
}

impl Timecode {
    pub fn parse(text: &str, rate: Rate) -> Result<Timecode> {
        let wrong = || format!("Write the timecode as 01:00:00:00, with frames below {}", rate.nominal());
        let parts: Vec<u64> = text.split([':', ';', '.']).map(|p| p.trim().parse().ok()).collect::<Option<_>>().ok_or_else(wrong)?;
        let [h, m, s, f] = parts[..] else { return Err(wrong()) };
        let (n, drop) = (rate.nominal(), text.contains([';', '.']));
        if h > 23 || m > 59 || s > 59 || f >= n {
            return Err(wrong());
        }
        if drop && !(rate.den == 1001 && n % 30 == 0) {
            return Err("Drop-frame timecode only fits 29.97 and 59.94 frames a second".into());
        }
        let skip = if drop { n / 15 } else { 0 };
        if skip > 0 && s == 0 && f < skip && m % 10 != 0 {
            return Err(format!("{text} does not exist in drop-frame timecode"));
        }
        let minutes = h * 60 + m;
        Ok(Timecode { frame: (minutes * 60 + s) * n + f - skip * (minutes - minutes / 10), drop, rate })
    }

    pub fn add(self, frames: u64) -> Timecode {
        Timecode { frame: self.frame + frames, ..self }
    }

    /// The same time on the clock when frames are counted at another rate.
    pub fn at_rate(self, rate: Rate) -> Result<Timecode> {
        let [h, m, s, f] = self.fields();
        let mark = if self.drop && rate.den == 1001 && rate.nominal().is_multiple_of(30) { ';' } else { ':' };
        Timecode::parse(&format!("{h}:{m}:{s}{mark}{}", f * rate.nominal() / self.rate.nominal()), rate)
    }

    pub fn fields(self) -> [u64; 4] {
        let n = self.rate.nominal();
        let mut f = self.frame;
        if self.drop {
            let (skip, minute) = (n / 15, n * 60 - n / 15);
            let ten = minute * 10 + skip;
            let (tens, rest) = (f / ten, f % ten);
            f += skip * 9 * tens;
            if rest >= n * 60 {
                f += skip * ((rest - n * 60) / minute + 1);
            }
        }
        [f / (n * 3600) % 24, f / (n * 60) % 60, f / n % 60, f % n]
    }

    /// Packed as SMPTE 12M. Above 30 frames a second it counts pairs, with a bit for the second of each.
    pub fn packed(self) -> u32 {
        let [h, m, s, mut f] = self.fields();
        let mut second = 0;
        if self.rate.nominal() > 30 {
            second = (f % 2) << 15;
            f /= 2;
        }
        let two = |v: u64| ((v / 10) << 4) | (v % 10);
        ((two(h) << 24) | (two(m) << 16) | (two(s) << 8) | two(f) | second | ((self.drop as u64) << 6)) as u32
    }
}

impl std::fmt::Display for Timecode {
    fn fmt(&self, out: &mut std::fmt::Formatter) -> std::fmt::Result {
        let [h, m, s, f] = self.fields();
        write!(out, "{h:02}:{m:02}:{s:02}{}{f:02}", if self.drop { ';' } else { ':' })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drop_frame_counts_real_time() {
        let rate = Rate::parse("29.97").unwrap();
        assert_eq!(rate, Rate { num: 30000, den: 1001 });
        let at = |t: &str| Timecode::parse(t, rate).unwrap();
        // Published values: ten minutes is 17,982 frames and an hour 107,892.
        assert_eq!(at("00:10:00;00").frame, 17982);
        assert_eq!(at("01:00:00;00").frame, 107892);
        assert_eq!(at("00:00:59;29").add(1).to_string(), "00:01:00;02");
        assert_eq!(at("00:09:59;29").add(1).to_string(), "00:10:00;00");
        assert!(Timecode::parse("00:01:00;01", rate).is_err());
        for frame in 0..40000 {
            let t = Timecode { frame, drop: true, rate };
            assert_eq!(at(&t.to_string()).frame, frame);
        }
        let fast = Rate::parse("60000/1001").unwrap();
        assert_eq!(Timecode::parse("00:00:59;59", fast).unwrap().add(1).to_string(), "00:01:00;04");
        assert!(Timecode::parse("00:00:00;00", Rate::parse("25").unwrap()).is_err());
        assert_eq!(Rate::parse("23.976"), Some(Rate { num: 24000, den: 1001 }));
        assert_eq!(Rate::parse("24"), Some(Rate { num: 24, den: 1 }));
        assert_eq!(Rate::parse("24000/1001").unwrap().samples(24, 48000), 48048);
    }

    #[test]
    fn rates_and_clock_times_carry_over() {
        let rate = |t: &str| Rate::parse(t).unwrap();
        for (a, b) in [("12.5", "25/2"), ("50/2", "25"), ("47.952", "48000/1001"), ("30000/1000", "30"), ("60000/2002", "29.97")] {
            assert_eq!(rate(a), rate(b));
        }
        assert!(Rate::parse("0/0").is_none() && Rate::parse("0").is_none() && Rate::parse("5/0").is_none());
        for (a, b) in [("1318000/39973", "48000/1001"), ("29.98", "30000/1001"), ("30.001", "30"), ("23.98", "24000/1001"), ("48.5", "50"), ("200", "240")] {
            assert_eq!(rate(a).standard(), rate(b), "{a}");
        }
        let moved = |t: &str, from: &str, to: &str| Timecode::parse(t, rate(from)).unwrap().at_rate(rate(to)).unwrap().to_string();
        assert_eq!(moved("10:00:00:28", "30", "25"), "10:00:00:23");
        assert_eq!(moved("10:00:00:10", "25", "50"), "10:00:00:20");
        assert_eq!(moved("00:01:00;02", "29.97", "59.94"), "00:01:00;04");
        assert_eq!(moved("00:01:00;05", "59.94", "29.97"), "00:01:00;02");
        assert_eq!(moved("00:01:00;29", "29.97", "24"), "00:01:00:23");
    }
}
