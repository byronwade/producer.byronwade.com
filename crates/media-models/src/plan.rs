//! From a shot request to the exact request a service gets, its price, and what the person reviews.
use crate::{
    pictures::{self, Picture},
    plugin::{aspect_value, Aspects, Call, Loaded, Mode, Model, Per, Plugin, Price, SendAs, Sound, SIZES},
    request::Request,
    rows,
    template::Fill,
    util::{digest, problem, show_money, Money, Problem, Result},
};
use chrono::{DateTime, NaiveDate, Utc};
use serde_json::{json, Map, Value};

/// Studio's name for itself at ComfyUI.
pub const CLIENT: &str = "producer";

/// One POST to ComfyUI, as it is shown and as it is sent.
pub struct Post {
    pub path: &'static str,
    pub kind: String,
    pub body: Vec<u8>,
}

pub struct Sent {
    /// `first_frame`, `last_frame` or `reference`.
    pub which: &'static str,
    pub n: usize,
    pub sha256: String,
    pub picture: Picture,
}

impl Sent {
    /// Its name at ComfyUI, which says what is in it.
    pub fn file(&self) -> String {
        format!("producer-{}.{}", &crate::util::sha(&self.picture.bytes)[..16], self.picture.kind)
    }
}

/// Everything needed to send one shot, already checked.
pub struct Plan {
    pub loaded: Loaded,
    pub model: usize,
    pub mode: usize,
    pub values: Map<String, Value>,
    pub tags: Vec<String>,
    pub pictures: Vec<Sent>,
    pub permissions: Value,
    pub cost: Option<(Money, String)>,
    pub made: Value,
    /// Where ComfyUI listens.
    pub port: u16,
}

/// How pictures appear in a body.
#[derive(Clone, Copy, PartialEq)]
pub enum Show {
    /// As the service gets them.
    Real,
    /// Name and size, for the person.
    Named,
    /// As `Named`, under a name that Studio made up for this request, so that nothing in a plugin can look like it.
    Marked,
    /// Their hash, for the quote's digest.
    Hashed,
}

impl Plan {
    pub fn model(&self) -> &Model {
        &self.loaded.plugin.models[self.model]
    }

    pub fn mode(&self) -> &Mode {
        &self.model().modes[self.mode]
    }

    pub fn body(&self, show: Show) -> Result<Value> {
        let send_as = self.mode().pictures.as_ref().map(|p| p.send_as);
        let picture = |which: &str, n: usize| match self.pictures.iter().find(|p| p.which == which && p.n == n) {
            None => Value::Null,
            Some(p) => match show {
                Show::Real => p.picture.base64(send_as == Some(SendAs::DataUri)).into(),
                Show::Named => format!("[{}, {} bytes]", self.name(p), p.picture.bytes.len()).into(),
                Show::Marked => json!({(self.mark()): format!("{}, {} bytes", self.name(p), p.picture.bytes.len())}),
                Show::Hashed => json!([p.sha256, crate::util::sha(&p.picture.bytes)]),
            },
        };
        match &self.mode().submit {
            Some(s) => Fill { values: &self.values, tags: &self.tags, picture: &picture }.fill(&s.body),
            None => self.workflow(),
        }
    }

    /// The random number of this quote. A plugin cannot know it, and nothing is filled into the name of a field.
    fn mark(&self) -> &str {
        self.values["client_id"].as_str().unwrap_or("")
    }

    pub fn headers(&self) -> Map<String, Value> {
        self.loaded.plugin.headers(false).into_iter().map(|(k, v)| (k, v.into())).collect()
    }

    pub fn comfy(&self, path: &str) -> crate::net::Url {
        crate::net::Url { https: false, host: "127.0.0.1".into(), port: self.port, path: path.into() }
    }

    /// Hand a picture to ComfyUI.
    pub fn upload(&self, p: &Sent) -> Post {
        const MARK: &str = "producer-7f3a1c5e9b2d4860";
        let mut body = format!("--{MARK}\r\nContent-Disposition: form-data; name=\"overwrite\"\r\n\r\ntrue\r\n--{MARK}\r\nContent-Disposition: form-data; name=\"image\"; filename=\"{}\"\r\nContent-Type: {}\r\n\r\n", p.file(), p.picture.mime()).into_bytes();
        body.extend(&p.picture.bytes);
        body.extend(format!("\r\n--{MARK}--\r\n").bytes());
        Post { path: "/upload/image", kind: format!("multipart/form-data; boundary={MARK}"), body }
    }

    /// The workflow with this shot in it. The quote already knows the number that the job will have.
    pub fn prompt(&self) -> Result<(Value, Post)> {
        let body = json!({"prompt": self.workflow()?, "client_id": CLIENT, "prompt_id": self.values["client_id"]});
        let post = Post { path: "/prompt", kind: "application/json".into(), body: body.to_string().into_bytes() };
        Ok((body, post))
    }

    fn shown_local(&self, post: &Post, body: Value, rows: Value) -> Value {
        let url = self.comfy(post.path);
        let headers: Map<String, Value> = crate::net::head_lines("POST", &url.name(), &[("Content-Type".into(), post.kind.clone())], None, post.body.len()).into_iter().map(|(k, v)| (k, v.into())).collect();
        json!({"method": "POST", "address": format!("http://{}{}", url.name(), url.path), "host": url.name(), "path": post.path, "query": {}, "headers": headers, "body": body,
            "rows": {"query": [], "headers": rows::headers(&headers, None), "body": rows}})
    }

    /// The whole request as it leaves, with a note in place of the key and a name in place of each picture, and what
    /// is sent before it: ComfyUI gets each picture first.
    fn shown(&self) -> Result<(Vec<Value>, Value)> {
        let (p, Some(s)) = (&self.loaded.plugin, &self.mode().submit) else {
            let before = self.pictures.iter().map(|p| {
                let note = format!("{}, {} bytes, named {}", self.name(p), p.picture.bytes.len(), p.file());
                self.shown_local(&self.upload(p), json!({"overwrite": "true", "image": format!("({note})")}), rows::template(&json!({"overwrite": "true", "image": {"$": note}})))
            }).collect();
            let (body, post) = self.prompt()?;
            let rows = rows::exact(&body);
            return Ok((before, self.shown_local(&post, body, rows)));
        };
        let call = Call { method: s.method, host: s.host.clone(), path: s.path.clone(), query: Map::new() };
        let url = crate::jobs::address(&self.loaded, &call, None)?;
        let long = self.body(Show::Real)?.to_string().len();
        let key = p.key_line();
        let key = key.as_ref().map(|k| k.0.as_str());
        let lines = crate::net::head_lines(s.method.text(), &url.name(), &p.headers(true), key, long);
        let headers: Map<String, Value> = lines.into_iter().map(|(k, v)| (k, v.into())).chain(p.key_line().map(|(k, v)| (k, v.into()))).collect();
        let scheme = if url.https { "https" } else { "http" };
        Ok((vec![], json!({"method": s.method.text(), "address": format!("{scheme}://{}{}", url.name(), url.path), "host": url.name(), "path": s.path, "query": {},
            "rows": {"query": [], "headers": rows::headers(&headers, key), "body": rows::marked(&self.body(Show::Marked)?, self.mark())}, "headers": headers, "body": self.body(Show::Named)?})))
    }

    fn name(&self, p: &Sent) -> String {
        match p.which {
            "first_frame" => "First frame".into(),
            "last_frame" => "Last frame".into(),
            _ => self.made["references"][p.n]["id"].as_str().unwrap_or("Picture").into(),
        }
    }

    /// The ComfyUI workflow with this shot's values in it.
    fn workflow(&self) -> Result<Value> {
        let picture = |which: &str| self.pictures.iter().find(|p| p.which == which).map_or(Value::Null, |p| p.file().into());
        let w = self.mode().workflow.as_ref().ok_or_else(|| problem("failed", "This way has no workflow."))?;
        let mut flow: Value = serde_json::from_slice(&self.loaded.files[&w.file]).map_err(|e| e.to_string())?;
        for s in &w.set {
            let v = match s.value.as_str() {
                "frames" => {
                    let seconds = self.values["seconds"].as_f64().unwrap_or(0.);
                    let (step, plus) = (s.multiple.unwrap_or(1), s.plus.unwrap_or(0));
                    let want = (seconds * s.fps.unwrap_or(24.) - 1e-6).ceil().max(1.) as u64;
                    (want.saturating_sub(plus).div_ceil(step) * step + plus).into()
                }
                name if name.ends_with("_frame") => self.values.get(name).map_or(Value::Null, |_| picture(name)),
                name => self.values.get(name).cloned().unwrap_or_default(),
            };
            if !v.is_null() {
                flow[&s.node]["inputs"][&s.input] = v;
            }
        }
        Ok(flow)
    }

    /// What this shot costs with the prices and the charges of this moment.
    pub fn cost_now(&self, own: &Value, past: &[Value], now: DateTime<Utc>) -> Option<(Money, String)> {
        figure(&self.loaded.plugin, own, past, now, self.model(), self.mode(), &self.made["settings"]).1
    }

    /// What the approval covers. The same request always gives the same digest.
    pub fn digest(&self) -> Result<String> {
        let p = &self.loaded.plugin;
        let price = self.cost.as_ref().map(|(m, c)| json!([m.to_string(), c]));
        Ok(digest(&json!({"body": self.body(Show::Hashed)?, "hosts": if p.online() { json!(p.api_hosts) } else { json!([self.comfy("").name()]) }, "plugin": [p.id, self.loaded.digest],
            "model": self.model().id, "mode": self.mode().id, "price": price, "permissions": self.permissions})))
    }
}

/// What a quote needs from outside the request.
pub struct Ask<'a> {
    pub loaded: Loaded,
    /// The person's own prices for this plugin's models.
    pub own: &'a Value,
    /// What earlier clips of this plugin really cost: `{"model", "mode", "settings", "known", "currency"}`.
    pub past: &'a [Value],
    pub client_id: &'a str,
    pub random: u64,
    pub port: u16,
    pub now: DateTime<Utc>,
    /// Looks at the permission record. The flag says whether the clip will have sound.
    pub people: &'a dyn Fn(&Request, bool) -> Result<Value>,
}

fn words(list: &[String]) -> String {
    match list {
        [] => String::new(),
        [one] => one.clone(),
        [most @ .., last] => format!("{} or {last}", most.join(", ")),
    }
}

/// `1234567` as `1,234,567`.
fn count(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn no<T>(message: impl Into<String>) -> Result<T> {
    Err(problem("unsupported", message))
}

/// Which way of using the model fits the pictures this shot has.
fn choose(model: &Model, r: &Request) -> Result<usize> {
    let t = r.target.as_ref();
    let want = t.and_then(|t| t.mode.as_deref());
    let fits = |m: &Mode| m.makes == r.makes && m.accepts.first_frame.fits(r.first_frame.is_some()) && m.accepts.last_frame.fits(r.last_frame.is_some());
    let takes = |m: &Mode| {
        let frames = r.first_frame.iter().chain(&r.last_frame).count();
        m.accepts.references.min(m.pictures.as_ref().map_or(0, |p| p.max_total.saturating_sub(frames))).min(r.references.len())
    };
    // Equal on pictures: the way that can make the size and sound that were asked for, then the earliest.
    let score = |m: &Mode| {
        let size = t.and_then(|t| t.size.as_ref()).is_none_or(|s| m.sizes.contains(s));
        let sound = t.and_then(|t| t.sound).is_none_or(|s| m.sound == Sound::Choice || (m.sound == Sound::Always) == s);
        (takes(m), size, sound)
    };
    let mut best: Option<(usize, (usize, bool, bool))> = None;
    for (i, m) in model.modes.iter().enumerate().filter(|(_, m)| want.is_none_or(|w| w == m.id) && fits(m)) {
        if best.is_none_or(|b| score(m) > b.1) {
            best = Some((i, score(m)));
        }
    }
    match best {
        Some(b) => Ok(b.0),
        None => no(format!("{} cannot make this shot from the pictures it has.", model.name)),
    }
}

/// The price in Models, raised as far as an earlier clip of this model really cost more than its own price there. So a price that is
/// too low is wrong once and not every time.
fn figure(p: &Plugin, own: &Value, past: &[Value], now: DateTime<Utc>, model: &Model, mode: &Mode, settings: &Value) -> (Value, Option<(Money, String)>) {
    let (mut shown, cost) = price(p, own, now, model, mode, settings);
    let Some((listed, currency)) = cost else { return (shown, None) };
    let raised = past.iter().filter(|x| x["model"] == model.id && x["currency"] == currency).map(|x| {
        let real = x["known"].as_str().and_then(Money::stored).unwrap_or_default();
        let mode = model.modes.iter().find(|m| x["mode"] == m.id);
        let then = mode.and_then(|m| price(p, own, now, model, m, &x["settings"]).1).filter(|c| c.1 == currency).map_or(Money(0), |c| c.0);
        listed.times(real, then)
    });
    let most = raised.fold(listed, Money::max);
    if most > listed {
        shown["amount"] = json!(most.to_string());
        shown["how"] = json!(format!("{}, raised to {} because an earlier clip cost more than its price in Models", shown["how"].as_str().unwrap_or(""), show_money(most, &currency)));
    }
    (shown, Some((most, currency)))
}

/// The price as shown, and the amount. `settings` are the ones that the clip is made with.
fn price(p: &Plugin, own: &Value, now: DateTime<Utc>, model: &Model, mode: &Mode, settings: &Value) -> (Value, Option<(Money, String)>) {
    let (seconds, size, sound, options) = (settings["seconds"].as_f64(), settings["size"].as_str().unwrap_or(""), settings["sound"] == true, &settings["options"]);
    // What the price of this clip depends on, for the person who has to fill it in: "10 seconds at 720p".
    let varies = |k: &str| model.price_varies.iter().any(|v| v == k);
    let missing: Vec<String> = [seconds.filter(|_| varies("seconds")).map(|s| format!("{s} seconds")), varies("size").then(|| size.to_owned())].into_iter().flatten().collect();
    let unknown = || (if missing.is_empty() { json!({"known": false}) } else { json!({"known": false, "missing": missing.join(" at ")}) }, None);
    if !p.online() {
        return (json!({"known": true, "currency": "USD", "amount": "0.00", "how": "Runs on this computer", "checked": null, "source": "", "old": false}), None);
    }
    let own = &own[&model.id];
    let theirs = p.pricing.as_ref();
    let own_rows: Option<Vec<Price>> = serde_json::from_value(own["prices"].clone()).ok();
    let (rows, currency, checked, source) = match &own_rows {
        Some(rows) => (rows, own["currency"].as_str().unwrap_or("USD"), own["checked"].as_str().unwrap_or(""), ""),
        None => (&model.prices, theirs.map_or("USD", |p| &p.currency), theirs.map_or("", |p| &p.checked), theirs.map_or("", |p| &p.source)),
    };
    let value = |k: &str| match k {
        "size" => json!(size),
        "sound" => json!(sound),
        "mode" => json!(mode.id),
        other => options[other].clone(),
    };
    let fits = |r: &&Price| r.when.iter().all(|(k, v)| if k == "seconds" { v.as_f64() == seconds } else { value(k) == *v });
    // A price that does not say which length or size it is for can be too low, so it is no price here.
    let says_which = |r: &&Price| model.price_varies.iter().all(|k| r.when.contains_key(k));
    let Some(row) = rows.iter().find(|r| fits(r) && says_which(r)) else { return unknown() };
    let (mut total, mut how) = (Money(0), Vec::new());
    for c in &row.charges {
        let each = Money::parse(&c.amount).unwrap_or_default();
        let shown = show_money(each, currency);
        match (c.per, seconds) {
            (Per::OutputSecond, Some(s)) => {
                total = total + each.times_milli((s * 1000.).round() as i64);
                how.push(format!("{s} seconds at {shown}"));
            }
            (Per::OutputSecond, None) => return unknown(),
            (Per::Picture, _) => (total, how) = (total + each, [how, vec![format!("1 picture at {shown}")]].concat()),
            (Per::Request, _) => (total, how) = (total + each, [how, vec![format!("{shown} for the request")]].concat()),
        }
    }
    let old = NaiveDate::parse_from_str(checked, "%Y-%m-%d").map_or(true, |d| (now.date_naive() - d).num_days() > 30);
    let shown = json!({"known": true, "currency": currency, "amount": total.to_string(), "how": how.join(", and "), "checked": checked, "source": source, "old": old});
    (shown, Some((total, currency.to_owned())))
}

/// Replace `[[id]]` with the model's tag, or remove it with the space before it.
fn tag_text(text: &str, tag: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("[[") {
        let inside = &rest[at + 2..];
        match inside.find("]]").filter(|end| crate::util::is_id(&inside[..*end])) {
            Some(end) => {
                out.push_str(&rest[..at]);
                match tag(&inside[..end]) {
                    Some(t) => out.push_str(&t),
                    None if out.ends_with(' ') => drop(out.pop()),
                    None => {}
                }
                rest = &inside[end + 2..];
            }
            None => {
                out.push_str(&rest[..at + 2]);
                rest = inside;
            }
        }
    }
    out + rest
}

/// The plain settings in a body, for the review page.
fn settings(body: &Value, out: &mut Map<String, Value>, skip: &[&Value]) {
    for (k, v) in body.as_object().into_iter().flatten() {
        match v {
            Value::Object(_) => settings(v, out, skip),
            Value::Array(_) | Value::Null => {}
            _ if skip.contains(&v) => {}
            _ => drop(out.insert(k.clone(), v.clone())),
        }
    }
}

/// Fill in `quote` as far as possible, and list every reason not to send, most useful first.
pub fn make(ask: Ask, r: &Request, quote: &mut Value) -> (Option<Plan>, Vec<Problem>) {
    let mut stops = Vec::new();
    let plan = build(ask, r, quote, &mut stops).map_err(|e| stops.push(e)).ok();
    (plan, stops)
}

fn build(ask: Ask, r: &Request, quote: &mut Value, stops: &mut Vec<Problem>) -> Result<Plan> {
    let p = &ask.loaded.plugin;
    let t = r.target.as_ref();
    let mut warnings: Vec<String> = Vec::new();
    if let Some(w) = &r.waiting {
        stops.push(problem("waiting", w.message.clone()));
    }
    if let Some(trait_text) = r.parts.iter().flat_map(|x| &x.missing_traits).next() {
        stops.push(problem("missing_trait", format!("The text no longer says \"{trait_text}\". Put it back, or unlock that detail.")));
    }
    let at = t.and_then(|t| t.model.as_ref()).and_then(|id| p.models.iter().position(|m| m.id == *id)).ok_or_else(|| problem("unsupported", "Choose a model for this shot."))?;
    let model = &p.models[at];
    quote["model"] = json!(model.name);
    let mode_at = choose(model, r)?;
    let mode = &model.modes[mode_at];
    quote["mode"] = json!(mode.id);
    quote["mode_name"] = json!(mode.name);

    // Size, sound, shape, length and options.
    let size = match t.and_then(|t| t.size.clone()) {
        Some(s) if mode.sizes.contains(&s) => s,
        Some(s) => return no(format!("{} does not make {s} here. Choose {}.", model.name, words(&mode.sizes))),
        None => ["1080p", "720p"].iter().find_map(|w| mode.sizes.iter().find(|s| s == w)).unwrap_or(&mode.sizes[0]).clone(),
    };
    quote["size"] = json!(size);
    let wanted = t.and_then(|t| t.sound);
    let sound = match mode.sound {
        Sound::Never => false,
        Sound::Always => true,
        Sound::Choice => wanted.unwrap_or(false),
    };
    if wanted.is_some_and(|w| w != sound) {
        warnings.push(format!("{} {} sound here.", model.name, if sound { "always makes" } else { "does not make" }));
    }
    let shape = aspect_value(&r.aspect).ok_or_else(|| problem("unsupported", format!("\"{}\" is not a shape Studio knows.", r.aspect)))?;
    let aspect = match &mode.aspects {
        Aspects::List(l) if l.contains(&r.aspect) => r.aspect.clone(),
        Aspects::List(l) => {
            let far = |a: &String| (aspect_value(a).unwrap_or(1.) / shape).ln().abs();
            let near = l.iter().min_by(|a, b| far(a).total_cmp(&far(b))).cloned().unwrap_or_default();
            warnings.push(format!("{} cannot make {}. It will make {near}, and Edit will fit it to the frame.", model.name, r.aspect));
            near
        }
        Aspects::Picture(_) => r.aspect.clone(),
    };
    quote["aspect"] = json!(aspect);
    let seconds = match (&mode.seconds, r.seconds) {
        (None, _) => None,
        (Some(_), None) => return no("Say how long this shot is."),
        (Some(s), Some(want)) => Some(s.covering(want).ok_or_else(|| {
            problem("unsupported", format!("This shot is longer than the {} seconds {} can make. Split it, or extend a clip.", s.longest(), model.name))
        })?),
    };
    quote["seconds_made"] = json!(seconds.map(whole));
    let mut options = Map::new();
    let asked = t.map(|t| &t.options);
    for o in &mode.options {
        let v = asked.and_then(|a| a.get(&o.id)).unwrap_or(&o.default);
        if !o.takes(v) {
            return no(format!("\"{}\" cannot be {v}.", o.label));
        }
        options.insert(o.id.clone(), v.clone());
    }
    if let Some(k) = asked.and_then(|a| a.keys().find(|k| !options.contains_key(*k))) {
        match model.modes.iter().flat_map(|m| &m.options).find(|o| o.id == *k) {
            Some(o) => warnings.push(format!("\"{}\" does not apply here.", o.label)),
            None => return no(format!("{} has no setting named \"{k}\".", model.name)),
        }
    }
    let seed = mode.seed.then(|| t.and_then(|t| t.seed).unwrap_or(ask.random));
    if seed.is_some_and(|s| s > u32::MAX as u64) {
        return no("A seed is a whole number from 0 to 4294967295.");
    }
    quote["seed"] = json!(seed);
    let with = json!({"seconds": seconds.map(whole), "size": size, "aspect": aspect, "sound": sound, "options": options});
    let (cost, amount) = figure(p, ask.own, ask.past, ask.now, model, mode, &with);
    if cost["old"] == true {
        warnings.push("Check the price at the service. It was last checked more than 30 days ago.".into());
    }
    quote["cost"] = cost;

    // Pictures: frames first, then as many references as fit.
    let limits = mode.pictures.as_ref();
    let frames: Vec<_> = [("first_frame", "First frame", &r.first_frame), ("last_frame", "Last frame", &r.last_frame)]
        .into_iter().filter_map(|(which, name, f)| f.as_ref().map(|f| (which, name, f))).collect();
    let room = mode.accepts.references.min(limits.map_or(0, |l| l.max_total.saturating_sub(frames.len())));
    let (sends, out) = r.references.split_at(room.min(r.references.len()));
    quote["left_out"] = out.iter().map(|x| json!({"id": x.id, "name": x.name})).collect();
    let tag = |n: usize, text: &str| text.replace("{n}", &(n + 1).to_string());
    let tags: Vec<String> = (0..sends.len()).map(|n| mode.tag.as_ref().map_or(String::new(), |t| tag(n, &t.id))).collect();

    // The text.
    let mut prompt = r.parts.iter().map(|x| x.text.trim()).filter(|x| !x.is_empty()).collect::<Vec<_>>().join("\n");
    prompt = tag_text(&prompt, |id| {
        let n = sends.iter().position(|x| x.id == id)?;
        mode.tag.as_ref().map(|t| tag(n, &t.in_prompt))
    });
    let avoid = r.avoid.as_deref().map(str::trim).filter(|a| !a.is_empty());
    let own_avoid = crate::plugin::Plugin::takes_avoid(mode);
    if let (Some(a), false) = (avoid, own_avoid) {
        prompt += &format!("\nAvoid: {a}");
    }
    let long = prompt.encode_utf16().count();
    quote["leaves"]["text"] = json!(prompt);

    // People, before any picture is opened.
    let permissions = match (ask.people)(r, sound) {
        Ok(v) => v,
        Err(e) => {
            stops.push(e);
            Value::Null
        }
    };
    if prompt.trim().is_empty() {
        return no("Say what happens in this shot first.");
    }
    if long > mode.prompt_max {
        stops.push(problem("unsupported", format!("The text is {} characters. {} takes {}.", count(long), model.name, count(mode.prompt_max))));
    }
    if let Some(a) = avoid.filter(|a| own_avoid && a.encode_utf16().count() > mode.prompt_max.min(1000)) {
        stops.push(problem("unsupported", format!("The text to avoid is {} characters. Shorten it to 1,000.", count(a.encode_utf16().count()))));
    }

    let mut files = Vec::new();
    let mut shown = Vec::new();
    let all = frames.iter().map(|(which, name, f)| (*which, 0, *name, *which, &f.path, &f.sha256))
        .chain(sends.iter().enumerate().map(|(n, x)| ("reference", n, x.name.as_str(), x.role.as_str(), &x.path, &x.sha256)));
    for (which, n, name, role, path, sha256) in all {
        let Some(limits) = limits else { return no(format!("{} takes no pictures here.", model.name)) };
        let picture = pictures::load(path, sha256, name, limits)?;
        shown.push(json!({"name": name, "role": role, "path": path, "bytes": picture.bytes.len(), "sha256": sha256}));
        files.push(Sent { which, n, sha256: sha256.clone(), picture });
    }
    quote["leaves"]["pictures"] = shown.into();
    if matches!(mode.aspects, Aspects::Picture(_)) {
        if let Some([w, h]) = files.first().map(|f| f.picture.size) {
            if (w as f64 / h as f64 / shape).ln().abs() > 0.03 {
                warnings.push("The clip takes the shape of your picture, and Edit will fit it to the frame.".into());
            }
        }
    }

    let mut values = Map::new();
    let mut set = |k: &str, v: Value| drop(values.insert(k.into(), v));
    set("prompt", json!(prompt));
    set("avoid", json!(avoid));
    set("seconds", json!(seconds.map(whole)));
    set("size", json!(size));
    set("aspect", json!(aspect));
    set("sound", json!(sound));
    set("seed", json!(seed));
    set("client_id", json!(ask.client_id));
    options.iter().for_each(|(k, v)| set(&format!("option.{k}"), v.clone()));
    frames.iter().for_each(|(which, ..)| set(which, json!(true)));
    if !p.online() {
        let real = match (&mode.aspects, files.first()) {
            (Aspects::Picture(_), Some(f)) => f.picture.size[0] as f64 / f.picture.size[1] as f64,
            _ => aspect_value(&aspect).unwrap_or(1.),
        };
        let short = SIZES.iter().find(|s| s.0 == size).map_or(480, |s| s.1) as f64;
        let near = |n: f64| ((n / 16.).round() * 16.).max(16.) as u64;
        set("width", json!(near(short * real.max(1.))));
        set("height", json!(near(short * (1. / real).max(1.))));
    }

    let frame = |f: &Option<crate::request::Frame>| f.as_ref().map(|f| json!({"sha256": f.sha256}));
    let made = json!({
        "by": "connection", "connection": p.id, "plugin_version": p.version, "plugin_digest": ask.loaded.digest, "model": model.id, "mode": mode.id, "seed": seed,
        "settings": with, "prompt": prompt, "parts": r.parts,
        "references": sends.iter().map(|x| json!({"id": x.id, "sha256": x.sha256, "role": x.role})).collect::<Vec<_>>(),
        "first_frame": frame(&r.first_frame), "last_frame": frame(&r.last_frame), "permissions": permissions, "job": null, "task_id": null,
        "seconds_taken": null, "cost": null, "stand_in": p.stand_in,
    });
    let no_price = amount.is_none() && p.online();
    let name = model.name.clone();
    let plan = Plan { model: at, mode: mode_at, values, tags, pictures: files, permissions, cost: amount, made, loaded: ask.loaded, port: ask.port };
    let body = plan.body(Show::Named)?;
    let l = &mut quote["leaves"];
    if plan.mode().submit.is_some() {
        let mut plain = Map::new();
        let (text, id) = (json!(plan.values["prompt"]), json!(ask.client_id));
        settings(&body, &mut plain, &[&text, &id]);
        l["settings"] = plain.into();
        l["to"] = json!(plan.loaded.plugin.key_hosts());
        l["also"] = json!("Your key, in the sign-in header. The service also sees your internet address.");
    } else {
        l["settings"] = plan.made["settings"].clone();
    }
    let (before, request) = plan.shown()?;
    (l["before"], l["request"]) = (before.into(), request);
    quote["warnings"] = json!(warnings);
    if no_price {
        stops.push(problem("price_unknown", match quote["cost"]["missing"].as_str() {
            Some(m) => format!("The price of {name} is incomplete. Enter what {m} costs in Models."),
            None => format!("Studio does not know what {name} costs. Enter the price in Models."),
        }));
    }
    Ok(plan)
}

/// A whole number without a decimal point.
fn whole(s: f64) -> Value {
    if s.fract() == 0. { json!(s as i64) } else { json!(s) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_in_text() {
        let t = |id: &str| (id == "mara-front").then(|| "@image_1".to_string());
        assert_eq!(tag_text("Mara [[mara-front]]: old. Lamp [[lamp]], [[not an id]] [[", t), "Mara @image_1: old. Lamp, [[not an id]] [[");
        assert_eq!(count(1234567) + " " + &count(999), "1,234,567 999");
        assert_eq!(words(&["a".into(), "b".into(), "c".into()]), "a, b or c");
    }
}
