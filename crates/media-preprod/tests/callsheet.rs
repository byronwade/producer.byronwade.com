mod common;
use common::*;
use serde_json::{json, Value};
use std::path::Path;

/// Values that must never reach a shared copy, whatever field or note they sit in.
const SECRET: [&str; 9] = ["202-555-0101", "2025550101", "(202) 555-0101", "mara@example.com", "MARA@example.com", "12 Hidden Lane", "asthma inhaler", "Quinn Unready", "99 Private Road"];

fn sheet() -> Value {
    json!({"title": "The Long Tide <script>alert(1)</script>", "date": "2027-03-04", "day": {"number": 3, "of": 12},
        "times": {"approved": true, "call": "6:30 AM", "first_shot": "07:15", "wrap": "26:00"},
        "weather": "Clear, 54 F",
        "locations": [{"name": "Old Harbor", "address": "1 Pier Street", "approved": true}, {"name": "Cottage", "address": "99 Private Road", "private": true, "approved": true}],
        "scenes": [{"number": 12, "set": "Pier", "start": "7:15 AM", "cast": ["Edda"], "description": "Edda waits. Ring 202-555-0101 or mara@example.com."}],
        "contacts": [
            {"name": "Mara Example", "character": "Edda", "phone": "202-555-0101", "email": "mara@example.com", "address": "12 Hidden Lane", "private_notes": "asthma inhaler", "notes": "Text (202) 555-0101 on arrival", "call": "05:45", "approved": true},
            {"name": "Quinn Unready", "role": "Gaffer", "phone": "+33612345678", "address": "7 Unready Row", "share": ["address"], "call": "6:00", "approved": false},
            {"name": "Ola Sample", "role": "First assistant director", "phone": "202-555-0123", "share": ["phone"], "email": "ola@example.com", "approved": true}],
        "safety": {"emergency": "911"}, "public_contact": {"label": "Production office", "value": "202-555-0199"},
        "notes": ["Quinn Unready brings the generator to 99 Private Road.", "Mara is at 12 hidden lane. Write to MARA@example.com or call 2025550101.", "New number: 202 555 0188", "Try 202\u{2013}555\u{2013}0101, 202/555/0101 or 202 . 555 . 0101", "Quinn is on 06 12 34 56 78 at 7 Unready Row", "Scenes 12 13 14 15 by 07:30"]})
}

/// The texts on the list that a person has to decide about.
fn asked(r: &Value) -> Vec<&str> {
    r["confirm"]["items"].as_array().unwrap().iter().map(|i| i["text"].as_str().unwrap()).collect()
}

/// The sheet once a person has said yes to everything on the list.
fn agreed(out: &Path, mut config: Value) -> Value {
    let first = job("call-sheet", &out.with_extension("first"), config.clone());
    if first["confirm"]["confirmed"] == true {
        return job("call-sheet", out, config);
    }
    assert!(first["shared_copy"].is_null() && first["private_copy"].is_null() && first["ready"] == false);
    assert_eq!(std::fs::read_dir(out.with_extension("first")).unwrap().count(), 1, "only the receipt before the list is confirmed");
    config["public"]["keep"] = json!(asked(&first));
    job("call-sheet", out, config)
}

fn shared(out: &Path, config: Value) -> (Value, Value) {
    let r = agreed(out, config);
    let data = std::fs::read_to_string(r["shared_copy"]["data"].as_str().unwrap()).unwrap();
    (r, serde_json::from_str(&data).unwrap())
}

fn everything(folder: &Path) -> String {
    std::fs::read_dir(folder).unwrap().map(|f| {
        let p = f.unwrap().path();
        format!("{}\n{}\n", p.file_name().unwrap().to_string_lossy(), std::fs::read_to_string(&p).unwrap())
    }).collect()
}

#[test]
fn shared_copies_hold_no_private_detail_anywhere() {
    let d = tempfile::tempdir().unwrap();
    let hidden = ["33612345678", "12 34 56 78", "7 Unready Row", "0101", "ola@example.com"];
    let none_in = |all: &str| SECRET.iter().chain(&hidden).for_each(|s| assert!(!all.to_lowercase().contains(&s.to_lowercase()), "{s} leaked"));
    let out = d.path().join("a");
    let (r, printed) = raw("call-sheet", &out, &sheet());
    // Values on the private list are nowhere at all, not even in the maker's result.
    none_in(&(everything(&out) + &printed));
    assert_eq!(asked(&r), ["202-555-0123", "202 555 0188", "12 13 14 15", "202-555-0199"]);
    assert_eq!((&r["confirm"]["title"], &r["shared_copy"], &r["ready"]), (&json!("Numbers and contacts that will be public"), &Value::Null, &json!(false)));
    let mut c = sheet();
    c["public"] = json!({"keep": ["202-555-0123", "202-555-0199", "12 13 14 15"], "hide": ["202 555 0188"]});
    let out = d.path().join("b");
    let (r, printed) = raw("call-sheet", &out, &c);
    let all = everything(&out) + &printed;
    none_in(&all);
    assert!(!all.contains("0188") && all.contains("New number: [not shown]"));
    assert!(r["private_copy"].is_null() && std::fs::read_dir(&out).unwrap().count() == 3);
    for open in ["202-555-0123", "202-555-0199", "Mara Example", "1 Pier Street", "5:45 AM", "2:00 AM next day", "Shoot day 3 of 12", "Kept private", "Scenes 12 13 14 15 by 07:30"] {
        assert!(all.contains(open), "{open}");
    }
    let page = std::fs::read_to_string(r["shared_copy"]["page"].as_str().unwrap()).unwrap();
    assert!(!page.contains("<script") && page.contains("&lt;script&gt;") && !page.contains("http://") && !page.contains("https://"));
    let data = std::fs::read_to_string(r["shared_copy"]["data"].as_str().unwrap()).unwrap();
    assert!(!data.contains(":\\\\") && serde_json::from_str::<Value>(&data).is_ok(), "no local paths in the data file");
}

#[test]
fn private_copies_are_asked_for_and_marked() {
    let d = tempfile::tempdir().unwrap();
    let mut c = sheet();
    c["include_private"] = true.into();
    let r = agreed( &d.path().join("a"), c);
    let read = |copy: &str, kind: &str| std::fs::read_to_string(r[copy][kind].as_str().unwrap()).unwrap();
    let page = read("private_copy", "page");
    assert!(page.contains("do not forward") && page.contains("12 Hidden Lane") && page.contains("tel:2025550101") && page.contains("asthma inhaler"));
    assert!(r["private_copy"]["page"].as_str().unwrap().contains("PRIVATE-"));
    // Approval still applies to a private copy.
    assert!(!page.contains("33612345678") && !read("private_copy", "data").contains("33612345678"));
    for s in SECRET {
        assert!(!read("shared_copy", "page").contains(s) && !read("shared_copy", "data").contains(s), "{s}");
    }
}

#[test]
fn missing_and_unapproved_fields_are_plain_to_see() {
    let d = tempfile::tempdir().unwrap();
    let mut c = sheet();
    c["times"]["approved"] = false.into();
    c["contacts"][0].as_object_mut().unwrap().remove("email");
    let r = agreed( &d.path().join("a"), c);
    let said: Vec<_> = r["still_needed"].as_array().unwrap().iter().map(|n| n["message"].as_str().unwrap()).collect();
    println!("{said:#?}");
    for want in ["Call time is waiting for approval", "First shot is waiting for approval", "Nearest hospital is missing", "Contact for Gaffer is waiting for approval", "Email for Mara Example is missing", "Call time for Ola Sample is missing"] {
        assert!(said.contains(&want), "{want}");
    }
    let page = std::fs::read_to_string(r["shared_copy"]["page"].as_str().unwrap()).unwrap();
    assert!(!page.contains("6:30 AM") && !page.contains("5:45 AM") && page.contains("Not approved yet") && page.contains(">Missing<"));
    assert_eq!(r["ready"], false);

    // A complete sheet has nothing left to confirm.
    let full = json!({"title": "Tide", "date": "2027-03-04", "clock": 24, "times": {"approved": true, "call": "07:00", "first_shot": "08:00", "wrap": "18:00"}, "weather": "Dry",
        "locations": [{"name": "Pier", "address": "1 Pier Street", "approved": true}], "scenes": [{"number": 1, "set": "Pier", "start": "08:00"}],
        "contacts": [{"name": "Ola Sample", "role": "Director", "phone": "202-555-0123", "email": "ola@example.com", "call": "07:00", "approved": true}],
        "safety": {"hospital": "City Hospital", "emergency": "112"}});
    let r = agreed( &d.path().join("b"), full);
    assert_eq!((&r["still_needed"], &r["ready"]), (&json!([]), &json!(true)));
    let page = std::fs::read_to_string(r["shared_copy"]["page"].as_str().unwrap()).unwrap();
    assert!(!page.contains("class=\"open\"") && !page.contains("Still to confirm") && page.contains("18:00"));
}

#[test]
fn a_value_left_out_for_privacy_is_never_called_ready() {
    let d = tempfile::tempdir().unwrap();
    // Filming at a crew member's home, with the producer's own number as the public one.
    let mut c = json!({"title": "Tide", "date": "2027-03-04", "times": {"approved": true, "call": "07:00", "first_shot": "08:00", "wrap": "18:00"}, "weather": "Dry",
        "locations": [{"name": "House", "address": "12 Hidden Lane", "approved": true}], "scenes": [{"number": 1, "set": "Kitchen", "start": "08:00"}, {"number": 2, "set": "Hall", "minutes": 30}],
        "contacts": [{"name": "Ola Sample", "role": "Producer", "phone": "202-555-0123", "address": "12 Hidden Lane", "call": "07:00", "approved": true}],
        "safety": {"hospital": "City Hospital", "emergency": "112"}, "public_contact": {"value": "202-555-0123"}});
    let r = agreed( &d.path().join("a"), c.clone());
    let states: Vec<_> = r["still_needed"].as_array().unwrap().iter().map(|n| (n["what"].as_str().unwrap(), n["state"].as_str().unwrap())).collect();
    assert_eq!(states, [("Location address", "private"), ("Start time", "missing"), ("email", "missing"), ("Public contact", "private")]);
    assert_eq!(r["ready"], false);
    let page = std::fs::read_to_string(r["shared_copy"]["page"].as_str().unwrap()).unwrap();
    assert!(!page.contains("Hidden Lane") && !page.contains("0123") && !page.contains("Email for"), "the shared page must not list details it never shows");
    // Agreeing to share them fills both in.
    c["contacts"][0]["share"] = json!(["address", "phone"]);
    c["scenes"][1]["start"] = "09:00".into();
    let r = agreed( &d.path().join("b"), c);
    let page = std::fs::read_to_string(r["shared_copy"]["page"].as_str().unwrap()).unwrap();
    assert!(r["ready"] == true && page.contains("12 Hidden Lane") && page.contains("202-555-0123") && !page.contains("Still to confirm"));
}

#[test]
fn takes_scenes_and_calls_from_a_schedule() {
    let d = tempfile::tempdir().unwrap();
    job("schedule", &d.path().join("s"), json!({"start": "2027-03-01", "scenes": [
        {"number": 1, "set": "Pier", "light": "day", "minutes": 120, "cast": ["Edda"]}, {"number": 2, "set": "Pier", "light": "day", "minutes": 60, "cast": ["Tom"]}],
        "people": {"Tom": {"unavailable": ["2027-03-01"]}}, "locks": [{"scene": 2, "date": "2027-03-01"}]}));
    let config = json!({"title": "Tide", "date": "2027-03-01", "schedule": d.path().join("s/receipt.json"), "times": {"approved": true},
        "contacts": [{"name": "Mara Example", "character": "Edda", "approved": true}], "scenes": [{"number": 2, "description": "Tom runs."}]});
    let r = agreed( &d.path().join("a"), config.clone());
    println!("{}", r["schedule_conflicts"]);
    assert!(r["schedule_conflicts"].to_string().contains("Tom"));
    let v: Value = serde_json::from_str(&std::fs::read_to_string(r["shared_copy"]["data"].as_str().unwrap()).unwrap()).unwrap();
    assert_eq!((v["times"]["call"]["value"].as_str(), v["times"]["wrap"]["value"].as_str(), v["scenes"].as_array().unwrap().len()), (Some("7:00 AM"), Some("10:30 AM"), 2));
    assert_eq!((v["cast"][0]["call"]["value"].as_str(), v["cast"][1]["role"].as_str(), v["cast"][1]["name"]["state"].as_str()), (Some("7:00 AM"), Some("Tom"), Some("missing")));
    assert!(v["scenes"].to_string().contains("Tom runs."));
    // A draft schedule's times stay hidden until they are approved.
    let mut draft = config;
    draft["times"] = Value::Null;
    let r = agreed( &d.path().join("b"), draft);
    let page = std::fs::read_to_string(r["shared_copy"]["page"].as_str().unwrap()).unwrap();
    assert!(!page.contains("7:00 AM") && !page.contains("10:30 AM"));
}

#[test]
fn says_what_is_wrong_in_plain_words() {
    let d = tempfile::tempdir().unwrap();
    for (i, (config, part)) in [
        (json!({}), "Choose the date"),
        (json!({"date": "2027-03-04", "times": {"call": "soon"}}), "soon is not a time"),
        (json!({"date": "2027-03-04", "contacts": [{"name": "A", "fone": "1"}]}), "Unknown setting: fone"),
        (json!({"date": "2027-03-04", "contacts": [{"name": "A", "approved": true, "share": ["age"]}]}), "age cannot be shared"),
        (json!({"date": "2027-03-04", "schedule": {"days": []}}), "no shooting day on 2027-03-04"),
        (json!({"date": "2027-03-04", "contacts": [{"approved": "yes"}]}), "approved must be true or false"),
    ].into_iter().enumerate() {
        let e = fails("call-sheet", &d.path().join(i.to_string()), config);
        assert!(e.contains(part), "{e}");
    }
}

#[test]
fn known_private_values_are_left_out_of_notes() {
    let d = tempfile::tempdir().unwrap();
    let person = |key: &str, value: &str| {
        let mut p = json!({"name": "Sam Sample", "role": "Gaffer", "approved": true});
        p[key] = value.into();
        p
    };
    let mut leaked = Vec::new();
    for (i, (contact, note, secret)) in [
        (person("private_notes", "HIV"), "Sam has HIV, plan breaks", "HIV"),
        (person("address", "12 M\u{fc}llerweg"), "Van goes to 12 M\u{dc}LLERWEG", "LLERWEG"),
        (person("address", "12 Hidden Lane"), "Van goes to 12  Hidden Lane", "Hidden Lane"),
        (json!({"name": "Zo\u{eb} \u{dc}nal", "role": "Grip", "approved": false}), "ZO\u{cb} \u{dc}NAL drives", "NAL"),
    ].into_iter().enumerate() {
        let (_, v) = shared(&d.path().join(i.to_string()), json!({"date": "2027-03-04", "contacts": [contact], "notes": [note]}));
        if v["notes"][0].as_str().unwrap().contains(secret) {
            leaked.push(note);
        }
    }
    assert!(leaked.is_empty(), "{leaked:?}");
}

#[test]
fn an_unapproved_location_is_not_named_in_the_scene_table() {
    let d = tempfile::tempdir().unwrap();
    let (_, v) = shared(&d.path().join("a"), json!({"date": "2027-03-04", "locations": [{"name": "Rowan Cottage", "approved": false}],
        "scenes": [{"number": 1, "set": "Kitchen", "location": "Rowan Cottage"}]}));
    assert_eq!(v["locations"][0]["name"]["state"], "not_approved");
    assert!(!v.to_string().contains("Rowan Cottage"), "{}", v["scenes"]);
}

#[test]
fn a_sheet_without_any_contacts_is_not_ready() {
    let d = tempfile::tempdir().unwrap();
    let (r, _) = shared(&d.path().join("a"), json!({"title": "Tide", "date": "2027-03-04", "times": {"approved": true, "call": "07:00", "first_shot": "08:00", "wrap": "18:00"}, "weather": "Dry",
        "locations": [{"name": "Pier", "address": "1 Pier Street", "approved": true}], "scenes": [{"number": 1, "set": "Pier", "start": "08:00"}],
        "safety": {"hospital": "City Hospital", "emergency": "112"}}));
    assert_eq!(r["ready"], false, "{}", r["still_needed"]);
}

#[test]
fn night_meals_and_set_times_say_next_day() {
    let d = tempfile::tempdir().unwrap();
    let night = |n: i32, who: &str| json!({"number": n, "set": "Pier", "light": "night", "minutes": 150, "cast": [who]});
    let s = job("schedule", &d.path().join("s"), json!({"start": "2027-03-01", "scenes": [night(1, "Edda"), night(2, "Edda"), night(3, "Tom")]}));
    let (_, v) = shared(&d.path().join("a"), json!({"date": "2027-03-01", "schedule": s, "times": {"approved": true}, "contacts": [{"name": "Tom Sample", "character": "Tom", "approved": true}]}));
    assert_eq!((v["cast"][0]["call"]["value"].as_str(), v["cast"][0]["on_set"].as_str(), v["times"]["meal"]["value"].as_str()),
        (Some("12:30 AM next day"), Some("1:00 AM next day"), Some("12:00 AM next day")));
}

/// The name is hidden in both copies and in every field, and returns once it is approved.
#[test]
fn an_unapproved_location_stays_out_of_every_field() {
    let d = tempfile::tempdir().unwrap();
    let mut c = json!({"date": "2027-03-04", "include_private": true, "locations": [{"name": "Rowan Cottage", "address": "5 Elm Row, Dover", "approved": false}],
        "scenes": [{"number": 1, "set": "Rowan  cottage - Kitchen", "location": "ROWAN COTTAGE", "description": "At Rowan Cottage."}, {"number": 2, "heading": "INT. ROWAN COTTAGE - NIGHT"}],
        "notes": ["Park by rowan cottage, 5 Elm Row."]});
    let (r, v) = shared(&d.path().join("a"), c.clone());
    let all = (everything(&d.path().join("a")) + &r.to_string()).to_lowercase();
    assert!(!all.contains("rowan") && !all.contains("elm row"), "{v}");
    assert_eq!(v["scenes"][0]["set"], "[left out] - Kitchen");
    c["locations"][0]["approved"] = true.into();
    let (_, v) = shared(&d.path().join("b"), c);
    assert_eq!((v["scenes"][0]["location"].as_str(), v["notes"][0].as_str()), (Some("ROWAN COTTAGE"), Some("Park by rowan cottage, 5 Elm Row.")));
}

#[test]
fn scenes_without_a_number_or_a_set_are_listed() {
    let d = tempfile::tempdir().unwrap();
    let (r, _) = shared(&d.path().join("a"), json!({"date": "2027-03-04", "scenes": [{"start": "08:00"}, {"number": 2, "set": "Set not named", "heading": "EXT. PIER"}, {"number": 3, "set": "Pier"}]}));
    let said = r["still_needed"].to_string();
    assert!(said.contains("Scene number for row 1 of the scene list is missing") && said.contains("Set for row 1 of the scene list is missing"), "{said}");
    assert!(!said.contains("Set for scene") && !said.contains("Scene number for scene"), "{said}");
}

/// Schedules saved before the minute fields existed still show the right day.
#[test]
fn older_schedules_show_night_times_on_the_right_day() {
    let d = tempfile::tempdir().unwrap();
    let schedule = json!({"days": [{"date": "2027-03-01", "call_minute": 1110, "wrap_minute": 1650, "meals": ["00:00"], "scenes": [{"scene": "1", "set": "Pier", "start_minute": 1140, "cast": ["Tom"]}],
        "cast": [{"name": "Tom", "call_minute": 1470, "on_set": "01:00"}]}]});
    let (_, v) = shared(&d.path().join("a"), json!({"date": "2027-03-01", "schedule": schedule, "times": {"approved": true}, "contacts": [{"name": "Tom Sample", "character": "Tom", "approved": true}]}));
    assert_eq!((v["times"]["meal"]["value"].as_str(), v["cast"][0]["on_set"].as_str()), (Some("12:00 AM next day"), Some("1:00 AM next day")));
}

/// Known limits: a private detail that is reworded cannot be recognized.
#[test]
#[ignore = "known limit: numbers in words and reworded details are not found"]
fn reworded_private_details_are_left_out() {
    let d = tempfile::tempdir().unwrap();
    let (_, v) = shared(&d.path().join("a"), json!({"date": "2027-03-04", "contacts": [{"name": "Sam Sample", "approved": true, "private_notes": "diabetic"}],
        "notes": ["Ring two oh two, five five five, oh one eight eight", "Write to sam at example dot com", "Sam has diabetes"]}));
    assert!(v["notes"].as_array().unwrap().iter().all(|n| n.as_str().unwrap().contains("[left out]")), "{}", v["notes"]);
}

/// A big production: 300 people, 40 scenes and 60 notes.
#[test]
fn measures_a_large_call_sheet() {
    let d = tempfile::tempdir().unwrap();
    let contacts: Vec<_> = (0..300).map(|i| json!({"name": format!("Person Number{i}"), "role": "Crew", "phone": format!("202-555-{i:04}"), "email": format!("p{i}@example.com"), "address": format!("{i} Hidden Lane, Dover"), "approved": true})).collect();
    let scenes: Vec<_> = (0..40).map(|i| json!({"number": i, "set": "Pier", "description": "They walk along the pier and talk about the boat. ".repeat(4)})).collect();
    let notes: Vec<_> = (0..60).map(|i| format!("Parking is behind the hall. Ring 202 555 {i:04} from 07:30.")).collect();
    let begin = std::time::Instant::now();
    let (_, v) = shared(&d.path().join("a"), json!({"date": "2027-03-04", "contacts": contacts, "scenes": scenes, "notes": notes}));
    println!("300 people, 40 scenes, 60 notes in {:.2?}", begin.elapsed());
    assert!(v["notes"].as_array().unwrap().iter().all(|n| n == "Parking is behind the hall. Ring [left out] from 07:30."), "{}", v["notes"]);
}

#[test]
fn an_absurd_date_is_refused_without_a_crash() {
    let d = tempfile::tempdir().unwrap();
    let e = fails("call-sheet", &d.path().join("a"), json!({"date": "2027-9223372036854775807-01"}));
    assert!(e.contains("is not a date"), "{e}");
}

/// A sheet with nothing left to confirm.
fn complete() -> Value {
    json!({"title": "Tide", "date": "2027-03-04", "times": {"approved": true, "call": "07:00", "first_shot": "08:00", "wrap": "18:00"}, "weather": "Dry", "company": "Harbor Films",
        "locations": [{"name": "Pier", "address": "1 Pier Street", "approved": true}], "scenes": [{"number": 1, "set": "Pier", "start": "08:00", "cast": ["Edda"]}],
        "contacts": [{"name": "Ola Sample", "role": "Director", "department": "Direction", "phone": "202-555-0123", "email": "ola@example.com", "call": "07:00", "approved": true}],
        "safety": {"hospital": "City Hospital", "hospital_address": "5 Main Street", "emergency": "112", "first_aid": "Tent by the gate"}})
}

/// Runs of six or more digits, found another way than by the code under test.
fn long_runs(text: &str) -> usize {
    text.split(char::is_alphabetic).filter(|t| t.chars().filter(char::is_ascii_digit).count() >= 6).count()
}

#[test]
fn anything_with_six_digits_or_an_at_sign_waits_in_every_field() {
    let d = tempfile::tempdir().unwrap();
    let fields = ["/title", "/company", "/weather", "/scenes/0/set", "/scenes/0/number", "/scenes/0/cast/0", "/contacts/0/department", "/contacts/0/role", "/contacts/0/name", "/safety/first_aid", "/safety/hospital",
        "/safety/hospital_address", "/safety/emergency", "/locations/0/name", "/locations/0/address"];
    let looks = ["06.12.34 56 78", "06/12/34 56 78", "06-12-34 56 78", "06:12:34 56 78", "20:24 35 55", "20:24:35:55", "10 20 30 40 50", "2031-03-04", "101 102 103", "$415.555.0177", "lee@example.com", "@lee_films"];
    for (n, at) in fields.iter().enumerate() {
        let secret = looks[n % looks.len()];
        for (k, secret) in [secret, looks[(n + 5) % looks.len()]].into_iter().enumerate() {
            let mut c = complete();
            *c.pointer_mut(at).unwrap() = format!("Unit A, {secret}").into();
            let run = |c: &Value, tail: &str| {
                let out = d.path().join(format!("{n}-{k}{tail}"));
                let r = job("call-sheet", &out, c.clone());
                (r, everything(&out))
            };
            let (r, _) = run(&c, "");
            let items = &r["confirm"]["items"];
            assert!(items.as_array().unwrap().len() == 1 && secret.ends_with(items[0]["text"].as_str().unwrap()) && items[0]["choice"].is_null(), "{at}: {items}");
            assert!(items[0]["places"][0]["text"] == format!("Unit A, {secret}") && items[0]["places"][0]["where"].is_string());
            assert!(r["shared_copy"].is_null() && r["ready"] == false && r["still_needed"][0]["state"] == "confirm", "{at}");
            c["public"] = json!({"keep": [items[0]["text"]]});
            let (r, all) = run(&c, "k");
            assert!(r["ready"] == true && r["still_needed"] == json!([]) && all.contains(secret), "{at}: {}", r["still_needed"]);
            c["public"] = json!({"hide": [items[0]["text"]]});
            let (r, all) = run(&c, "h");
            assert!(r["ready"] == true && !all.contains(items[0]["text"].as_str().unwrap()) && all.contains("Unit A") && !r["confirm"]["hidden"].as_array().unwrap().is_empty(), "{at}: {r}");
        }
    }
}

/// A listed detail is masked before anything reads it, so an error cannot repeat it either.
#[test]
fn an_error_never_repeats_a_listed_detail() {
    let d = tempfile::tempdir().unwrap();
    for (n, at) in ["/date", "/times/call", "/clock", "/contacts/0/share/0", "/contacts/0/call", "/contacts/0/on_set", "/scenes/0/start", "/schedule", "/202-555-0123", "/scenes/0/202-555-0123", "/contacts/0/202-555-0123", "/day/202-555-0123"].into_iter().enumerate() {
        let mut c = complete();
        c["contacts"][0]["share"] = json!(["email"]);
        c["day"] = json!({});
        let (parent, key) = at.rsplit_once('/').unwrap();
        let place = c.pointer_mut(parent).unwrap();
        match key.parse::<usize>() {
            Ok(i) => place[i] = "202 555 0123".into(),
            Err(_) => place[key] = "202 555 0123".into(),
        }
        let out = d.path().join(n.to_string());
        let (r, printed) = raw("call-sheet", &out, &c);
        assert!(r["error"].is_string() != at.contains("scenes/0/202"), "{at}: {r}");
        assert!(!(printed + &everything(&out)).contains("0123"), "{at}");
    }
}

/// Two scenes with private values for numbers keep their own words.
#[test]
fn masked_scene_numbers_are_not_mixed_up() {
    let d = tempfile::tempdir().unwrap();
    let scene = |n: Value, what: &str| json!({"scene": n, "number": n, "set": what, "description": what});
    let c = json!({"date": "2027-03-01", "contacts": [{"name": "Al", "approved": true, "phone": "734 555 0163, 734 555 0188"}],
        "schedule": {"days": [{"date": "2027-03-01", "number": 4, "scenes": [{"scene": "7345550163"}, {"scene": "7345550188"}], "cast": []}]},
        "scenes": [scene(7345550188u64.into(), "Second"), scene(7345550163u64.into(), "First")]});
    let (r, v) = shared(&d.path().join("a"), c);
    assert_eq!((&v["scenes"][0]["description"], &v["scenes"][1]["description"], &v["scenes"][0]["number"], &v["day"]), (&json!("First"), &json!("Second"), &json!("[left out]"), &json!(4)));
    assert!(!(r.to_string() + &everything(&d.path().join("a"))).contains("73455501"));
}

/// An answer counts for the exact words that were on the list, and a listed detail never opens.
#[test]
fn an_answer_opens_only_what_was_shown() {
    let d = tempfile::tempdir().unwrap();
    let mut c = complete();
    c["notes"] = json!(["Ring 202-555-0123", "Office 734 555 0199", "Gate 734 555 0198"]);
    c["public"] = json!({"keep": ["202-555-0123", "734 555 0199", "734-555-0198"]});
    let r = job("call-sheet", &d.path().join("a"), c);
    assert_eq!(asked(&r), ["734 555 0199", "734 555 0198"]);
    assert_eq!((&r["confirm"]["items"][0]["choice"], &r["confirm"]["items"][1]["choice"], &r["shared_copy"]), (&json!("keep"), &Value::Null, &Value::Null));
    assert!(!r.to_string().contains("0123"));
    let e = fails("call-sheet", &d.path().join("b"), json!({"date": "2027-03-04", "public": {"hide": ["a"]}}));
    assert!(e.contains("too short"), "{e}");
}

/// Marks a person may put between the parts of a number.
const BETWEEN: [&str; 26] = ["+", " + ", "-", " ", ".", "/", "", "_", "*", "|", "~", ":", ", ", ",", "  -  ", "  \u{2014}  ", " : ", " | ", "\n", " \u{b7} ", "\u{200b}", "    ", " / ", ";", "\\", "="];

#[test]
fn a_listed_number_is_caught_in_every_field_and_spelling() {
    let d = tempfile::tempdir().unwrap();
    let fields = ["/title", "/company", "/weather", "/scenes/0/number", "/scenes/0/set", "/scenes/0/description", "/scenes/0/light", "/scenes/0/location", "/scenes/0/cast/0", "/contacts/1/department", "/contacts/1/role",
        "/contacts/1/name", "/contacts/1/notes", "/contacts/1/phone", "/contacts/1/email", "/contacts/1/address", "/safety/hospital", "/safety/hospital_address", "/safety/first_aid", "/safety/emergency",
        "/locations/0/name", "/locations/0/address", "/locations/0/parking", "/locations/0/notes", "/notes/0", "/public_contact/label", "/public_contact/value"];
    let sign = |t: &str| t.chars().filter(char::is_ascii_digit).collect::<String>();
    for (k, mark) in BETWEEN.iter().enumerate() {
        let number = ["734", "555", "0163"].join(mark);
        let mut c = complete();
        c["contacts"].as_array_mut().unwrap().push(json!({"name": "Sam", "role": "Grip", "notes": "", "email": "s@example.com", "approved": true, "share": ["phone", "email", "address"]}));
        // Listed with an extension and beside a second number.
        c["contacts"][0]["phone"] = "+1 734-555-0163 ext. 9, 734 555 0177".into();
        c["public_contact"] = json!({"label": "Office"});
        for at in fields {
            let mut path = at.rsplitn(2, '/');
            let (key, parent) = (path.next().unwrap(), path.next().unwrap());
            match c.pointer_mut(at) {
                Some(v) => *v = format!("A {number} x9 b").into(),
                None if key == "0" => c[&parent[1..]] = json!([format!("A {number} x9 b")]),
                None => c.pointer_mut(parent).unwrap()[key] = format!("A {number} x9 b").into(),
            }
        }
        let out = d.path().join(k.to_string());
        let (r, printed) = raw("call-sheet", &out, &c);
        assert!(r["error"].is_null(), "{r}");
        let all = everything(&out) + &printed;
        assert!(!all.contains(&number) || mark.is_empty() && !all.contains("7345550163"), "{mark:?}");
        assert!(!sign(&all).contains("5550163") && !all.contains("x9"), "{mark:?} {}", r["still_needed"]);
        let said: std::collections::HashSet<_> = r["still_needed"].as_array().unwrap().iter().filter(|h| h["state"] == "private").map(|h| h["what"].as_str().unwrap()).collect();
        assert!(said.len() >= 24 && said.contains("Scene number") && r["ready"] == false, "{said:?}");
    }
}

#[test]
fn an_unlisted_number_is_listed_kept_and_hidden_in_every_spelling() {
    let d = tempfile::tempdir().unwrap();
    for (k, mark) in BETWEEN.iter().enumerate() {
        let numbers: Vec<String> = ["", " x12", ", ext. 1234", " extension 7", " #88"].iter().map(|tail| ["734", "555", "0163"].join(mark) + tail).collect();
        let mut c = complete();
        c["notes"] = numbers.iter().map(|n| format!("Ring {n} now")).collect::<Vec<_>>().into();
        let r = job("call-sheet", &d.path().join(format!("{k}")), c.clone());
        assert_eq!(asked(&r), numbers);
        assert!(numbers.iter().all(|n| long_runs(n) > 0));
        c["public"] = json!({"keep": numbers});
        let (r, v) = shared(&d.path().join(format!("{k}-k")), c.clone());
        assert_eq!((&v["notes"], &r["ready"]), (&c["notes"], &json!(true)));
        c["public"] = json!({"hide": numbers});
        let (r, v) = shared(&d.path().join(format!("{k}-h")), c.clone());
        assert_eq!((&v["notes"], &r["ready"]), (&json!(vec!["Ring [not shown] now"; 5]), &json!(true)), "{mark:?}");
    }
}

/// Two people on one exchange: hiding one number must not hide the others.
#[test]
fn a_listed_number_hides_no_other_number_that_begins_the_same() {
    let d = tempfile::tempdir().unwrap();
    for (k, (private, office, shared_one)) in [("+1 734-555-0163", "+1 734-555-0199", "+1 734-555-0177"), ("+33 6 12 34 56 78", "+33 6 12 34 57 11", "06 12 34 58 22"), ("734 555 0163 #9", "734 555 0199", "734 555 0177")].into_iter().enumerate() {
        let mut c = complete();
        c["contacts"][0]["phone"] = private.into();
        c["contacts"].as_array_mut().unwrap().push(json!({"name": "Sam", "role": "Grip", "call": "07:00", "email": "s@example.com", "phone": shared_one, "share": ["phone"], "approved": true}));
        c["public_contact"] = json!({"value": office});
        c["notes"] = json!([format!("Office {office}, Sam {shared_one}")]);
        let (r, v) = shared(&d.path().join(k.to_string()), c.clone());
        assert_eq!((&v["notes"], &v["public_contact"]["value"]["value"], &v["crew"][1]["phone"], &r["ready"]), (&c["notes"], &json!(office), &json!(shared_one), &json!(true)));
        c["notes"] = json!([format!("Ring {private}")]);
        assert_eq!(shared(&d.path().join(format!("{k}b")), c).1["notes"][0], "Ring [left out]");
    }
    // Two numbers with a space between them are both known.
    let c = json!({"date": "2027-03-04", "contacts": [{"name": "Al", "approved": true, "phone": "734 555 0163 734 555 0188"}], "scenes": [{"number": "7345550163"}, {"number": "7345550188"}]});
    assert_eq!(shared(&d.path().join("z"), c).1["scenes"].as_array().unwrap().iter().filter(|s| s["number"] == "[left out]").count(), 2);
}

/// Marks that Unicode counts as letters, digits from other scripts, and up to two letters in between.
#[test]
fn a_number_is_listed_whatever_joins_its_digits() {
    let d = tempfile::tempdir().unwrap();
    for (k, number) in ["03\u{30fc}1234\u{30fc}5678", "\u{ff10}\u{ff19}\u{ff10}\u{30fc}\u{ff11}\u{ff12}\u{ff13}\u{ff14}\u{30fc}\u{ff15}\u{ff16}\u{ff17}\u{ff18}", "03\u{640}1234\u{640}5678", "03\u{2c9}1234\u{2c9}5678",
        "03 \u{30fc}\u{30fc} 1234 \u{30fc}\u{30fc} 5678", "03\u{ff70}1234\u{ff70}5678", "03a1234b5678", "03ab1234-z5678", "\u{ae6}\u{ae9}\u{30fc}\u{ae7}\u{ae8}\u{ae9}\u{aea}"].into_iter().enumerate() {
        let mut c = complete();
        c["notes"] = json!([format!("Dana home {number}")]);
        let r = job("call-sheet", &d.path().join(k.to_string()), c.clone());
        assert_eq!((asked(&r), &r["shared_copy"], &r["ready"]), (vec![number], &Value::Null, &json!(false)));
        c["public"] = json!({"keep": [number]});
        let (r, v) = shared(&d.path().join(format!("{k}-k")), c.clone());
        assert_eq!((&v["notes"], &r["ready"]), (&c["notes"], &json!(true)));
        c["public"] = json!({"hide": [number]});
        let (_, v) = shared(&d.path().join(format!("{k}-h")), c);
        assert_eq!(v["notes"], json!(["Dana home [not shown]"]));
    }
}

/// The same marks and digits in a private number: it is cut out, not asked about.
#[test]
fn a_private_number_is_known_whatever_joins_its_digits() {
    let d = tempfile::tempdir().unwrap();
    let mut c = complete();
    c["contacts"][0]["phone"] = "03\u{30fc}1234\u{30fc}5678, 090\u{640}1111\u{640}2222".into();
    c["contacts"][0]["address"] = "\u{ae7}\u{ae8} Hidden Lane, Dover".into();
    c["notes"] = json!(["Ring 03-1234-5678", "Or \u{ae6}\u{aef}\u{ae6} \u{ae7}\u{ae7}\u{ae7}\u{ae7} \u{ae8}\u{ae8}\u{ae8}\u{ae8}", "Van to 12 Hidden Lane"]);
    let r = job("call-sheet", &d.path().join("a"), c);
    let data = std::fs::read_to_string(r["shared_copy"]["data"].as_str().unwrap()).unwrap();
    assert_eq!(serde_json::from_str::<Value>(&data).unwrap()["notes"], json!(["Ring [left out]", "Or [left out]", "Van to [left out]"]));
}

/// A house name or a street without a number gives an address away as well. A town alone does not.
#[test]
fn each_part_of_a_private_address_is_left_out() {
    let d = tempfile::tempdir().unwrap();
    let mut c = complete();
    c["contacts"][0]["address"] = "Rose Cottage, Mill Lane, Dover".into();
    c["locations"].as_array_mut().unwrap().push(json!({"name": "House", "address": "Flat Two; Elm Row\nDover", "private": true, "approved": true}));
    c["notes"] = json!(["Pick up at Rose Cottage", "Park in MILL  LANE", "Bus from Dover", "Ring at flat two, Elm Row"]);
    let (r, v) = shared(&d.path().join("a"), c);
    assert_eq!(v["notes"], json!(["Pick up at [left out]", "Park in [left out]", "Bus from Dover", "Ring at [left out], [left out]"]));
    assert_eq!(r["ready"], false);
    let all = (everything(&d.path().join("a")) + &r.to_string()).to_lowercase();
    assert!(["rose cottage", "mill lane", "flat two", "elm row"].iter().all(|s| !all.contains(s)));
}
