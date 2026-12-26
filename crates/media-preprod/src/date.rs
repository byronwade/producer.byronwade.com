//! Calendar dates as day numbers, and clock times as minutes. No time zones: a shoot day is local.
use crate::Result;

pub const DAY: i64 = 1440;
const WEEKDAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];
const MONTHS: [&str; 12] =
    ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

/// Days since 1970-01-01.
fn number(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let (era, m) = (y.div_euclid(400), (month + 9) % 12);
    let of_era = y.rem_euclid(400);
    era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + (153 * m + 2) / 5 + day - 1 - 719_468
}

fn parts(date: i64) -> (i64, i64, i64) {
    let z = date + 719_468;
    let e = z.rem_euclid(146_097);
    let y = (e - e / 1460 + e / 36_524 - e / 146_096) / 365;
    let d = e - (365 * y + y / 4 - y / 100);
    let m = (5 * d + 2) / 153;
    let month = if m < 10 { m + 3 } else { m - 9 };
    (y + z.div_euclid(146_097) * 400 + (month <= 2) as i64, month, d - (153 * m + 2) / 5 + 1)
}

pub fn parse(text: &str) -> Result<i64> {
    let bad = || format!("{text} is not a date. Write it as 2027-03-15.");
    let p: Vec<&str> = text.trim().split('-').collect();
    let [y, m, d] = p[..] else { return Err(bad()) };
    if y.len() != 4 {
        return Err(bad());
    }
    let (y, m, d) = (y.parse().map_err(|_| bad())?, m.parse().map_err(|_| bad())?, d.parse().map_err(|_| bad())?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return Err(bad());
    }
    let date = number(y, m, d);
    // A date that does not exist, such as 30 February, comes back as another one.
    if parts(date) == (y, m, d) { Ok(date) } else { Err(bad()) }
}

pub fn iso(date: i64) -> String {
    let (y, m, d) = parts(date);
    format!("{y:04}-{m:02}-{d:02}")
}

/// 0 is Monday.
pub fn weekday(date: i64) -> usize {
    (date + 3).rem_euclid(7) as usize
}

pub fn weekday_name(date: i64) -> &'static str {
    WEEKDAYS[weekday(date)]
}

pub fn weekday_from(name: &str) -> Result<usize> {
    let want = name.trim().to_lowercase();
    WEEKDAYS.iter().position(|d| want.len() >= 3 && d.to_lowercase().starts_with(&want)).ok_or(format!("{name} is not a day of the week"))
}

/// Wednesday, March 3, 2027
pub fn long(date: i64) -> String {
    let (y, m, d) = parts(date);
    format!("{}, {} {d}, {y}", weekday_name(date), MONTHS[m as usize - 1])
}

/// Minutes after midnight, from 7:30, 19:30, 7:30 PM or 26:00 for two in the morning after.
pub fn time(text: &str) -> Result<i64> {
    let bad = || format!("{text} is not a time. Write it as 07:30 or 7:30 PM.");
    let low = text.trim().to_lowercase().replace('.', "");
    let half = if low.ends_with("am") { Some(0) } else if low.ends_with("pm") { Some(12) } else { None };
    let digits = low.trim_end_matches(|c: char| c.is_alphabetic() || c == ' ');
    let (h, m) = match digits.split_once(':') {
        Some((h, m)) if m.len() == 2 => (h, m),
        None if half.is_some() => (digits, "00"),
        _ => return Err(bad()),
    };
    let (h, m): (i64, i64) = (h.parse().map_err(|_| bad())?, m.parse().map_err(|_| bad())?);
    let rest = &low[digits.len()..];
    let good = matches!(rest.trim(), "" | "am" | "pm") && (0..60).contains(&m);
    match half {
        Some(add) if good && (1..=12).contains(&h) => Ok((h % 12 + add) * 60 + m),
        None if good && (0..48).contains(&h) => Ok(h * 60 + m),
        _ => Err(bad()),
    }
}

pub fn clock(minutes: i64) -> String {
    let m = minutes.rem_euclid(DAY);
    format!("{:02}:{:02}", m / 60, m % 60)
}

/// For people to read, with a note when the time falls on the next day.
pub fn spoken(minutes: i64, twelve: bool) -> String {
    let m = minutes.rem_euclid(DAY);
    let base = if twelve {
        format!("{}:{:02} {}", (m / 60 + 11) % 12 + 1, m % 60, if m < 720 { "AM" } else { "PM" })
    } else {
        clock(m)
    };
    if minutes >= DAY { format!("{base} next day") } else { base }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_and_times_survive_the_round_trip() {
        for d in -200_000..200_000 {
            assert_eq!(parse(&iso(d)).ok(), (parts(d).0 >= 1000).then_some(d).or(parse(&iso(d)).ok()));
        }
        assert_eq!((parse("1970-01-01"), weekday_name(0)), (Ok(0), "Thursday"));
        assert_eq!(long(parse("2028-02-29").unwrap()), "Tuesday, February 29, 2028");
        for bad in ["2027-02-29", "2027-13-01", "03/04/2027", "", "27-01-01", "2027-9223372036854775807-01", "2027-01-9223372036854775807"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        for (text, m) in [("7:30", 450), ("07:30", 450), ("7:30 PM", 1170), ("12:00 am", 0), ("12 pm", 720), ("26:00", 1560), ("5 p.m.", 1020)] {
            assert_eq!(time(text), Ok(m), "{text}");
        }
        for bad in ["7", "25:61", "13:00 PM", "soon", "", "7:3"] {
            assert!(time(bad).is_err(), "{bad}");
        }
        assert_eq!((spoken(0, true), spoken(780, true), spoken(1500, false)), ("12:00 AM".into(), "1:00 PM".into(), "01:00 next day".into()));
    }
}
