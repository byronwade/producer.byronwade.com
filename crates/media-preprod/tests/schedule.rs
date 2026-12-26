mod common;
use common::*;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Every broken rule, worked out from the finished schedule and the settings alone.
/// Written separately from the program: it knows only the default rules in the documentation.
fn broken(config: &Value, r: &Value) -> BTreeSet<(String, String)> {
    let mut out = BTreeSet::new();
    let mut last_wrap: Option<i64> = None;
    let mut person_wrap: HashMap<String, i64> = HashMap::new();
    let away = |group: &str, name: &str, date: &str| {
        let v = &config[group][name];
        let has = |k: &str| v[k].as_array().map(|l| l.iter().any(|d| if d.is_object() { (d["from"].as_str().unwrap()..=d["to"].as_str().unwrap()).contains(&date) } else { d == date }));
        has("available") == Some(false) || has("unavailable") == Some(true)
    };
    for day in r["days"].as_array().unwrap() {
        let date = day["date"].as_str().unwrap();
        let n = days_since_2000(date) * 1440;
        let scenes = day["scenes"].as_array().unwrap();
        for s in scenes {
            let id = s["scene"].as_str().unwrap();
            for c in s["cast"].as_array().unwrap() {
                if away("people", c.as_str().unwrap(), date) {
                    out.insert(("person_away".into(), id.into()));
                }
            }
            if away("sets", s["set"].as_str().unwrap(), date) || away("locations", s["location"].as_str().unwrap(), date) {
                out.insert(("place_closed".into(), id.into()));
            }
            let (from, len) = (s["start_minute"].as_i64().unwrap(), s["minutes"].as_i64().unwrap());
            let bad = match s["light"].as_str().unwrap() {
                "day" => from < 420 || from + len > 1080,
                "night" => !(from >= 1140 && from + len <= 1770 || from + len <= 330),
                _ => false,
            };
            if bad {
                out.insert(("light".into(), id.into()));
            }
        }
        // Minute by minute: who and what is busy, rather than comparing neighbors in a list.
        let name = |s: &Value| s["scene"].as_str().unwrap().to_string();
        let time = |s: &Value| (s["start_minute"].as_i64().unwrap(), s["start_minute"].as_i64().unwrap() + s["minutes"].as_i64().unwrap());
        for (i, a) in scenes.iter().enumerate() {
            for b in &scenes[i + 1..] {
                if (time(a).0..time(a).1).any(|m| (time(b).0..time(b).1).contains(&m)) {
                    out.insert(("overlap".into(), format!("{}+{}", name(a), name(b))));
                }
            }
        }
        let busy = |m: i64| scenes.iter().any(|s| (time(s).0..time(s).1).contains(&m));
        let (open, shut) = (time(&scenes[0]).0, scenes.iter().map(|s| time(s).1).max().unwrap());
        let (mut fed, mut quiet) = (open, 0);
        for m in open..shut {
            if busy(m) {
                if quiet > 0 {
                    let before = scenes.iter().find(|s| time(s).1 == m - quiet).unwrap();
                    let after = scenes.iter().find(|s| time(s).0 == m).unwrap();
                    let need = if before["location"] != after["location"] { 45 } else if before["set"] != after["set"] { 15 } else { 0 };
                    if quiet < need {
                        out.insert(("no_time_to_move".into(), format!("{}+{}", name(before), name(after))));
                    }
                    if quiet >= need + 60 {
                        fed = m - quiet + 60;
                    }
                }
                quiet = 0;
            } else {
                quiet += 1;
            }
            // More than six hours after the last meal, a scene ends.
            for s in scenes.iter().filter(|s| time(s).1 == m + 1) {
                if m + 1 - fed > 360 {
                    out.insert(("no_meal".into(), name(s)));
                    fed = m + 1;
                }
            }
        }
        // Back-to-back scenes leave no quiet minute, yet a change of set still needs time.
        for a in scenes {
            for b in scenes.iter().filter(|b| time(b).0 == time(a).1 && b["set"] != a["set"]) {
                if !scenes.iter().any(|s| time(s).0 < time(b).0 && time(s).1 > time(a).1) {
                    out.insert(("no_time_to_move".into(), format!("{}+{}", name(a), name(b))));
                }
            }
        }
        for s in scenes {
            let shut = |group: &str, who: &Value| {
                let h = &config[group][who.as_str().unwrap()]["hours"];
                let at = |k: &str| h[k].as_str().map(|t| t[..2].parse::<i64>().unwrap() * 60 + t[3..].parse::<i64>().unwrap());
                at("from").zip(at("to")).is_some_and(|(from, to)| time(s).0 < from || time(s).1 > to)
            };
            if s["cast"].as_array().unwrap().iter().any(|c| shut("people", c)) {
                out.insert(("person_hours".into(), name(s)));
            }
            if shut("sets", &s["set"]) || shut("locations", &s["location"]) {
                out.insert(("place_hours".into(), name(s)));
            }
            for c in s["cast"].as_array().unwrap().iter().filter_map(Value::as_str) {
                let first = scenes.iter().filter(|x| x["cast"].as_array().unwrap().iter().any(|y| y == c)).min_by_key(|x| time(x).0).unwrap();
                let rest = config["people"][c]["rest_hours"].as_i64().unwrap_or(0) * 60;
                if name(first) == name(s) && person_wrap.get(c).is_some_and(|w| n + time(s).0 - 30 - w < rest) {
                    out.insert(("short_rest".into(), name(s)));
                }
            }
        }
        for s in scenes {
            for c in s["cast"].as_array().unwrap().iter().filter_map(Value::as_str) {
                let e = person_wrap.entry(c.to_string()).or_insert(0);
                *e = (*e).max(n + time(s).1);
            }
        }
        let (call, wrap) = (scenes[0]["start_minute"].as_i64().unwrap() - 30, scenes.iter().map(|s| s["start_minute"].as_i64().unwrap() + s["minutes"].as_i64().unwrap()).max().unwrap());
        if wrap - call > 720 {
            out.insert(("long_day".into(), scenes[0]["scene"].as_str().unwrap().into()));
        }
        if last_wrap.is_some_and(|w| n + call - w < 660) {
            out.insert(("short_rest".into(), scenes[0]["scene"].as_str().unwrap().into()));
        }
        last_wrap = Some(n + wrap);
    }
    out
}

fn days_since_2000(date: &str) -> i64 {
    let p: Vec<i64> = date.split('-').map(|x| x.parse().unwrap()).collect();
    let leap = |y: i64| y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let months = [31, 28 + leap(p[0]) as i64, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    (2000..p[0]).map(|y| 365 + leap(y) as i64).sum::<i64>() + months[..p[1] as usize - 1].iter().sum::<i64>() + p[2]
}

fn listed(r: &Value) -> BTreeSet<(String, String)> {
    r["conflicts"].as_array().unwrap().iter().map(|c| {
        let scenes: Vec<&str> = c["scenes"].as_array().unwrap().iter().map(|s| s.as_str().unwrap()).collect();
        let pair = ["overlap", "no_time_to_move"].contains(&c["kind"].as_str().unwrap());
        (c["kind"].as_str().unwrap().into(), if pair { scenes.join("+") } else { scenes[0].into() })
    }).collect()
}

fn places(r: &Value) -> HashMap<String, (String, String)> {
    r["days"].as_array().unwrap().iter().flat_map(|d| d["scenes"].as_array().unwrap().iter().map(move |s| (s["scene"].as_str().unwrap().into(), (d["date"].as_str().unwrap().into(), s["start"].as_str().unwrap().into())))).collect()
}

#[test]
fn respects_availability_and_keeps_locked_times() {
    let d = tempfile::tempdir().unwrap();
    let config = json!({"start": "2027-03-01", "end": "2027-03-12", "scenes": [
        {"number": 1, "set": "Harbor", "light": "day", "minutes": 120, "cast": ["Ann", "Ben"]},
        {"number": 2, "set": "House - Kitchen", "light": "any", "minutes": 180, "cast": ["Ann"]},
        {"number": 3, "set": "House - Hall", "light": "any", "minutes": 90, "cast": ["Ben"]},
        {"number": 4, "set": "Harbor", "light": "night", "minutes": 150, "cast": ["ANN"]},
        {"number": 5, "set": "Cafe", "light": "day", "minutes": 100, "cast": ["Cat"], "lock": {"date": "2027-03-04", "start": "10:30"}},
        {"number": 6, "set": "House - Kitchen", "light": "any", "minutes": 60, "cast": ["Cat", "Ann"]}],
        "people": {"Ann": {"unavailable": ["2027-03-01", {"from": "2027-03-08", "to": "2027-03-12"}]}, "Cat": {"available": ["2027-03-03", "2027-03-04"]}},
        "sets": {"Cafe": {"unavailable": ["2027-03-01"]}}});
    let r = job("schedule", &d.path().join("a"), config.clone());
    println!("{}", serde_json::to_string_pretty(&r["days"]).unwrap().lines().filter(|l| ["\"date\"", "\"scene\"", "\"start\""].iter().any(|k| l.contains(k))).collect::<String>());
    assert_eq!((&r["conflicts"], &r["unscheduled"], broken(&config, &r)), (&json!([]), &json!([]), BTreeSet::new()));
    assert_eq!(places(&r)["5"], ("2027-03-04".into(), "10:30".into()));
    assert_eq!(places(&r).len(), 6);
    // The same settings always give the same schedule.
    assert_eq!(job("schedule", &d.path().join("b"), config), r);
}

/// Locks that break rules stay exactly where they are, and each problem is listed.
#[test]
fn bad_locks_stay_and_are_listed() {
    let d = tempfile::tempdir().unwrap();
    let lock = |date: &str, start: &str| json!({"date": date, "start": start});
    let config = json!({"start": "2027-03-01", "end": "2027-03-05", "scenes": [
        {"number": "1", "set": "Pier", "light": "night", "minutes": 240, "cast": ["Ann"], "lock": lock("2027-03-01", "22:30")},
        {"number": "2", "set": "Pier", "light": "day", "minutes": 60, "cast": ["Ann"], "lock": lock("2027-03-02", "09:00")},
        {"number": "3", "set": "Barn", "light": "day", "minutes": 60, "cast": ["Ben"], "lock": lock("2027-03-02", "10:10")},
        {"number": "4", "set": "Barn", "light": "day", "minutes": 60, "cast": [], "lock": lock("2027-03-02", "11:00")},
        {"number": "5", "set": "Hill", "light": "day", "minutes": 60, "cast": [], "lock": lock("2027-03-06", "20:00")}],
        "people": {"Ben": {"unavailable": ["2027-03-02"]}}, "sets": {"Barn": {"unavailable": ["2027-03-02"]}}});
    let r = job("schedule", &d.path().join("a"), config.clone());
    for c in r["conflicts"].as_array().unwrap() {
        println!("{}: {}", c["kind"].as_str().unwrap(), c["message"].as_str().unwrap());
    }
    let mut found = listed(&r);
    assert!(found.remove(&("day_off".into(), "5".into())), "Saturday");
    assert_eq!(found, broken(&config, &r));
    assert_eq!(found.iter().map(|f| f.0.as_str()).collect::<BTreeSet<_>>(), BTreeSet::from(["light", "no_time_to_move", "overlap", "person_away", "place_closed", "short_rest"]));
    assert_eq!(places(&r)["1"], ("2027-03-01".into(), "22:30".into()));
    assert_eq!(places(&r)["3"], ("2027-03-02".into(), "10:10".into()));
}

/// A scene that cannot be shot is left out by name with its reasons. It never breaks a rule quietly.
#[test]
fn impossible_scenes_are_reported() {
    let d = tempfile::tempdir().unwrap();
    let config = json!({"start": "2027-03-01", "end": "2027-03-03", "scenes": [
        {"number": 1, "set": "Lab", "minutes": 60, "cast": ["Ann", "Ben"]},
        {"number": 2, "set": "Lab", "minutes": 800, "cast": []},
        {"number": 3, "set": "Lab", "minutes": 60, "cast": ["Ann"]}],
        "people": {"Ann": {"available": ["2027-03-01"]}, "Ben": {"available": ["2027-03-02", "2027-03-03"]}}});
    let r = job("schedule", &d.path().join("a"), config.clone());
    println!("{}", r["unscheduled"]);
    let out = r["unscheduled"].as_array().unwrap();
    assert_eq!(out.iter().map(|s| s["scene"].as_str().unwrap()).collect::<Vec<_>>(), ["1", "2"]);
    assert!(out[0]["reasons"][0].as_str().unwrap().contains("Ann is not available on 2 of 3 dates"));
    assert!(out[1]["reasons"][0].as_str().unwrap().contains("the day would run too long"));
    assert!(broken(&config, &r).is_empty());
}

/// Fewest moves compared with every possible way to share the scenes between days.
#[test]
fn moves_match_an_exhaustive_search() {
    let d = tempfile::tempdir().unwrap();
    let dates = ["2027-03-01", "2027-03-02", "2027-03-03"];
    let mut better = 0;
    for case in 0..12u64 {
        let mut seed = case * 7919 + 13;
        let mut roll = |n: u64| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) % n
        };
        let scenes: Vec<(u64, i64, u64)> = (0..7).map(|_| (roll(4), 60 + 30 * roll(5) as i64, roll(3))).collect();
        let off: Vec<usize> = (0..3).map(|_| roll(3) as usize).collect();
        let config = json!({"start": dates[0], "end": dates[2],
            "scenes": scenes.iter().enumerate().map(|(i, (l, m, c))| json!({"number": i, "set": format!("Place {l}"), "light": "any", "minutes": m, "cast": [format!("P{c}")]})).collect::<Vec<_>>(),
            "people": (0..3).map(|p| (format!("P{p}"), json!({"unavailable": [dates[off[p]]]}))).collect::<serde_json::Map<_, _>>()});
        // Every assignment that fits, then the fewest location changes through the three days.
        let mut best: Option<i64> = None;
        for code in 0..3usize.pow(7) {
            let day = |i: usize| code / 3usize.pow(i as u32) % 3;
            if (0..7).any(|i| off[scenes[i].2 as usize] == day(i)) {
                continue;
            }
            // States: the last location so far, with the moves it took.
            let mut states: BTreeMap<u64, i64> = BTreeMap::from([(99, 0)]);
            let mut fits = true;
            for t in 0..3 {
                let today: Vec<_> = (0..7).filter(|i| day(*i) == t).collect();
                let locations: BTreeSet<u64> = today.iter().map(|i| scenes[*i].0).collect();
                let k = locations.len() as i64;
                let work: i64 = today.iter().map(|i| scenes[*i].1).sum::<i64>() + 45 * (k - 1).max(0);
                if work + if work > 360 { 60 } else { 0 } > 690 {
                    fits = false;
                    break;
                }
                if k == 0 {
                    continue;
                }
                let mut next = BTreeMap::new();
                for (from, moves) in &states {
                    for first in &locations {
                        for last in &locations {
                            if k == 1 || first != last {
                                let total = moves + k - 1 + (*from != 99 && from != first) as i64;
                                let e = next.entry(*last).or_insert(total);
                                *e = total.min(*e);
                            }
                        }
                    }
                }
                states = next;
            }
            if fits {
                let low = *states.values().min().unwrap();
                best = Some(best.map_or(low, |b| b.min(low)));
            }
        }
        let r = job("schedule", &d.path().join(case.to_string()), config.clone());
        let (moves, left) = (r["totals"]["moves"].as_i64().unwrap(), r["unscheduled"].as_array().unwrap().len());
        println!("case {case}: best {best:?}, draft {moves} with {left} left out");
        assert!(broken(&config, &r).is_empty());
        if let Some(b) = best {
            assert_eq!(left, 0, "a full schedule exists");
            assert!(moves >= b, "the exhaustive search must be right");
            better += (moves > b) as i32;
        }
    }
    println!("{better} of 12 drafts had more moves than the best possible");
    assert_eq!(better, 0);
}

#[test]
fn reads_script_scenes_and_says_what_it_assumed() {
    let d = tempfile::tempdir().unwrap();
    let r = job("schedule", &d.path().join("a"), json!({"start": "2027-03-01", "scenes": [
        {"id": "s1", "number": "1", "heading": "EXT. FARM - NIGHT", "setting": "EXT", "place": "FARM", "time": "NIGHT", "omitted": false, "speaking": ["ANN"], "eighths": 8, "elements": []},
        {"id": "s2", "number": "2", "heading": "INT. FARM - BARN - NIGHT", "setting": "INT", "place": "FARM - BARN", "time": "NIGHT", "speaking": ["ANN"], "eighths": 4},
        {"id": "s3", "number": "3", "heading": "EXT. ROAD - DAWN", "setting": "EXT", "place": "ROAD", "time": "DAWN", "speaking": []},
        {"id": "s4", "number": "4", "omitted": true}], "locks": [{"scene": "s2", "date": "2027-03-02"}]}));
    let all: HashMap<_, _> = r["days"].as_array().unwrap().iter().flat_map(|d| d["scenes"].as_array().unwrap()).map(|s| (s["scene"].as_str().unwrap(), s)).collect();
    assert_eq!((all.len(), &all["1"]["light"], &all["2"]["light"], &all["1"]["minutes"]), (3, &json!("night"), &json!("any"), &json!(120)));
    assert_eq!((&all["2"]["location"], &all["2"]["locked"]), (&json!("FARM"), &json!("date")));
    let notes = r["notes"].to_string();
    assert!(notes.contains("needs dawn light") && notes.contains("60 minutes was used for scene 3"), "{notes}");
}

#[test]
fn says_what_is_wrong_in_plain_words() {
    let d = tempfile::tempdir().unwrap();
    let one = json!([{"number": 1}]);
    for (i, (config, part)) in [
        (json!({"scenes": []}), "at least one scene"),
        (json!({"scenes": one}), "Choose the first possible shooting date"),
        (json!({"scenes": one, "start": "2027-02-30"}), "2027-02-30 is not a date"),
        (json!({"scenes": one, "start": "2027-03-06", "end": "2027-03-07"}), "no shooting dates"),
        (json!({"scenes": [{"number": 1}, {"number": "1"}], "start": "2027-03-01"}), "share the number 1"),
        (json!({"scenes": one, "start": "2027-03-01", "locks": [{"scene": 9, "date": "2027-03-01"}]}), "Scene 9 is locked but"),
        (json!({"scenes": [{"number": 1, "casts": []}], "start": "2027-03-01"}), "Unknown setting: casts"),
    ].into_iter().enumerate() {
        let e = fails("schedule", &d.path().join(i.to_string()), config);
        assert!(e.contains(part), "{e}");
    }
}

/// A feature film: 200 scenes, 25 places, 30 people with days away, and some locks.
#[test]
fn measures_two_hundred_scenes() {
    let d = tempfile::tempdir().unwrap();
    let scenes: Vec<_> = (0..200).map(|i: usize| json!({"number": i + 1, "set": format!("Place {} - Room {}", (i * 7) % 25, i % 3), "light": (["day", "any", "any", "night"][(i * 5 / 3) % 4]),
        "eighths": 2 + (i * 13) % 8, "cast": [format!("P{}", i % 4), format!("P{}", 4 + (i * 11) % 26)]})).collect();
    let people: serde_json::Map<_, _> = (0..30).map(|p| (format!("P{p}"), json!({"unavailable": [{"from": format!("2027-03-{:02}", 1 + p % 20), "to": format!("2027-03-{:02}", 3 + p % 20)}]}))).collect();
    let config = json!({"start": "2027-03-01", "scenes": scenes, "people": people, "locks": [{"scene": 10, "date": "2027-03-09", "start": "14:00"}, {"scene": 50, "date": "2027-03-16"}]});
    let begin = std::time::Instant::now();
    let r = job("schedule", &d.path().join("a"), config.clone());
    let took = begin.elapsed();
    println!("200 scenes in {took:.2?}: {}", r["totals"]);
    println!("{} left out: {}", r["unscheduled"].as_array().unwrap().len(), r["unscheduled"]);
    assert_eq!(listed(&r), broken(&config, &r));
    assert_eq!(places(&r)["10"], ("2027-03-09".into(), "14:00".into()));
    assert_eq!(r["totals"]["scheduled"], 200);
}

/// Scene A runs 08:00 to 16:00. Both B and C sit inside it, and Ann is needed in A and C at once.
#[test]
fn every_overlap_between_locked_scenes_is_listed() {
    let d = tempfile::tempdir().unwrap();
    let scene = |n: &str, minutes: i32, start: &str, cast: Value| json!({"number": n, "set": "Pier", "light": "any", "minutes": minutes, "cast": cast, "lock": {"date": "2027-03-01", "start": start}});
    let r = job("schedule", &d.path().join("a"), json!({"start": "2027-03-01", "scenes": [scene("A", 480, "08:00", json!(["Ann"])), scene("B", 60, "09:00", json!([])), scene("C", 60, "12:00", json!(["Ann"]))]}));
    assert!(r["conflicts"].as_array().unwrap().iter().any(|c| c["kind"] == "overlap" && c["scenes"] == json!(["A", "C"])), "{}", r["conflicts"]);
}

/// No last date was given, so nothing stops the schedule from reaching the day Ann is free.
#[test]
fn a_person_free_later_is_still_scheduled() {
    let d = tempfile::tempdir().unwrap();
    let r = job("schedule", &d.path().join("a"), json!({"start": "2027-03-01", "scenes": [{"number": 1, "set": "Lab", "minutes": 60, "cast": ["Ann"]}], "people": {"Ann": {"available": ["2027-04-15"]}}}));
    assert_eq!(r["unscheduled"], json!([]));
}

#[test]
fn an_id_may_look_like_another_scenes_number() {
    let d = tempfile::tempdir().unwrap();
    let r = raw("schedule", &d.path().join("a"), &json!({"start": "2027-03-01", "scenes": [{"id": "1", "number": "1"}, {"id": "2", "number": "1A"}, {"id": "3", "number": "2"}]})).0;
    assert!(r["error"].is_null(), "{r}");
}

#[test]
fn a_ten_hour_scene_without_a_meal_is_a_conflict() {
    let d = tempfile::tempdir().unwrap();
    let r = job("schedule", &d.path().join("a"), json!({"start": "2027-03-01", "scenes": [{"number": 1, "set": "Lab", "light": "any", "minutes": 600}]}));
    assert_eq!(r["days"][0]["meals"], json!([]));
    assert!(r["conflicts"].to_string().contains("no_meal"), "{}", r["conflicts"]);
}

/// Overlaps, meals, opening hours and rest between days, against the separate checker.
#[test]
fn every_kind_of_conflict_matches_a_separate_check() {
    let d = tempfile::tempdir().unwrap();
    let scene = |n: &str, set: &str, minutes: i32, day: i32, start: &str, cast: Value| json!({"number": n, "set": set, "light": "any", "minutes": minutes, "cast": cast, "lock": {"date": format!("2027-03-0{day}"), "start": start}});
    let config = json!({"start": "2027-03-01", "end": "2027-03-05", "scenes": [
        scene("A", "Pier", 480, 1, "08:00", json!(["Ann"])), scene("B", "Pier", 60, 1, "09:00", json!([])), scene("C", "Barn", 60, 1, "12:00", json!(["Ann"])), scene("D", "Barn", 60, 1, "16:20", json!(["Ben"])),
        scene("E", "Pier", 60, 2, "08:00", json!(["Ben"])), scene("F", "Pier", 300, 2, "09:00", json!(["Ann"])), scene("G", "Pier", 60, 2, "14:30", json!(["Ben"])), scene("H", "Pier", 60, 2, "16:30", json!([])),
        scene("I", "Lab", 90, 3, "19:00", json!(["Ann"]))],
        "people": {"Ann": {"hours": {"from": "10:00", "to": "20:00"}}, "Ben": {"rest_hours": 16}}, "sets": {"Lab": {"hours": {"from": "08:00", "to": "20:00"}}}});
    let r = job("schedule", &d.path().join("a"), config.clone());
    for c in r["conflicts"].as_array().unwrap() {
        println!("{}: {}", c["kind"].as_str().unwrap(), c["message"].as_str().unwrap());
    }
    assert_eq!(listed(&r), broken(&config, &r));
    let has = |kind: &str, scenes: &str| listed(&r).contains(&(kind.into(), scenes.into()));
    assert!(has("overlap", "A+B") && has("overlap", "A+C") && !has("overlap", "B+C") && has("no_time_to_move", "A+D"));
    assert!(has("no_meal", "A") && has("no_meal", "G") && !has("no_meal", "H") && has("person_hours", "A") && has("place_hours", "I") && has("short_rest", "E"));
    assert!(r["conflicts"].to_string().contains("Scenes A and C overlap by 1 hour. Both need Ann."));
}

#[test]
fn reads_the_time_of_day_from_any_common_heading() {
    let d = tempfile::tempdir().unwrap();
    let cases = [("EXT. FIELD \u{2013} NIGHT", "night", false), ("EXT. FIELD\u{2014}NIGHT", "night", false), ("EXT. FIELD -- NIGHT", "night", false), ("EXT. FIELD, NIGHT", "night", false), ("EXT. FIELD - NIGHT - RAIN", "night", false),
        ("EXT. FIELD \u{2212} LATE AFTERNOON", "day", false), ("EXT. HOTEL - NIGHTCLUB - DAY", "day", false), ("EXT. STRIP - NIGHTCLUB", "day", true), ("EXT. FIELD", "day", true), ("INT. ROOM", "any", false), ("EXT. ROAD - CONTINUOUS", "day", false)];
    for (i, (heading, want, asks)) in cases.into_iter().enumerate() {
        let r = job("schedule", &d.path().join(i.to_string()), json!({"start": "2027-03-01", "scenes": [{"number": 1, "heading": heading, "minutes": 60}]}));
        assert_eq!((r["days"][0]["scenes"][0]["light"].as_str(), r["notes"].to_string().contains("No time of day was found for scene 1.")), (Some(want), asks), "{heading}");
    }
    // A set and its rooms are one location whatever the dash.
    let r = job("schedule", &d.path().join("s"), json!({"start": "2027-03-01", "scenes": [{"number": 1, "set": "House \u{2013} Kitchen"}, {"number": 2, "set": "House - Hall"}]}));
    assert_eq!((r["totals"]["moves"].as_i64(), r["days"][0]["scenes"][0]["location"].as_str()), (Some(0), Some("House")));
}

#[test]
fn locks_find_the_right_scene_or_ask() {
    let d = tempfile::tempdir().unwrap();
    let config = |scene: &str| json!({"start": "2027-03-01", "scenes": [{"id": "1", "number": "1"}, {"id": "2", "number": "1A"}, {"id": "3", "number": "2"}, {"id": "x", "number": "9"}], "locks": [{"scene": scene, "date": "2027-03-10"}]});
    let e = fails("schedule", &d.path().join("a"), config("2"));
    assert!(e.contains("could mean scene 1A or scene 2"), "{e}");
    for (i, (name, scene)) in [("1A", "1A"), ("x", "9"), ("3", "2"), ("1", "1")].into_iter().enumerate() {
        assert_eq!(places(&job("schedule", &d.path().join(i.to_string()), config(name)))[scene].0, "2027-03-10");
    }
    // A scene without a number never clashes with one that has it.
    let r = job("schedule", &d.path().join("n"), json!({"start": "2027-03-01", "scenes": [{"number": 2}, {"minutes": 30}]}));
    assert!(places(&r).contains_key("in row 2"));
}

/// People free months later are reached, and a scene nobody can shoot says how far it looked.
#[test]
fn says_how_far_it_looked_without_a_last_date() {
    let d = tempfile::tempdir().unwrap();
    let r = job("schedule", &d.path().join("a"), json!({"start": "2027-03-01", "scenes": [{"number": 1, "set": "Lab", "minutes": 60, "cast": ["Ann"]}, {"number": 2, "set": "Lab", "minutes": 60, "cast": ["Ben"]}, {"number": 3, "set": "Lab", "minutes": 60}],
        "people": {"Ann": {"available": ["2028-11-15"]}, "Ben": {"available": ["2026-01-05"]}}}));
    assert_eq!((places(&r)["1"].0.as_str(), places(&r)["3"].0.as_str()), ("2028-11-15", "2027-03-01"));
    assert_eq!((r["unscheduled"][0]["scene"].as_str(), r["notes"].to_string().contains("dates up to 2028-11-15 were tried")), (Some("2"), true), "{}", r["notes"]);
}
