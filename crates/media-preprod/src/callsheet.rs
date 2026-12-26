//! A call sheet from approved contacts and times only. The page and the data file are both made
//! from one view. Private details are taken out of the settings before the view is made, and every
//! number and address left in the finished view waits for a person to keep or hide it.
use crate::{
    date::{long, parse, spoken, time, DAY},
    flag, id, linked, list, narration::slug, number, only_keys, page,
    privacy::{to_confirm, Secrets, HIDDEN, LEFT_OUT},
    save, text, words, Result, UNNAMED,
};
use serde_json::{json, Map, Value};
use std::path::Path;

const PRIVATE: [&str; 4] = ["phone", "email", "address", "private_notes"];
/// The parts of the view that hold six digits or more and that Studio writes itself. Its times and
/// counts have four at most, so everything else is looked through.
const OWN: [&str; 2] = ["date", "date_long"];
const LIST_TITLE: &str = "Numbers and contacts that will be public";

/// Which scene of the schedule is which one of the scene list, and which contact is which performer.
/// Found before anything is taken out, because two hidden values look the same.
struct Links {
    scenes: Vec<Option<usize>>,
    people: Vec<Option<usize>>,
}

impl Links {
    fn find(config: &Value, day: &Value) -> Result<Self> {
        let name = |s: &Value| id(&s["scene"]).or_else(|| id(&s["number"]));
        let own = |s: &Value| id(&s["number"]).or_else(|| id(&s["scene"]));
        let extra = list(config, "scenes")?;
        let cast = list(day, "cast")?;
        let same = |a: &Value, b: &Value| a.as_str().zip(b.as_str()).is_some_and(|(a, b)| !b.trim().is_empty() && a.eq_ignore_ascii_case(b.trim()));
        Ok(Links {
            scenes: list(day, "scenes")?.iter().map(|s| extra.iter().position(|e| own(e).is_some() && own(e) == name(s))).collect(),
            people: list(config, "contacts")?.iter().map(|p| cast.iter().position(|d| same(&d["name"], &p["character"]) || same(&d["name"], &p["name"]))).collect(),
        })
    }
}

struct Sheet<'a> {
    config: &'a Value,
    date: i64,
    twelve: bool,
    times_approved: bool,
    /// One day from the schedule job, or nothing.
    day: &'a Value,
    links: &'a Links,
    private: bool,
    needed: Vec<Value>,
}

/// A missing phone or email matters to whoever makes the sheet, not to everyone who reads it.
fn own_detail(needed: &Value) -> bool {
    needed["what"] == "phone" || needed["what"] == "email"
}

/// Nothing is left to read once a person hid what they wanted.
fn hidden(text: &str) -> bool {
    text.contains(HIDDEN) && !text.replace(HIDDEN, "").contains(char::is_alphanumeric)
}

fn shown(value: impl Into<Value>) -> Value {
    json!({"state": "shown", "value": value.into()})
}

impl Sheet<'_> {
    /// Text for the sheet. When something private was taken out of it, the maker hears where.
    fn tell(&mut self, text: &str, what: &str, who: Option<&str>) -> String {
        if text.contains(LEFT_OUT) {
            self.need("private", what, who);
        }
        text.into()
    }

    fn need(&mut self, state: &str, what: &str, who: Option<&str>) -> Value {
        let of = who.map(|w| format!(" for {w}")).unwrap_or_default();
        let message = match state {
            "missing" => format!("{what}{of} is missing"),
            "private" => format!("{what}{of} matches a private detail or something waiting for approval, so that was left out. Share or approve that, or change this"),
            "hidden" => format!("{what}{of} is hidden, so the sheet has nothing to show there"),
            _ => format!("{what}{of} is waiting for approval"),
        };
        if !self.needed.iter().any(|n| n["message"] == message.as_str()) {
            self.needed.push(json!({"what": what, "who": who, "state": state, "message": message}));
        }
        json!({ "state": if state == "hidden" { "private" } else { state } })
    }

    /// A value that belongs on the sheet, or a mark that says why it is not there.
    fn fact(&mut self, from: &Value, key: &str, what: &str, approved: bool) -> Result<Value> {
        Ok(match text(from, key)? {
            None => self.need("missing", what, None),
            Some(_) if !approved => self.need("not_approved", what, None),
            // A value nobody can read must not pass for a finished field.
            Some(v) if v.contains(LEFT_OUT) => self.need("private", what, None),
            Some(v) if hidden(v) => self.need("hidden", what, None),
            Some(v) => shown(v),
        })
    }

    fn optional(&mut self, from: &Value, key: &str, what: &str, who: Option<&str>) -> Result<Value> {
        Ok(text(from, key)?.map_or(Value::Null, |v| self.tell(v, what, who).into()))
    }

    fn say(&self, minutes: i64) -> String {
        spoken(minutes, self.twelve)
    }

    fn time_fact(&mut self, own: Option<i64>, approved: bool, what: &str, who: Option<&str>) -> Value {
        match own {
            None => self.need("missing", what, who),
            Some(_) if !approved => self.need("not_approved", what, who),
            Some(m) => shown(self.say(m)),
        }
    }

    /// A time from the schedule. Older results only hold the clock, which starts again at midnight.
    fn day_time(&self, minute: &Value, clock: &Value) -> Result<Option<i64>> {
        if let Some(m) = minute.as_i64() {
            return Ok(Some(m));
        }
        let Some(mut m) = clock.as_str().map(time).transpose()? else { return Ok(None) };
        while m < self.day["call_minute"].as_i64().unwrap_or(0) {
            m += DAY;
        }
        Ok(Some(m))
    }

    fn times(&mut self) -> Result<Value> {
        let t = &self.config["times"];
        let read = |key: &str| text(t, key)?.map(time).transpose();
        let from_day = |key: &str| self.day[key].as_i64();
        let first = self.day["scenes"][0]["start_minute"].as_i64();
        let meal = self.day_time(&self.day["meal_minutes"][0], &self.day["meals"][0])?;
        let rows = [
            ("call", "Call time", "Call", read("call")?.or(from_day("call_minute")), true),
            ("first_shot", "First shot", "First shot", read("first_shot")?.or(first), true),
            ("meal", "Meal time", "Meal", read("meal")?.or(meal), false),
            ("wrap", "Expected wrap", "Wrap", read("wrap")?.or(from_day("wrap_minute")), true),
            ("sunrise", "Sunrise", "Sunrise", read("sunrise")?, false),
            ("sunset", "Sunset", "Sunset", read("sunset")?, false),
        ];
        let mut out = Map::new();
        for (key, what, label, own, required) in rows {
            // Sun times are facts, not decisions, so they need no approval.
            let approved = self.times_approved || key.starts_with("sun");
            if own.is_some() || required {
                let mut fact = self.time_fact(own, approved, what, None);
                fact["label"] = label.into();
                out.insert(key.into(), fact);
            }
        }
        Ok(out.into())
    }

    fn scenes(&mut self) -> Result<Vec<Value>> {
        let extra = list(self.config, "scenes")?;
        let from_day = self.day["scenes"].as_array().cloned().unwrap_or_default();
        let base = if from_day.is_empty() { extra.to_vec() } else { from_day };
        let mut out = Vec::new();
        for (i, s) in base.iter().enumerate() {
            let raw = id(&s["scene"]).or_else(|| id(&s["number"])).unwrap_or_default();
            // The schedule knows when. The scene list may know more about what.
            let more = self.links.scenes.get(i).copied().flatten().map_or(s, |k| &extra[k]);
            let row = format!("row {} of the scene list", i + 1);
            let number = self.tell(&raw, "Scene number", Some(&row));
            let start = match s["start_minute"].as_i64() {
                Some(m) => Some(m),
                None => text(s, "start")?.map(time).transpose()?,
            };
            let name = if number.is_empty() { row } else { format!("scene {number}") };
            if number.is_empty() {
                self.need("missing", "Scene number", Some(&name));
            }
            let start = self.time_fact(start, self.times_approved, "Start time", Some(&name));
            let cast: Vec<String> = words(s, "cast")?.iter().map(|c| self.tell(c, "Cast", Some(&name))).collect();
            let named = |from: &'_ Value| Ok::<_, String>(text(from, "set")?.filter(|s| *s != UNNAMED).map(str::to_string));
            let set = match named(s)?.or(named(more)?).or(text(more, "heading")?.map(str::to_string)) {
                Some(v) => Value::from(self.tell(&v, "Set", Some(&name))),
                None => {
                    self.need("missing", "Set", Some(&name));
                    Value::Null
                }
            };
            out.push(json!({"number": number, "start": start, "set": set,
                "description": self.optional(more, "description", "Description", Some(&name))?, "light": self.optional(s, "light", "Light", Some(&name))?,
                "location": self.optional(s, "location", "Location", Some(&name))?, "cast": cast}));
        }
        Ok(out)
    }

    fn person(&mut self, c: &Value, day_cast: Option<&Value>) -> Result<Value> {
        let role = text(c, "role")?.or(text(c, "character")?).unwrap_or("Someone").to_string();
        let character = text(c, "character")?;
        let role = self.tell(&role, "Role", None);
        let character = character.map(|x| self.tell(x, "Character", None));
        let mut out = json!({"role": role, "character": character, "department": self.optional(c, "department", "Department", Some(&role))?});
        if !flag(c, "approved", false)? {
            // Nothing else about this person may appear until someone approves it.
            let mark = self.need("not_approved", "Contact", Some(&role));
            (out["name"], out["call"]) = (mark.clone(), mark);
            return Ok(out);
        }
        let name = text(c, "name")?.map(|n| self.tell(n, "Name", Some(&role)));
        let who = name.clone().unwrap_or(role.clone());
        out["name"] = match name {
            Some(n) => shown(n),
            None => self.need("missing", "Name", Some(&role)),
        };
        let own = match text(c, "call")? {
            Some(t) => Some(time(t)?),
            None => day_cast.and_then(|d| d["call_minute"].as_i64()),
        };
        let ok = flag(c, "call_approved", self.times_approved)?;
        out["call"] = self.time_fact(own, ok, "Call time", Some(&who));
        let set = match text(c, "on_set")? {
            Some(t) => Some(self.say(time(t)?)),
            None => match day_cast {
                Some(d) => self.day_time(&d["on_set_minute"], &d["on_set"])?.map(|m| self.say(m)),
                None => None,
            },
        };
        out["on_set"] = set.filter(|_| ok).map_or(Value::Null, Into::into);
        out["notes"] = self.optional(c, "notes", "Note", Some(&who))?;
        let share = words(c, "share")?;
        if let Some(bad) = share.iter().find(|s| !PRIVATE.contains(&s.as_str())) {
            return Err(format!("{who}: {bad} cannot be shared. Use {}", PRIVATE.join(", ")));
        }
        for key in ["phone", "email"] {
            if text(c, key)?.is_none() {
                self.needed.push(json!({"what": key, "who": who, "state": "missing", "message": format!("{} for {who} is missing", if key == "phone" { "Phone number" } else { "Email" })}));
            }
        }
        for key in PRIVATE {
            if let Some(v) = text(c, key)?.filter(|_| self.private || share.iter().any(|s| s == key)) {
                // Sharing one's own details does not share somebody else's.
                if v.contains(LEFT_OUT) {
                    self.need("private", &format!("Shared {}", key.replace('_', " ")), Some(&who));
                } else if !hidden(v) {
                    out[key] = v.into();
                }
            }
        }
        Ok(out)
    }

    fn view(&mut self) -> Result<Value> {
        let c = self.config;
        let title = self.fact(c, "title", "Production title", true)?;
        let times = self.times()?;
        let mut locations = Vec::new();
        for l in list(c, "locations")? {
            only_keys(l, &["name", "address", "parking", "notes", "approved", "private"])?;
            let ok = flag(l, "approved", false)?;
            let name = self.fact(l, "name", "Location", ok)?;
            let address = if flag(l, "private", false)? && !self.private { json!({"state": "private"}) } else { self.fact(l, "address", "Location address", ok)? };
            let mut extra = |key: &str, what: &str| if ok { self.optional(l, key, what, None) } else { Ok(Value::Null) };
            locations.push(json!({"name": name, "address": address, "parking": extra("parking", "Parking")?, "notes": extra("notes", "Location note")?}));
        }
        if locations.is_empty() {
            let mark = self.need("missing", "Location", None);
            locations.push(json!({"name": mark, "address": null}));
        }
        let weather = self.fact(c, "weather", "Weather", true)?;
        let scenes = self.scenes()?;
        if scenes.is_empty() {
            self.need("missing", "Scene list", None);
        }

        let day_cast = self.day["cast"].as_array().cloned().unwrap_or_default();
        let (mut cast, mut crew) = (Vec::new(), Vec::new());
        let mut met = vec![false; day_cast.len()];
        for (p, hit) in list(c, "contacts")?.iter().zip(&self.links.people) {
            only_keys(p, &["name", "role", "character", "department", "phone", "email", "address", "private_notes", "notes", "call", "on_set", "approved", "call_approved", "share"])?;
            if let Some(i) = hit {
                met[*i] = true;
            }
            let row = self.person(p, hit.map(|i| &day_cast[i]))?;
            if p["character"].is_null() && hit.is_none() { crew.push(row) } else { cast.push(row) }
        }
        for d in day_cast.iter().zip(&met).filter(|(_, m)| !**m).map(|(d, _)| d) {
            let who = self.tell(d["name"].as_str().unwrap_or("Someone"), "Character", None);
            let name = self.need("missing", "Contact", Some(&who));
            let call = self.time_fact(d["call_minute"].as_i64(), self.times_approved, "Call time", Some(&who));
            cast.push(json!({"role": who, "character": who, "name": name, "call": call}));
        }

        if cast.is_empty() && crew.is_empty() {
            self.need("missing", "Contact list", None);
        }

        let s = &c["safety"];
        if !s.is_null() {
            only_keys(s, &["hospital", "hospital_address", "emergency", "first_aid"])?;
        }
        let safety = json!({"hospital": self.fact(s, "hospital", "Nearest hospital", true)?, "hospital_address": self.optional(s, "hospital_address", "Hospital address", None)?,
            "emergency": self.fact(s, "emergency", "Emergency number", true)?, "first_aid": self.optional(s, "first_aid", "First aid", None)?});
        let notes: Vec<String> = words(c, "notes")?.iter().enumerate().map(|(i, n)| self.tell(n, &format!("Note {}", i + 1), None)).collect();
        let office = &c["public_contact"];
        let office = if office.is_null() { Value::Null } else {
            only_keys(office, &["label", "value"])?;
            json!({"label": self.optional(office, "label", "Public contact label", None)?, "value": self.fact(office, "value", "Public contact", true)?})
        };
        let count = |key: &str, from: &Value| if c["day"][key].is_null() { Ok(from.as_u64().filter(|n| *n <= 9999)) } else { number(&c["day"], key, 1., 1., 9999.).map(|n| Some(n as u64)) };
        let company = self.optional(c, "company", "Company", None)?;
        Ok(json!({"kind": "call sheet", "copy": if self.private { "private" } else { "shared" }, "title": title, "company": company,
            "date": crate::date::iso(self.date), "date_long": long(self.date), "day": count("number", &self.day["number"])?, "days": count("of", &Value::Null)?,
            "times": times, "locations": locations, "weather": weather, "scenes": scenes, "cast": cast, "crew": crew, "safety": safety, "notes": notes,
            "public_contact": office, "still_needed": self.needed.iter().filter(|n| self.private || !own_detail(n)).collect::<Vec<_>>()}))
    }
}

/// What this copy must not show. Approval counts in a private copy too.
fn secrets(config: &Value, private: bool) -> Result<Secrets> {
    let mut out = Secrets::default();
    for c in list(config, "contacts")? {
        let approved = flag(c, "approved", false)?;
        let share = if !approved { Vec::new() } else if private { PRIVATE.map(String::from).to_vec() } else { words(c, "share")? };
        for key in PRIVATE.iter().filter(|k| !share.iter().any(|s| s == *k)) {
            match text(c, key)? {
                Some(v) if *key == "phone" => out.add_phone(v),
                Some(v) if *key == "address" => out.add_address(v),
                Some(v) => {
                    out.add(v);
                }
                None => {}
            }
        }
        // A full name waiting for approval stays out of notes too. One word could be anything.
        if !approved {
            if let Some(n) = text(c, "name")?.filter(|n| n.contains(char::is_whitespace)) {
                out.add(n);
            }
        }
    }
    for l in list(config, "locations")? {
        let approved = flag(l, "approved", false)?;
        if let Some(n) = text(l, "name")?.filter(|_| !approved) {
            out.add(n);
        }
        if !approved || flag(l, "private", false)? && !private {
            text(l, "address")?.into_iter().for_each(|a| out.add_address(a));
        }
    }
    Ok(out)
}

/// Settings without the values that this copy must not show.
fn without(all: &Value, private: bool, secrets: &Secrets, hide: &Secrets) -> Result<Value> {
    let mut all = all.clone();
    for c in all["config"]["contacts"].as_array_mut().into_iter().flatten() {
        let share = if private { Vec::new() } else { words(c, "share")? };
        for key in PRIVATE.iter().filter(|k| !private && !share.iter().any(|s| s == *k)) {
            if text(c, key)?.is_some() {
                c[*key] = LEFT_OUT.into();
            }
        }
    }
    secrets.mask(&mut all, LEFT_OUT);
    if !private {
        hide.mask(&mut all, HIDDEN);
    }
    Ok(all)
}

/// Each number and address in the finished view with the places it stands in, and where something was hidden.
struct Listed {
    found: Vec<(String, Vec<Value>)>,
    hidden: Vec<String>,
}

impl Listed {
    fn read(view: &Value) -> Self {
        let mut out = Listed { found: Vec::new(), hidden: Vec::new() };
        let mut view = view.clone();
        let asks = view["still_needed"].take();
        OWN.iter().for_each(|k| view[*k] = Value::Null);
        out.walk(&view, "");
        out.walk(&asks, "Still to confirm");
        out
    }

    fn walk(&mut self, v: &Value, at: &str) {
        match v {
            Value::String(s) => {
                if s.contains(HIDDEN) && !at.starts_with("Still") {
                    self.hidden.push(at.into());
                }
                for text in to_confirm(s) {
                    let place = json!({"where": at, "text": s});
                    match self.found.iter_mut().find(|f| f.0 == text) {
                        // These messages repeat names that are already on the list.
                        Some(_) if at.starts_with("Still") => {}
                        Some(f) => f.1.push(place),
                        None => self.found.push((text.into(), vec![place])),
                    }
                }
            }
            Value::Array(l) => l.iter().enumerate().for_each(|(i, x)| self.walk(x, &format!("{at} {}", i + 1))),
            Value::Object(m) => {
                let at = v["name"]["value"].as_str().map_or(at.to_string(), |n| format!("{at} ({n})"));
                for (k, x) in m {
                    let name = k.replace('_', " ");
                    let below = if k == "value" { at.clone() } else if at.is_empty() { name[..1].to_uppercase() + &name[1..] } else { format!("{at}, {name}") };
                    self.walk(x, &below);
                }
            }
            _ => {}
        }
    }
}

pub fn run(output: &Path, config: &Value) -> Result<Value> {
    let secrets = secrets(config, false)?;
    let mut hide = Secrets::default();
    for h in words(&config["public"], "hide")? {
        if !hide.add_hidden(&h) {
            return Err("One of the texts to hide is too short or too common to find. Copy it from the list.".into());
        }
    }
    // An error may repeat what was typed, in any field.
    make(output, config, &secrets, &hide).map_err(|e| hide.cut(&secrets.cut(&e, LEFT_OUT), HIDDEN))
}

fn make(output: &Path, config: &Value, shared: &Secrets, hide: &Secrets) -> Result<Value> {
    only_keys(config, &["title", "company", "day", "date", "times", "schedule", "scenes", "locations", "contacts", "safety", "weather", "notes", "public_contact", "clock", "include_private", "public"])?;
    for (key, keys) in [("times", &["approved", "call", "first_shot", "meal", "wrap", "sunrise", "sunset"][..]), ("day", &["number", "of"]), ("public", &["keep", "hide"])] {
        if !config[key].is_null() {
            only_keys(&config[key], keys)?;
        }
    }
    let keep = words(&config["public"], "keep")?;
    let date = parse(text(config, "date")?.ok_or("Choose the date of this call sheet")?)?;
    let want = crate::date::iso(date);
    let mut day = Value::Null;
    let mut conflicts: Vec<Value> = Vec::new();
    if !config["schedule"].is_null() {
        let schedule = linked(&config["schedule"])?;
        day = list(&schedule, "days")?.iter().find(|d| d["date"] == want.as_str()).cloned().ok_or(format!("The schedule has no shooting day on {want}"))?;
        let on_day: Vec<&Value> = list(&day, "scenes")?.iter().map(|s| &s["scene"]).collect();
        let today = |c: &&Value| list(c, "scenes").is_ok_and(|s| s.iter().any(|x| on_day.contains(&x))) || c["date"] == want.as_str();
        conflicts = list(&schedule, "conflicts")?.iter().filter(today).map(|c| c["message"].as_str().unwrap_or("").into()).collect();
    }
    let twelve = match &config["clock"] {
        Value::Null => true,
        v if v == 12 || v == "12" => true,
        v if v == 24 || v == "24" => false,
        _ => return Err("clock must be 12 or 24".into()),
    };
    let links = Links::find(config, &day)?;
    let mut all = json!({"config": config, "plan": day, "conflicts": conflicts});
    all["config"]["schedule"] = Value::Null;
    let times_approved = flag(&config["times"], "approved", false)?;
    let view = |private: bool, secrets: &Secrets| {
        let all = without(&all, private, secrets, hide)?;
        let mut sheet = Sheet { config: &all["config"], date, twelve, times_approved, day: &all["plan"], links: &links, private, needed: Vec::new() };
        Ok::<_, String>((sheet.view()?, sheet.needed, all["conflicts"].clone()))
    };
    let (sheet, mut needed, conflicts) = view(false, shared)?;
    let listed = Listed::read(&sheet);
    let confirmed = listed.found.iter().all(|f| keep.contains(&f.0));
    let items: Vec<Value> = listed.found.iter().map(|(t, places)| json!({"text": t, "places": places, "choice": keep.contains(t).then_some("keep")})).collect();
    let mut files = json!({});
    if confirmed {
        let name = format!("call-sheet-{want}{}", slug(sheet["title"]["value"].as_str().unwrap_or("")));
        let mut write = |key: &str, stem: String, view: &Value| {
            let (html, data) = (output.join(format!("{stem}.html")), output.join(format!("{stem}.json")));
            save(&html, page::html(view))?;
            save(&data, serde_json::to_string_pretty(view).map_err(|e| e.to_string())?)?;
            files[key] = json!({"page": html, "data": data});
            Ok::<_, String>(())
        };
        // Both are made before either is written, so a mistake leaves no file behind.
        let own = flag(config, "include_private", false)?.then(|| view(true, &secrets(config, true)?)).transpose()?;
        write("shared_copy", name.clone(), &sheet)?;
        if let Some((sheet, ..)) = own {
            write("private_copy", format!("PRIVATE-{name}"), &sheet)?;
        }
    } else {
        needed.push(json!({"what": LIST_TITLE, "who": null, "state": "confirm", "message": "Keep or hide each number and contact on the list. The call sheet is made after that"}));
    }
    let ready = needed.iter().all(own_detail);
    Ok(json!({"preset": "call-sheet", "date": want, "shared_copy": files["shared_copy"], "private_copy": files["private_copy"], "ready": ready, "still_needed": needed,
        "confirm": {"title": LIST_TITLE, "confirmed": confirmed, "items": items, "hidden": listed.hidden}, "schedule_conflicts": conflicts, "review_required": true}))
}
