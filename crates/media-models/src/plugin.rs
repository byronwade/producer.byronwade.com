//! plugin.json: what it may say, and what Studio refuses. A plugin is data. Nothing in it ever runs.
use crate::{
    rows::{self, Read},
    template,
    util::{digest, is_currency, is_id, problem, sha, Money, Result},
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::{
    collections::{BTreeMap, HashSet},
    path::Path,
};

type Check = std::result::Result<(), String>;

#[derive(Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Plugin {
    pub format: String,
    pub id: String,
    pub version: String,
    #[serde(rename = "type")]
    pub kind: Kind,
    pub name: String,
    pub maker: String,
    pub about: String,
    #[serde(default)]
    pub links: Links,
    #[serde(default)]
    pub api_hosts: Vec<String>,
    #[serde(default)]
    pub file_hosts: Vec<String>,
    #[serde(default)]
    pub sign_in: Option<SignIn>,
    #[serde(default)]
    pub pricing: Option<Pricing>,
    #[serde(default)]
    pub unconfirmed: Vec<String>,
    pub models: Vec<Model>,
    #[serde(default)]
    pub calls: Option<Calls>,
    #[serde(default)]
    pub errors: Option<Errors>,
    #[serde(default)]
    pub stand_in: bool,
}

#[derive(Deserialize, Serialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Online,
    Comfyui,
}

#[derive(Deserialize, Serialize, Clone, Default)]
#[serde(deny_unknown_fields, default)]
pub struct Links {
    pub docs: Option<String>,
    pub get_key: Option<String>,
    pub terms: Option<String>,
    pub privacy: Option<String>,
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(tag = "type", rename_all = "lowercase", deny_unknown_fields)]
pub enum SignIn {
    Bearer { label: String },
    Header { name: String, label: String },
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Pricing {
    pub currency: String,
    pub checked: String,
    pub source: String,
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Model {
    pub id: String,
    pub name: String,
    pub license: License,
    #[serde(default)]
    pub prices: Vec<Price>,
    /// `seconds` or `size` when the service's rate for a second changes with it. A price that does not say so is pointed out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub price_varies: Vec<String>,
    pub modes: Vec<Mode>,
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct License {
    pub name: String,
    pub url: String,
    pub commercial: Commercial,
}

#[derive(Deserialize, Serialize, Clone, Copy)]
#[serde(rename_all = "lowercase")]
pub enum Commercial {
    Yes,
    No,
    Check,
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Price {
    pub when: BTreeMap<String, Value>,
    pub charges: Vec<Charge>,
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Charge {
    pub per: Per,
    pub amount: String,
}

#[derive(Deserialize, Serialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Per {
    OutputSecond,
    Picture,
    Request,
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Mode {
    pub id: String,
    pub name: String,
    pub makes: Makes,
    pub accepts: Accepts,
    pub prompt_max: usize,
    pub seconds: Option<Seconds>,
    pub sizes: Vec<String>,
    pub aspects: Aspects,
    pub sound: Sound,
    #[serde(default)]
    pub seed: bool,
    #[serde(default)]
    pub options: Vec<Choice>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pictures: Option<Pictures>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<Tag>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub submit: Option<Submit>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow: Option<Workflow>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub needs_files: Vec<String>,
}

#[derive(Deserialize, Serialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Makes {
    Video,
    Picture,
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Accepts {
    pub first_frame: Need,
    pub last_frame: Need,
    pub references: usize,
}

#[derive(Deserialize, Serialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Need {
    No,
    Optional,
    Required,
}

impl Need {
    pub fn fits(self, given: bool) -> bool {
        match self {
            Need::No => !given,
            Need::Optional => true,
            Need::Required => given,
        }
    }
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(untagged)]
pub enum Seconds {
    List(Vec<f64>),
    Range(Range),
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Range {
    pub min: f64,
    pub max: f64,
    pub step: f64,
}

impl Seconds {
    pub fn longest(&self) -> f64 {
        match self {
            Seconds::List(l) => l.iter().copied().fold(0., f64::max),
            Seconds::Range(r) => r.max,
        }
    }

    /// The shortest length the model makes that covers `wanted`.
    pub fn covering(&self, wanted: f64) -> Option<f64> {
        match self {
            Seconds::List(l) => l.iter().copied().filter(|s| *s >= wanted - 1e-6).min_by(f64::total_cmp),
            Seconds::Range(r) => {
                let steps = ((wanted - r.min) / r.step - 1e-6).ceil().max(0.);
                let s = ((r.min + steps * r.step) * 1000.).round() / 1000.;
                (s <= r.max + 1e-6).then_some(s)
            }
        }
    }
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(untagged)]
pub enum Aspects {
    List(Vec<String>),
    /// Only `"first_frame"`.
    Picture(String),
}

#[derive(Deserialize, Serialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Sound {
    Never,
    Always,
    Choice,
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Choice {
    pub id: String,
    pub label: String,
    #[serde(rename = "type")]
    pub kind: ChoiceKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub choices: Option<Vec<Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    pub default: Value,
}

#[derive(Deserialize, Serialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum ChoiceKind {
    Choice,
    Number,
    Switch,
}

impl Choice {
    pub fn takes(&self, v: &Value) -> bool {
        match self.kind {
            ChoiceKind::Choice => self.choices.iter().flatten().any(|c| c == v),
            ChoiceKind::Switch => v.is_boolean(),
            ChoiceKind::Number => v.as_f64().is_some_and(|n| self.min.is_none_or(|m| n >= m) && self.max.is_none_or(|m| n <= m)),
        }
    }
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Pictures {
    pub send_as: SendAs,
    pub types: Vec<String>,
    pub max_mb: f64,
    pub min_side: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_side: Option<u32>,
    pub aspect_min: f64,
    pub aspect_max: f64,
    pub max_total: usize,
}

#[derive(Deserialize, Serialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum SendAs {
    Base64,
    DataUri,
    Upload,
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Tag {
    pub id: String,
    pub in_prompt: String,
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Submit {
    pub method: Method,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    pub path: String,
    pub body: Value,
}

#[derive(Deserialize, Serialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "UPPERCASE")]
pub enum Method {
    Get,
    Post,
    Put,
    Delete,
}

impl Method {
    pub fn text(self) -> &'static str {
        match self {
            Method::Get => "GET",
            Method::Post => "POST",
            Method::Put => "PUT",
            Method::Delete => "DELETE",
        }
    }
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Workflow {
    pub file: String,
    pub output: String,
    pub set: Vec<Set>,
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Set {
    pub node: String,
    pub input: String,
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fps: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub multiple: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plus: Option<u64>,
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Calls {
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    #[serde(default)]
    pub good: Vec<Good>,
    pub submitted: Submitted,
    pub test: Option<Call>,
    pub find: Option<Find>,
    pub check: StatusCheck,
    pub cancel: Option<Call>,
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Good {
    pub at: String,
    pub is: Vec<Value>,
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Submitted {
    pub task_id: String,
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Call {
    pub method: Method,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    pub path: String,
    #[serde(default)]
    pub query: Map<String, Value>,
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Find {
    pub method: Method,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    pub path: String,
    #[serde(default)]
    pub query: Map<String, Value>,
    pub task_id: String,
}

impl Find {
    pub fn call(&self) -> Call {
        Call { method: self.method, host: self.host.clone(), path: self.path.clone(), query: self.query.clone() }
    }
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct StatusCheck {
    pub method: Method,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    pub path: String,
    #[serde(default)]
    pub query: Map<String, Value>,
    pub every_seconds: u64,
    pub give_up_minutes: u64,
    pub state: String,
    pub states: BTreeMap<String, Phase>,
    pub progress: Option<String>,
    pub result: Found,
    pub charged: Option<Charged>,
    pub failure: Failure,
}

impl StatusCheck {
    pub fn call(&self) -> Call {
        Call { method: self.method, host: self.host.clone(), path: self.path.clone(), query: self.query.clone() }
    }
}

#[derive(Deserialize, Serialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    Waiting,
    Running,
    Finished,
    Failed,
    Cancelled,
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Found {
    pub at: String,
    #[serde(default, rename = "where")]
    pub only: Map<String, Value>,
    pub url: String,
    /// What to say when a finished clip's location holds null, at a service that empties it after a while.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gone: Option<String>,
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Charged {
    pub at: String,
    /// Only rows with these values are money, at a service that lists other units there too. Studio asks about the others.
    #[serde(default, rename = "where", skip_serializing_if = "Map::is_empty")]
    pub only: Map<String, Value>,
    pub amount: String,
    /// Where the currency is, for a charge in money.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub currency: Option<String>,
    /// What the service counts in, such as `credits`, when it does not give money. Studio shows it and asks for the amount.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    /// The service can settle the bill after the clip ended. Until then the amount is null, which does not mean free.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub settles_later: bool,
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Failure {
    pub code: Option<String>,
    pub message: Option<String>,
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Errors {
    pub code: Option<String>,
    pub message: Option<String>,
    #[serde(default)]
    pub list: Vec<ErrorRow>,
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct ErrorRow {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub code: Vec<Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub http: Vec<u16>,
    pub kind: ErrorKind,
    pub say: String,
}

#[derive(Deserialize, Serialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    KeyRefused,
    NoAccess,
    NoCredit,
    BadRequest,
    Content,
    Busy,
    ServiceDown,
    Failed,
}

impl ErrorKind {
    pub fn code(self) -> &'static str {
        match self {
            ErrorKind::KeyRefused => "key_refused",
            ErrorKind::NoAccess => "no_access",
            ErrorKind::NoCredit => "no_credit",
            ErrorKind::BadRequest => "bad_request",
            ErrorKind::Content => "content",
            ErrorKind::Busy => "busy",
            ErrorKind::ServiceDown => "service_down",
            ErrorKind::Failed => "failed",
        }
    }
}

pub const SIZES: [(&str, u32); 5] = [("480p", 480), ("720p", 720), ("1080p", 1080), ("1440p", 1440), ("4k", 2160)];

pub fn aspect_value(text: &str) -> Option<f64> {
    let (w, h) = text.split_once(':')?;
    let n = |s: &str| s.parse::<u16>().ok().filter(|n| *n > 0 && s.bytes().all(|b| b.is_ascii_digit())).map(f64::from);
    Some(n(w)? / n(h)?)
}

// ------------------------------------------------------------------ Hosts

/// Anyone can put a file on these, so a wildcard here would trust everyone.
const SHARED: &[&str] = &[
    "amazonaws.com", "amazonaws.com.cn", "cloudfront.net", "googleapis.com", "googleusercontent.com", "appspot.com", "web.app", "firebaseapp.com", "run.app",
    "windows.net", "azureedge.net", "azurefd.net", "azurewebsites.net", "azure.com", "cloudapp.net", "r2.dev", "workers.dev", "pages.dev", "cloudflarestorage.com",
    "github.io", "githubusercontent.com", "gitlab.io", "vercel.app", "netlify.app", "herokuapp.com", "onrender.com", "fly.dev", "railway.app", "deno.dev",
    "fastly.net", "akamaized.net", "akamaihd.net", "akamai.net", "edgekey.net", "edgesuite.net", "b-cdn.net", "cdn77.org", "jsdelivr.net", "backblazeb2.com",
    "wasabisys.com", "digitaloceanspaces.com", "ondigitalocean.app", "linodeobjects.com", "myqcloud.com", "aliyuncs.com", "bcebos.com", "myhuaweicloud.com",
    "supabase.co", "ngrok.io", "ngrok.app", "ngrok-free.app", "trycloudflare.com", "loca.lt", "dropboxusercontent.com", "blogspot.com",
    "ngrok.dev", "ngrok-free.dev", "ngrok.pizza", "duckdns.org", "ddns.net", "hopto.org", "zapto.org", "sytes.net", "no-ip.org", "dynu.net", "freeddns.org", "mooo.com",
    "nip.io", "sslip.io", "lhr.life", "serveo.net", "localhost.run", "surge.sh", "glitch.me", "replit.app", "replit.dev", "repl.co", "lovable.app", "bolt.host", "base44.app",
    "hf.space", "gradio.live", "streamlit.app", "modal.run", "firebasestorage.app", "volces.com", "ivolces.com", "bytepluses.com", "yandexcloud.net", "oraclecloud.com",
    "scw.cloud", "ovh.net", "vultrobjects.com", "your-objectstorage.com", "tigris.dev", "storage.dev", "idrivee2.com", "convex.cloud", "convex.site", "koyeb.app",
    "zeabur.app", "csb.app", "stackblitz.io", "webcontainer.io", "pythonanywhere.com", "webflow.io", "wixsite.com", "weebly.com", "wordpress.com", "myshopify.com",
    "framer.app", "framer.website", "notion.site", "ipfs.io", "dweb.link", "arweave.net",
];

/// Under .jp anyone can register below a prefecture or one of these cities, as in example.tokyo.jp.
const JAPAN: &[&str] = &[
    "aichi", "akita", "aomori", "chiba", "ehime", "fukui", "fukuoka", "fukushima", "gifu", "gunma", "hiroshima", "hokkaido", "hyogo", "ibaraki", "ishikawa", "iwate", "kagawa",
    "kagoshima", "kanagawa", "kochi", "kumamoto", "kyoto", "mie", "miyagi", "miyazaki", "nagano", "nagasaki", "nara", "niigata", "oita", "okayama", "okinawa", "osaka", "saga",
    "saitama", "shiga", "shimane", "shizuoka", "tochigi", "tokushima", "tokyo", "tottori", "toyama", "wakayama", "yamagata", "yamaguchi", "yamanashi", "kawasaki", "kitakyushu",
    "kobe", "nagoya", "sapporo", "sendai", "yokohama",
];

/// An exact public host name: lowercase, two labels or more, and no address, port or look-alike spelling.
pub fn host_ok(host: &str) -> bool {
    let labels: Vec<&str> = host.split('.').collect();
    let label = |l: &&str| {
        let b = l.as_bytes();
        (1..=63).contains(&b.len()) && b[0] != b'-' && b[b.len() - 1] != b'-' && !l.starts_with("xn--")
            && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
    };
    let last = labels.last().copied().unwrap_or("");
    host.len() <= 253 && labels.len() >= 2 && labels.iter().all(label) && last.bytes().all(|b| b.is_ascii_lowercase()) && last.len() >= 2
        && !["localhost", "local", "internal", "lan", "home", "corp", "localdomain", "arpa"].contains(&last)
}

fn wildcard_ok(base: &str) -> bool {
    let labels: Vec<&str> = base.split('.').collect();
    // co.uk, com.au, or.jp and the like: a short second name under a country name belongs to everyone.
    let suffix = labels.len() == 2 && labels[1].len() == 2 && (labels[0].len() <= 4 || labels[1] == "jp" && JAPAN.contains(&labels[0]));
    host_ok(base) && !suffix && !SHARED.iter().any(|s| base == *s || base.ends_with(&format!(".{s}")))
}

/// A stand-in for tests: only this computer, only with a port.
pub fn stand_in_host(host: &str) -> bool {
    host.strip_prefix("127.0.0.1:").is_some_and(|p| p.parse::<u16>().is_ok_and(|n| n > 0 && n.to_string() == p))
}

pub fn host_matches(pattern: &str, host: &str) -> bool {
    match pattern.strip_prefix("*.") {
        Some(base) => host.strip_suffix(base).is_some_and(|h| h.len() > 1 && h.ends_with('.')),
        None => pattern == host,
    }
}

// ------------------------------------------------------------------ Checks

fn need(ok: bool, message: impl FnOnce() -> String) -> Check {
    if ok { Ok(()) } else { Err(message()) }
}

fn plain(what: &str, text: &str, max: usize) -> Check {
    need(!text.trim().is_empty() && text.chars().count() <= max && !text.chars().any(char::is_control), || format!("{what} must be plain text up to {max} characters"))
}

fn link(what: &str, url: &str) -> Check {
    let host = url.strip_prefix("https://").map(|r| r.split(['/', '?', '#']).next().unwrap_or(""));
    need(url.len() <= 500 && url.bytes().all(|b| b.is_ascii_graphic()) && host.is_some_and(host_ok), || format!("{what} must be a plain https address"))
}

fn pointer(what: &str, p: &str) -> Check {
    need((p.is_empty() || p.starts_with('/')) && p.len() <= 200, || format!("{what} must be a location such as /data/id"))
}

fn path_ok(p: &str, task: bool) -> Check {
    let clean = p.replace("{task_id}", "");
    let fine = p.starts_with('/') && !p.starts_with("//") && p.len() <= 300 && !p.split('/').any(|s| s == ".." || s == ".")
        && clean.bytes().all(|b| b.is_ascii_alphanumeric() || b"/-._~".contains(&b)) && (task || clean == p);
    need(fine, || format!("the path \"{p}\" is not one Studio can use here"))
}

fn unique<'a>(what: &str, ids: impl Iterator<Item = &'a str>) -> Check {
    let mut seen = HashSet::new();
    for id in ids {
        need(is_id(id), || format!("\"{id}\" is not a valid ID for {what}. Use small letters, digits and hyphens"))?;
        need(seen.insert(id), || format!("{what} \"{id}\" is listed twice"))?;
    }
    Ok(())
}

pub fn check_prices(prices: &[Price], options: &HashSet<&str>) -> Check {
    for row in prices {
        need(!row.charges.is_empty(), || "a price has no charges".into())?;
        for (k, v) in &row.when {
            let ok = match k.as_str() {
                "size" => v.as_str().is_some_and(|s| SIZES.iter().any(|x| x.0 == s)),
                "sound" => v.is_boolean(),
                "mode" => v.is_string(),
                "seconds" => v.as_f64().is_some_and(|s| s > 0. && s <= 3600.),
                other => options.contains(other) && !v.is_object() && !v.is_array(),
            };
            need(ok, || format!("a price cannot depend on \"{k}\" being {v}"))?;
        }
        for c in &row.charges {
            need(Money::parse(&c.amount).is_some(), || format!("\"{}\" is not an amount such as 0.235", c.amount))?;
        }
    }
    Ok(())
}

impl Plugin {
    /// Where this plugin finds what a clip cost, for the person.
    pub fn bills_in_words(&self) -> Option<String> {
        let mut said = match self.calls.as_ref()?.check.charged.as_ref() {
            None => "The plugin does not say where the service puts a bill, so your estimate counts.".into(),
            Some(c) => {
                let place = format!("The plugin finds the bill at {}", c.at);
                let money: Vec<String> = c.only.iter().map(|(k, v)| format!("{k} \"{}\"", v.as_str().unwrap_or(""))).collect();
                let place = match &c.unit {
                    Some(unit) => format!("{place}, in {unit}. Studio asks you what that costs."),
                    None if money.is_empty() => format!("{place}."),
                    None => format!("{place}. Only rows with {} are money there. Studio asks you about the others.", money.join(" and ")),
                };
                if c.settles_later { format!("{place} The bill can come after the clip has ended.") } else { place }
            }
        };
        said += " Studio limits what it starts by the prices in Models, and raises its figure for a model when a clip really cost more. The usage page of the service is the real bill.";
        Some(said)
    }

    pub fn online(&self) -> bool {
        self.kind == Kind::Online
    }

    fn call_ok(&self, method: Method, host: &Option<String>, path: &str, query: &Map<String, Value>, [task, client, submit]: [bool; 3]) -> Check {
        path_ok(path, task)?;
        need(submit || !self.pays(path) || method == Method::Get, || format!("a call that is not a clip request would {} {path}, the address that makes clips and costs money", method.text()))?;
        if let Some(h) = host {
            need(self.api_hosts.contains(h), || format!("a call names {h}, which is not in api_hosts"))?;
        }
        for (k, v) in query {
            need(!is_override(k), || format!("the query name \"{k}\" can turn one call into another"))?;
            need(!k.is_empty() && k.bytes().all(|b| b.is_ascii_graphic()), || format!("the query name \"{k}\" cannot be used"))?;
            need(v.is_string() || v.is_number() || v.is_boolean() || v.get("$").is_some(), || format!("the query value \"{k}\" must be plain"))?;
        }
        template::check(&query.clone().into(), &|n| n == "task_id" && task || n == "client_id" && client, &|_| false).map(drop)
    }

    /// Whether a path is one that makes clips, at any host. A task number is the service's own word, so it may stand for any part.
    fn pays(&self, path: &str) -> bool {
        let mine = parts(path);
        self.models.iter().flat_map(|m| &m.modes).filter_map(|m| m.submit.as_ref()).any(|s| {
            let paid = parts(&s.path);
            paid.len() == mine.len() && mine.iter().zip(&paid).all(|(a, b)| a == b || a.contains("{task_id}"))
        })
    }

    /// Whether a call that nobody approved could cost money. Reading a list at the same address is fine.
    pub fn paid(&self, method: &str, url: &crate::net::Url) -> bool {
        method != "GET" && self.pays(&url.path)
    }

    /// Every call that is not a clip request, and what it is for.
    fn other_calls(&self) -> Vec<(&'static str, Call)> {
        let Some(c) = &self.calls else { return vec![] };
        [("Test your key", c.test.clone()), ("Find a clip", c.find.as_ref().map(Find::call)), ("Check on a clip", Some(c.check.call())), ("Cancel a clip", c.cancel.clone())]
            .into_iter().filter_map(|(what, call)| Some((what, call?))).collect()
    }

    /// The headers of the plugin's own that go with every request to the service.
    pub fn headers(&self, body: bool) -> Vec<(String, String)> {
        let mut all: Vec<(String, String)> = self.calls.iter().flat_map(|c| &c.headers).map(|(k, v)| (k.clone(), v.clone())).collect();
        if body {
            all.push(("Content-Type".into(), "application/json".into()));
        }
        all
    }

    /// The header that carries the key, with a note in its place.
    pub fn key_line(&self) -> Option<(String, &'static str)> {
        Some(match self.sign_in.as_ref()? {
            SignIn::Bearer { .. } => ("Authorization".into(), "Bearer (your key)"),
            SignIn::Header { name, .. } => (name.clone(), "(your key)"),
        })
    }

    /// Every call that this plugin can make, complete and as the plugin wrote it: `{"does", "method", "address", "query", "headers", "body", "rows"}`.
    /// Studio does not judge what a setting means.
    pub fn every_call(&self) -> Vec<Value> {
        let Some(calls) = &self.calls else { return vec![] };
        let first = self.api_hosts.first();
        let scheme = if self.stand_in { "http" } else { "https" };
        let one = |does: String, method: Method, host: &Option<String>, path: &str, query: &Map<String, Value>, body: Option<&Value>| {
            let headers: Map<String, Value> = self.headers(body.is_some()).into_iter().map(|(k, v)| (k, v.into())).chain(self.key_line().map(|(k, v)| (k, v.into()))).collect();
            json!({"does": does, "method": method.text(), "address": format!("{scheme}://{}{path}", host.as_ref().or(first).map_or("", |h| h)), "query": query, "headers": headers, "body": body,
                "rows": {"query": rows::list(query, rows::template), "headers": rows::headers(&headers, self.key_line().as_ref().map(|k| k.0.as_str())), "body": body.map(rows::template)}})
        };
        let mut all = Vec::new();
        for m in &self.models {
            for x in &m.modes {
                all.extend(x.submit.as_ref().map(|s| one(format!("Make a clip: {}, {}", m.name, x.name), s.method, &s.host, &s.path, &Map::new(), Some(&s.body))));
            }
        }
        all.extend(self.other_calls().into_iter().map(|(does, c)| one(does.into(), c.method, &c.host, &c.path, &c.query, None)));
        let hosts: Vec<String> = self.file_hosts.iter().chain(self.api_hosts.iter().filter(|h| !self.file_hosts.contains(h))).map(|h| format!("{scheme}://{h}/")).collect();
        all.push(json!({"does": "Download a finished clip, without your key", "method": "GET", "address": hosts.join(", "), "query": {}, "headers": {}, "body": null, "rows": {"query": [], "headers": [], "body": null}, "found_at": [calls.check.result.at, calls.check.result.url]}));
        all
    }

    /// Whether the service can be asked for a clip by Studio's own number, when its answer was lost.
    pub fn finds(&self) -> bool {
        self.calls.as_ref().is_some_and(|c| c.find.is_some())
    }

    /// The hosts that get the key: those of the calls. A download never has it.
    pub fn key_hosts(&self) -> Vec<&String> {
        let submits = self.models.iter().flat_map(|m| &m.modes).filter_map(|m| m.submit.as_ref()).map(|s| s.host.clone());
        let used: Vec<Option<String>> = submits.chain(self.other_calls().into_iter().map(|c| c.1.host)).collect();
        self.api_hosts.iter().enumerate().filter(|(n, h)| used.iter().any(|u| u.as_ref().map_or(*n == 0, |u| u == *h))).map(|x| x.1).collect()
    }

    /// What each host gets, in the order the plugin names them. A host can be an API host and a file host.
    pub fn receives(&self) -> Vec<(String, String)> {
        let first = self.api_hosts.first();
        let at = |host: &Option<String>, h: &String| host.as_ref().or(first) == Some(h);
        let mut out = Vec::new();
        for h in self.api_hosts.iter().chain(self.file_hosts.iter().filter(|h| !self.api_hosts.contains(h))) {
            let mut gets = Vec::new();
            if self.api_hosts.contains(h) {
                if self.models.iter().flat_map(|m| &m.modes).filter_map(|m| m.submit.as_ref()).any(|s| at(&s.host, h)) {
                    gets.push("Your key, the text, the settings and the pictures".to_owned());
                }
                let calls: Vec<String> = self.other_calls().iter().filter(|c| at(&c.1.host, h)).map(|c| c.0.to_lowercase()).collect();
                if let Some((last, most)) = calls.split_last() {
                    gets.push(format!("Your key, to {}", if most.is_empty() { last.clone() } else { format!("{} and {last}", most.join(", ")) }));
                }
            }
            // A clip can also be at an API host, so one without a call is there for that.
            if self.file_hosts.contains(h) || gets.is_empty() {
                gets.push("The request for a finished clip, without your key".into());
            }
            out.push((h.clone(), gets.join(". ")));
        }
        out
    }

    pub fn check(&self) -> Check {
        need(self.format == "logiccut.plugin/1", || "this plugin was written for another version of Studio".into())?;
        need(is_id(&self.id), || "the plugin ID must use small letters, digits and hyphens".into())?;
        let numbers: Vec<&str> = self.version.split('.').collect();
        need(numbers.len() == 3 && numbers.iter().all(|n| n.parse::<u32>().is_ok_and(|v| v.to_string() == **n)), || "the version must look like 1.0.0".into())?;
        plain("name", &self.name, 60)?;
        plain("maker", &self.maker, 80)?;
        plain("about", &self.about, 400)?;
        need(self.unconfirmed.len() <= 40, || "there are too many unconfirmed notes".into())?;
        self.unconfirmed.iter().try_for_each(|u| plain("each unconfirmed note", u, 400))?;
        for (what, url) in [("docs", &self.links.docs), ("get_key", &self.links.get_key), ("terms", &self.links.terms), ("privacy", &self.links.privacy)] {
            url.iter().try_for_each(|u| link(what, u))?;
        }
        need((1..=60).contains(&self.models.len()), || "a plugin needs at least one model".into())?;
        unique("model", self.models.iter().map(|m| m.id.as_str()))?;
        if self.online() { self.check_online()? } else { self.check_local()? }
        self.models.iter().try_for_each(|m| self.check_model(m).map_err(|e| format!("{}: {e}", m.name)))
    }

    fn check_local(&self) -> Check {
        need(self.api_hosts.is_empty() && self.file_hosts.is_empty() && self.sign_in.is_none() && self.pricing.is_none() && self.calls.is_none() && self.errors.is_none(),
            || "a ComfyUI plugin has no hosts, sign-in, pricing, calls or errors".into())?;
        need(self.models.iter().all(|m| m.prices.is_empty()), || "a ComfyUI plugin has no prices".into())
    }

    fn check_online(&self) -> Check {
        need((1..=4).contains(&self.api_hosts.len()) && self.file_hosts.len() <= 8, || "list 1 to 4 api_hosts and up to 8 file_hosts".into())?;
        for h in &self.api_hosts {
            let ok = if self.stand_in { stand_in_host(h) } else { host_ok(h) };
            need(ok, || format!("\"{h}\" cannot be used as an API host. Name one exact public host"))?;
        }
        for h in &self.file_hosts {
            let ok = if self.stand_in { stand_in_host(h) } else { h.strip_prefix("*.").map_or_else(|| host_ok(h), wildcard_ok) };
            need(ok, || format!("\"{h}\" cannot be used as a file host. Name the exact host"))?;
        }
        let sign = self.sign_in.as_ref().ok_or("an online plugin needs sign_in")?;
        let reserved = |h: &str| {
            let h = h.to_ascii_lowercase();
            ["authorization", "cookie", "host", "content-length", "content-type", "transfer-encoding", "connection", "accept-encoding", "expect", "upgrade", "te", "trailer"].contains(&h.as_str())
                || h.starts_with("proxy-") || matches!(sign, SignIn::Header { name, .. } if name.eq_ignore_ascii_case(&h))
        };
        let token = |h: &str| (1..=60).contains(&h.len()) && h.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
        match sign {
            SignIn::Bearer { label } => plain("the sign-in label", label, 60)?,
            SignIn::Header { name, label } => {
                plain("the sign-in label", label, 60)?;
                let l = name.to_ascii_lowercase();
                need(token(name) && !["cookie", "host", "content-length", "content-type", "transfer-encoding", "connection", "accept-encoding", "expect", "upgrade", "te", "trailer"].contains(&l.as_str()) && !l.starts_with("proxy-"),
                    || format!("\"{name}\" cannot be the sign-in header"))?;
            }
        }
        if let Some(p) = &self.pricing {
            need(is_currency(&p.currency), || "the currency must be a code such as USD".into())?;
            need(chrono::NaiveDate::parse_from_str(&p.checked, "%Y-%m-%d").is_ok(), || "the date prices were checked must look like 2026-12-21".into())?;
            link("the price source", &p.source)?;
        }
        need(self.pricing.is_some() || self.models.iter().all(|m| m.prices.is_empty()), || "prices need a pricing section".into())?;
        let c = self.calls.as_ref().ok_or("an online plugin needs calls")?;
        unique("header", c.headers.keys().map(|k| k.to_ascii_lowercase()).collect::<Vec<_>>().iter().map(String::as_str))?;
        for (k, v) in &c.headers {
            need(token(k) && !reserved(k) && !is_override(k), || format!("the header \"{k}\" cannot be set by a plugin"))?;
            need(v.len() <= 200 && v.bytes().all(|b| b == b' ' || b.is_ascii_graphic()), || format!("the header \"{k}\" has a value Studio cannot send"))?;
        }
        c.good.iter().try_for_each(|g| pointer("good", &g.at))?;
        pointer("submitted", &c.submitted.task_id)?;
        if let Some(t) = &c.test {
            self.call_ok(t.method, &t.host, &t.path, &t.query, [false; 3])?;
            need(t.method == Method::Get, || "the connection test must only read".into())?;
        }
        if let Some(f) = &c.find {
            self.call_ok(f.method, &f.host, &f.path, &f.query, [false, true, false])?;
            need(f.method == Method::Get, || "find must only read".into())?;
            pointer("find", &f.task_id)?;
        }
        if let Some(x) = &c.cancel {
            self.call_ok(x.method, &x.host, &x.path, &x.query, [true, false, false])?;
        }
        let k = &c.check;
        self.call_ok(k.method, &k.host, &k.path, &k.query, [true, false, false])?;
        need(k.method == Method::Get, || "check must only read".into())?;
        need((1..=600).contains(&k.every_seconds) && (1..=2880).contains(&k.give_up_minutes), || "check every 1 to 600 seconds, and give up after 1 to 2880 minutes".into())?;
        need(k.states.values().any(|s| *s == Phase::Finished), || "no state means finished".into())?;
        k.result.gone.iter().try_for_each(|t| plain("gone", t, 300))?;
        for p in [Some(&k.state), k.progress.as_ref(), Some(&k.result.at), Some(&k.result.url), k.failure.code.as_ref(), k.failure.message.as_ref()].into_iter().flatten() {
            pointer("check", p)?;
        }
        if let Some(x) = &k.charged {
            [&x.at, &x.amount].into_iter().chain(&x.currency).try_for_each(|p| pointer("charged", p))?;
            need(x.currency.is_some() != x.unit.is_some(), || "charged needs either where the currency is or the unit".into())?;
            need(x.only.is_empty() || x.currency.is_some(), || "charged can pick rows with \"where\" only when they are money".into())?;
            for (k, v) in &x.only {
                plain("a value of \"where\"", &format!("{k} {}", v.as_str().unwrap_or("")), 60)?;
                need(v.is_string(), || "charged picks rows with \"where\" by a text".into())?;
            }
            x.unit.iter().try_for_each(|u| need((1..=16).contains(&u.len()) && u.bytes().all(|b| b.is_ascii_alphabetic()), || "the unit of a charge is one short word such as credits".into()))?;
        }
        let e = self.errors.as_ref().ok_or("an online plugin needs errors")?;
        e.code.iter().chain(&e.message).try_for_each(|p| pointer("errors", p))?;
        for row in &e.list {
            need(!row.code.is_empty() || !row.http.is_empty(), || "an error needs a code or an http status".into())?;
            need(row.code.iter().all(|c| c.is_string() || c.is_i64()), || "an error code is text or a whole number".into())?;
            plain("say", &row.say, 300)?;
        }
        Ok(())
    }

    fn check_model(&self, m: &Model) -> Check {
        plain("the model name", &m.name, 60)?;
        plain("the license name", &m.license.name, 120)?;
        if !m.license.url.is_empty() {
            link("the license", &m.license.url)?;
        }
        need((1..=20).contains(&m.modes.len()), || "it needs at least one mode".into())?;
        unique("mode", m.modes.iter().map(|x| x.id.as_str()))?;
        m.modes.iter().try_for_each(|x| self.check_mode(x).map_err(|e| format!("{}: {e}", x.name)))?;
        need(m.price_varies.iter().all(|v| v == "seconds" || v == "size"), || "price_varies takes seconds and size".into())?;
        check_prices(&m.prices, &m.modes.iter().flat_map(|x| &x.options).map(|o| o.id.as_str()).collect())
    }

    fn check_mode(&self, m: &Mode) -> Check {
        plain("the mode name", &m.name, 60)?;
        need((1..=1_000_000).contains(&m.prompt_max), || "prompt_max is out of range".into())?;
        let secs = |s: f64| s > 0. && s <= 3600.;
        match (&m.seconds, m.makes) {
            (None, Makes::Picture) => {}
            (Some(Seconds::List(l)), Makes::Video) => need(!l.is_empty() && l.iter().all(|s| secs(*s)), || "the lengths are out of range".into())?,
            (Some(Seconds::Range(r)), Makes::Video) => need(secs(r.min) && secs(r.max) && r.min <= r.max && r.step >= 0.001 && r.step <= 3600., || "the lengths are out of range".into())?,
            _ => return Err("a video needs lengths in seconds, and a picture has null".into()),
        }
        need(!m.sizes.is_empty() && m.sizes.iter().all(|s| SIZES.iter().any(|x| x.0 == s)), || "sizes are 480p, 720p, 1080p, 1440p or 4k".into())?;
        let a = &m.accepts;
        match &m.aspects {
            Aspects::List(l) => need(!l.is_empty() && l.iter().all(|x| aspect_value(x).is_some()), || "shapes look like 16:9".into())?,
            Aspects::Picture(p) => need(p == "first_frame" && (a.first_frame == Need::Required || a.last_frame == Need::Required), || "\"first_frame\" as the shape needs a required picture".into())?,
        }
        let wants = a.first_frame != Need::No || a.last_frame != Need::No || a.references > 0;
        match &m.pictures {
            None => need(!wants, || "it accepts pictures but does not say how to send them".into())?,
            Some(p) => {
                need(!p.types.is_empty() && p.types.iter().all(|t| ["png", "jpg", "webp"].contains(&t.as_str())), || "picture types are png, jpg or webp".into())?;
                need(p.max_mb > 0. && p.max_mb <= 100. && p.aspect_min > 0. && p.aspect_min <= p.aspect_max && p.max_total >= 1 && p.max_side.is_none_or(|m| m >= p.min_side.max(1)), || "the picture limits are out of range".into())?;
                need((p.send_as == SendAs::Upload) != self.online(), || "only ComfyUI plugins upload pictures".into())?;
            }
        }
        unique("option", m.options.iter().map(|o| o.id.as_str()))?;
        for o in &m.options {
            plain("an option's label", &o.label, 80)?;
            need(!["size", "sound", "mode", "seconds"].contains(&o.id.as_str()), || format!("an option cannot be named {}", o.id))?;
            need((o.kind == ChoiceKind::Choice) == o.choices.is_some(), || format!("option {} does not match its type", o.id))?;
            need(o.choices.iter().flatten().all(|c| c.is_string() || c.is_number()), || format!("option {} has a choice that is not plain", o.id))?;
            need(o.takes(&o.default), || format!("option {} has a default it does not allow", o.id))?;
        }
        if let Some(t) = &m.tag {
            need(t.id.contains("{n}") && t.in_prompt.contains("{n}") && t.id.len() <= 60 && t.in_prompt.len() <= 60, || "a tag needs {n}".into())?;
        }
        let pic = |n: &str| match n {
            "first_frame" => a.first_frame != Need::No,
            "last_frame" => a.last_frame != Need::No,
            "references" => a.references > 0,
            _ => false,
        };
        if !self.online() {
            let w = m.workflow.as_ref().filter(|_| m.submit.is_none()).ok_or("a ComfyUI way needs a workflow and no submit")?;
            need(workflow_name(&w.file), || format!("\"{}\" is not a workflow file name", w.file))?;
            let known = |v: &str| ["prompt", "avoid", "seed", "seconds", "width", "height", "frames"].contains(&v) || v.ends_with("_frame") && pic(v)
                || v.strip_prefix("option.").is_some_and(|o| m.options.iter().any(|x| x.id == o));
            need(a.references == 0, || "a ComfyUI way takes a first and last picture only".into())?;
            for s in &w.set {
                need(known(&s.value), || format!("\"{}\" is not a value a workflow can receive", s.value))?;
                need(s.value != "frames" || s.fps.is_some_and(|f| f > 0. && f <= 240.) && s.multiple.unwrap_or(1) >= 1, || "frames needs fps".into())?;
            }
            return Ok(());
        }
        let s = m.submit.as_ref().filter(|_| m.workflow.is_none() && m.needs_files.is_empty()).ok_or("an online way needs submit, and no workflow")?;
        need(s.method == Method::Post || s.method == Method::Put, || "submit must be POST or PUT".into())?;
        self.call_ok(s.method, &s.host, &s.path, &Map::new(), [false, false, true])?;
        need(s.body.is_object(), || "the request body must be an object".into())?;
        let value = |n: &str| match n {
            "prompt" | "avoid" | "size" | "client_id" => true,
            "seconds" => m.seconds.is_some(),
            "aspect" => matches!(m.aspects, Aspects::List(_)),
            "sound" => m.sound != Sound::Never,
            "seed" => m.seed,
            other => other.strip_prefix("option.").is_some_and(|o| m.options.iter().any(|x| x.id == o)),
        };
        let used = template::check(&s.body, &value, &pic)?;
        need(!used.contains("tag") || m.tag.is_some(), || "it uses a tag without saying what tags look like".into())?;
        need(used.contains("prompt"), || "the request never sends the prompt".into())?;
        let sent = |n: &str| used.contains(n) == pic(n);
        need(sent("first_frame") && sent("last_frame") && sent("references"), || "it accepts a picture that the request never sends".into())
    }

    /// Whether the mode's own request has a place for "avoid".
    pub fn takes_avoid(m: &Mode) -> bool {
        fn has(v: &Value) -> bool {
            match v {
                Value::Object(o) => o.get("$").is_some_and(|n| n == "avoid") || o.values().any(has),
                Value::Array(a) => a.iter().any(has),
                _ => false,
            }
        }
        m.submit.as_ref().is_some_and(|s| has(&s.body)) || m.workflow.as_ref().is_some_and(|w| w.set.iter().any(|s| s.value == "avoid"))
    }

    /// Everything that decides where data goes. A change here needs the person's approval.
    pub fn contacts(&self) -> Value {
        // A setting in one of these calls can turn it into another.
        let call = |m: Method, h: &Option<String>, p: &str, q: &Map<String, Value>| if q.is_empty() { json!([m.text(), h, p]) } else { json!([m.text(), h, p, q]) };
        let mut calls = Map::new();
        for m in &self.models {
            for x in &m.modes {
                if let Some(s) = &x.submit {
                    calls.insert(format!("submit {}/{}", m.id, x.id), call(s.method, &s.host, &s.path, &Map::new()));
                }
            }
        }
        if let Some(c) = &self.calls {
            for (name, x) in [("test", c.test.clone()), ("find", c.find.as_ref().map(Find::call)), ("check", Some(c.check.call())), ("cancel", c.cancel.clone())] {
                calls.insert(name.into(), x.map_or(Value::Null, |x| call(x.method, &x.host, &x.path, &x.query)));
            }
        }
        json!({"id": self.id, "type": self.kind, "api_hosts": self.api_hosts, "file_hosts": self.file_hosts, "sign_in": self.sign_in,
            "headers": self.calls.as_ref().map(|c| &c.headers), "calls": calls})
    }

    pub fn key_digest(&self) -> String {
        digest(&json!({"id": self.id, "api_hosts": self.api_hosts, "sign_in": self.sign_in}))
    }
}

/// The parts of a path as a server may read them: decoded, without capitals, empty parts or dots.
fn parts(path: &str) -> Vec<String> {
    let mut text = path.split(['?', '#']).next().unwrap_or("").to_owned();
    for _ in 0..3 {
        text = crate::clean::percent(&text);
    }
    let mut out = Vec::new();
    for p in text.to_lowercase().split(['/', '\\']).map(|p| p.split(';').next().unwrap_or("").trim()).filter(|p| !p.is_empty() && *p != ".") {
        if p == ".." { drop(out.pop()) } else { out.push(p.to_owned()) }
    }
    out
}

/// Headers and query names that make some servers treat one method as another.
fn is_override(name: &str) -> bool {
    let n: String = name.chars().filter(char::is_ascii_alphanumeric).flat_map(char::to_lowercase).collect();
    n == "method" || n.ends_with("methodoverride") || n.ends_with("httpmethod")
}

fn workflow_name(name: &str) -> bool {
    name.strip_suffix(".json").is_some_and(|n| !n.is_empty() && n.len() <= 80 && n != "plugin" && n.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b)))
}

// ------------------------------------------------------------------ Folders

/// A plugin's files, read once, with the hash of all of them.
#[derive(Clone)]
pub struct Loaded {
    pub plugin: Plugin,
    pub files: BTreeMap<String, Vec<u8>>,
    pub digest: String,
}

fn refuse(message: impl std::fmt::Display) -> crate::util::Problem {
    problem("bad_plugin", format!("This plugin cannot be used: {message}."))
}

impl Loaded {
    pub fn parse(files: BTreeMap<String, Vec<u8>>) -> Result<Loaded> {
        let text = files.get("plugin.json").ok_or_else(|| refuse("it has no file named plugin.json"))?;
        let plugin: Plugin = serde_json::from_slice(text).map_err(|e| refuse(e.to_string().trim_end_matches('.')))?;
        plugin.check().map_err(refuse)?;
        let flows = || plugin.models.iter().flat_map(|m| &m.modes).filter_map(|m| m.workflow.as_ref());
        let named: HashSet<&str> = flows().map(|w| w.file.as_str()).collect();
        for name in files.keys() {
            if name != "plugin.json" && name != "README.md" && !named.contains(name.as_str()) {
                return Err(refuse(format!("it holds \"{name}\", which does not belong in a plugin")));
            }
        }
        for w in flows() {
            let flow = files.get(&w.file).and_then(|b| serde_json::from_slice::<Value>(b).ok()).unwrap_or_default();
            if !flow.as_object().is_some_and(|o| !o.is_empty() && o.values().all(|n| n["class_type"].is_string() && n["inputs"].is_object())) {
                return Err(refuse(format!("the workflow {} is missing, damaged, or not saved in API format", w.file)));
            }
            if let Some(gone) = w.set.iter().map(|s| &s.node).chain([&w.output]).find(|n| flow.get(n.as_str()).is_none()) {
                return Err(refuse(format!("the workflow {} has no node {gone}", w.file)));
            }
        }
        let hashes: Map<String, Value> = files.iter().map(|(k, v)| (k.clone(), sha(v).into())).collect();
        Ok(Loaded { digest: digest(&hashes.into()), plugin, files })
    }

    /// Every call to ComfyUI on this computer, with the complete workflows.
    pub fn local_calls(&self, port: u16) -> Vec<Value> {
        let one = |does: String, method: &str, path: &str, query: Value, body: Value, read: &dyn Fn(&Value) -> Value| {
            let headers = if body.is_null() { Map::new() } else { Map::from_iter([("Content-Type".to_owned(), json!(if path.starts_with("/upload") { "multipart/form-data" } else { "application/json" }))]) };
            json!({"does": does, "method": method, "address": format!("http://127.0.0.1:{port}{path}"), "query": query, "headers": headers, "body": body,
                "rows": {"query": query.as_object().map(|q| rows::list(q, rows::template)), "headers": rows::headers(&headers, None), "body": if body.is_null() { Value::Null } else { read(&body) }}})
        };
        let mut all = Vec::new();
        for m in &self.plugin.models {
            for x in &m.modes {
                let Some(w) = &x.workflow else { continue };
                let mut flow: Value = self.files.get(&w.file).and_then(|b| serde_json::from_slice(b).ok()).unwrap_or_default();
                let mut places = Vec::new();
                for s in &w.set {
                    let own = std::mem::replace(&mut flow[&s.node]["inputs"][&s.input], json!({"$": s.value}));
                    let mut note = json!({"blank": s.value});
                    if s.value == "frames" {
                        let (step, plus) = (s.multiple.unwrap_or(1), s.plus.unwrap_or(0));
                        note["blank"] = json!(format!("frames: seconds times {}, in steps of {step}, plus {plus}", s.fps.unwrap_or(24.)));
                    } else if s.value == "avoid" || s.value == "first_frame" && x.accepts.first_frame != Need::Required || s.value == "last_frame" && x.accepts.last_frame != Need::Required {
                        // Without a value from the shot, the workflow keeps its own.
                        note["else"] = json!(own.to_string());
                    }
                    places.push((vec![json!("prompt"), json!(s.node), json!("inputs"), json!(s.input)], note));
                }
                places.push((vec![json!("prompt_id")], json!({"blank": "job number"})));
                let body = json!({"prompt": flow, "client_id": crate::plan::CLIENT, "prompt_id": {"$": "job number"}});
                all.push(one(format!("Make a clip: {}, {}", m.name, x.name), "POST", "/prompt", json!({}), body, &|b| rows::rows(b, &|at, _| places.iter().find(|p| p.0 == at).map_or(Read::AsIt, |p| Read::Blank(p.1.clone())))));
            }
        }
        let job = json!({"$": "job number"});
        if self.plugin.models.iter().flat_map(|m| &m.modes).any(|x| x.pictures.is_some()) {
            all.push(one("Hand over a picture".into(), "POST", "/upload/image", json!({}), json!({"overwrite": "true", "image": {"$": "picture"}}), &rows::template));
        }
        all.push(one("See whether ComfyUI runs".into(), "GET", "/system_stats", json!({}), Value::Null, &rows::template));
        all.push(one("See which steps and files it has".into(), "GET", "/object_info", json!({}), Value::Null, &rows::template));
        all.push(one("See where a clip is in line".into(), "GET", "/queue", json!({}), Value::Null, &rows::template));
        all.push(one("Check on a clip".into(), "GET", "/history/{job number}", json!({}), Value::Null, &rows::template));
        all.push(one("Copy a finished clip".into(), "GET", "/view", json!({"filename": {"$": "file name"}, "subfolder": {"$": "folder"}, "type": {"$": "type"}}), Value::Null, &rows::template));
        all.push(one("Take a clip out of the line".into(), "POST", "/queue", json!({}), json!({"delete": [job]}), &rows::template));
        all.push(one("Stop a clip".into(), "POST", "/interrupt", json!({}), json!({"prompt_id": job}), &rows::template));
        all
    }

    pub fn read(folder: &Path) -> Result<Loaded> {
        let cannot = |e: std::io::Error| refuse(format!("the folder cannot be read ({e})"));
        let mut files = BTreeMap::new();
        for entry in std::fs::read_dir(folder).map_err(cannot)? {
            let entry = entry.map_err(cannot)?;
            let name = entry.file_name().into_string().map_err(|_| refuse("it holds a file with a name Studio cannot read"))?;
            let info = entry.path().symlink_metadata().map_err(cannot)?;
            #[cfg(windows)]
            let linked = std::os::windows::fs::MetadataExt::file_attributes(&info) & 0x400 != 0;
            #[cfg(not(windows))]
            let linked = info.is_symlink();
            if linked || !info.is_file() {
                return Err(refuse(format!("\"{name}\" is a folder or a link, which does not belong in a plugin")));
            }
            let limit = if name == "plugin.json" || name == "README.md" { 1 << 20 } else { 5 << 20 };
            if name != "plugin.json" && name != "README.md" && !workflow_name(&name) {
                return Err(refuse(format!("it holds \"{name}\", which does not belong in a plugin")));
            }
            if info.len() > limit || files.len() >= 30 {
                return Err(refuse(format!("\"{name}\" is too large, or there are too many files")));
            }
            files.insert(name, std::fs::read(entry.path()).map_err(cannot)?);
        }
        Loaded::parse(files)
    }

    pub fn write(&self, folder: &Path) -> Result<()> {
        let cannot = |e: std::io::Error| problem("disk", format!("Studio could not save the plugin: {e}"));
        std::fs::create_dir_all(folder).map_err(cannot)?;
        self.files.iter().try_for_each(|(name, bytes)| std::fs::write(folder.join(name), bytes)).map_err(cannot)
    }

    pub fn contact_digest(&self) -> String {
        digest(&self.plugin.contacts())
    }

    pub fn readme(&self) -> Option<String> {
        self.files.get("README.md").map(|b| String::from_utf8_lossy(b).into_owned())
    }
}

macro_rules! included {
    ($($id:literal),*) => {
        &[$(($id, include_bytes!(concat!("../plugins/", $id, "/plugin.json")), include_bytes!(concat!("../plugins/", $id, "/README.md")))),*]
    };
}

/// The plugins that ship inside the program, in the order the page lists them.
const INCLUDED: &[(&str, &[u8], &[u8])] = included!("kling", "runway", "minimax", "seedance", "luma", "replicate");

pub fn included() -> Vec<Loaded> {
    let load = |(_, json, readme): &(&str, &[u8], &[u8])| Loaded::parse(BTreeMap::from([("plugin.json".into(), json.to_vec()), ("README.md".into(), readme.to_vec())]));
    INCLUDED.iter().map(|x| load(x).unwrap_or_else(|e| panic!("{}: {}", x.0, e.message))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts() {
        for ok in ["api.example.com", "api-singapore.klingai.com", "replicate.delivery"] {
            assert!(host_ok(ok), "{ok}");
        }
        for no in ["localhost", "example", "10.0.0.1", "127.0.0.1", "api.example.com:443", "me@example.com", "xn--e1afmkfd.com", "a.xn--p1ai", "API.example.com", "a..com",
            "a.localhost", "nas.local", "[::1]", "0x7f.1", "-a.com", "a_b.com", "example.com.", "*.example.com", ""] {
            assert!(!host_ok(no), "{no}");
        }
        for no in ["com", "co.uk", "com.au", "or.jp", "amazonaws.com", "s3.amazonaws.com", "my-bucket.s3.amazonaws.com", "cloudfront.net", "github.io", "tokyo.jp", "a.duckdns.org", "tos.volces.com"] {
            assert!(!wildcard_ok(no), "*.{no}");
        }
        assert!(wildcard_ok("example.com") && wildcard_ok("replicate.delivery") && wildcard_ok("files.example.co.uk"));
        assert!(host_matches("*.example.com", "a.example.com") && host_matches("*.example.com", "a.b.example.com"));
        assert!(!host_matches("*.example.com", "example.com") && !host_matches("*.example.com", "badexample.com") && !host_matches("*.example.com", ".example.com"));
        assert!(stand_in_host("127.0.0.1:8080") && !stand_in_host("127.0.0.1") && !stand_in_host("127.0.0.2:80") && !stand_in_host("127.0.0.1:080"));
    }

    #[test]
    fn lengths_round_up() {
        let r = Seconds::Range(Range { min: 3., max: 30., step: 1. });
        assert_eq!([1., 3., 4.5, 5., 29.01, 30.].map(|s| r.covering(s)), [3., 3., 5., 5., 30., 30.].map(Some));
        assert_eq!(r.covering(30.5), None);
        let l = Seconds::List(vec![4., 6., 8.]);
        assert_eq!([4.5, 8.].map(|s| l.covering(s)), [6., 8.].map(Some));
        assert_eq!(l.covering(8.1), None);
    }

    #[test]
    fn included_plugins_are_valid() {
        let all = included();
        assert_eq!(all[0].plugin.id, "kling");
        assert!(all.iter().all(|p| !p.plugin.stand_in && p.plugin.online()));
    }
}
