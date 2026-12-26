//! Permissions for people and assets. The answer is no until one verified, current grant covers the
//! whole request. Software cannot prove who someone is: "verified" means a named person confirmed the
//! grant and, except for your own voice or face, attached the signed release, recording or license.
use crate::{flag, hash, hash_file, ledger::{Entry, Ledger, HEAD, LOG}, local_path, needed, only, part::Part, text, texts, Result};
use chrono::{DateTime, Datelike, Local, NaiveDate, SecondsFormat, TimeDelta, Utc};
use serde_json::{json, Value};
use std::{cmp::Reverse, collections::{BTreeSet, HashMap, HashSet}, fs::{self, File}, io::Write, path::{Path, PathBuf}};

/// (use, group, how a sentence says it)
const USES: &[(&str, &str, &str)] = &[
    ("voice_clone", "voice", "voice cloning"),
    ("voice_change", "voice", "changing their voice"),
    ("face_swap", "face", "face swaps"),
    ("face_change", "face", "changing their face"),
    ("lip_sync", "face", "lip sync"),
    ("likeness", "identity", "making new pictures or video of them"),
    ("recognize", "identity", "recognizing them by face or voice"),
    ("dub", "dubbing", "dubbing"),
    ("train", "training", "training a model"),
    ("include", "media", "being included"),
    ("alter", "media", "being altered"),
    ("publish", "media", "being published"),
];
const COUNTRIES: &str = "AD AE AF AG AI AL AM AO AQ AR AS AT AU AW AX AZ BA BB BD BE BF BG BH BI BJ BL BM BN BO BQ BR BS BT BV BW BY BZ \
CA CC CD CF CG CH CI CK CL CM CN CO CR CU CV CW CX CY CZ DE DJ DK DM DO DZ EC EE EG EH ER ES ET FI FJ FK FM FO FR GA GB GD GE GF GG GH \
GI GL GM GN GP GQ GR GS GT GU GW GY HK HM HN HR HT HU ID IE IL IM IN IO IQ IR IS IT JE JM JO JP KE KG KH KI KM KN KP KR KW KY KZ LA LB \
LC LI LK LR LS LT LU LV LY MA MC MD ME MF MG MH MK ML MM MN MO MP MQ MR MS MT MU MV MW MX MY MZ NA NC NE NF NG NI NL NO NP NR NU NZ OM \
PA PE PF PG PH PK PL PM PN PR PS PT PW PY QA RE RO RS RU RW SA SB SC SD SE SG SH SI SJ SK SL SM SN SO SR SS ST SV SX SY SZ TC TD TF TG \
TH TJ TK TL TM TN TO TR TT TV TW TZ UA UG UM US UY UZ VA VC VE VG VI VN VU WF WS YE YT ZA ZM ZW";
const WORLD: &str = "worldwide";
const ANY: &str = "any";
const EVIDENCE_LIMIT: u64 = 100 << 20;
/// Proof larger than this is read before the record is locked, so other checks do not wait for it.
const QUICK: u64 = 4 << 20;

#[derive(Clone)]
struct Verified {
    method: String,
    sha256: Option<String>,
    stored: Option<String>,
}

#[derive(Clone)]
struct Grant {
    id: String,
    kind: String,
    subject: String,
    name: String,
    projects: Vec<String>,
    purposes: Vec<String>,
    uses: Vec<String>,
    territories: Vec<String>,
    starts: DateTime<Utc>,
    expires: Option<DateTime<Utc>>,
    verified: Option<Verified>,
    revoked: Option<DateTime<Utc>>,
}

fn stamp(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Millis, true)
}
/// An early version could save a year past 9999, which only the second form reads.
fn when(v: &Value) -> Option<DateTime<Utc>> {
    let t = v.as_str()?;
    DateTime::parse_from_rfc3339(t).map(|t| t.to_utc()).or_else(|_| t.parse()).ok()
}
fn strings(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(|s| s.as_str().map(str::to_owned)).collect()
}
fn said(name: &str) -> &'static str {
    USES.iter().find(|u| u.0 == name).map_or("this use", |u| u.2)
}

/// A group name grants what is in the group today. The exact uses are recorded, so a use added to the
/// app later is never covered by an old grant.
fn uses(config: &Value, groups: bool) -> Result<Vec<String>> {
    let mut found = BTreeSet::new();
    for name in texts(config, "uses")? {
        let hits: Vec<_> = USES.iter().filter(|u| u.0 == name || (groups && u.1 == name)).collect();
        if hits.is_empty() {
            let all: Vec<_> = USES.iter().map(|u| u.0).collect();
            return Err(format!("Unknown use \"{name}\". Choose from: {}", all.join(", ")));
        }
        found.extend(hits.iter().map(|u| u.0.to_owned()));
    }
    if found.is_empty() {
        return Err("Say what this is for, such as voice_clone or dub".into());
    }
    Ok(found.into_iter().collect())
}

fn territories(config: &Value) -> Result<Vec<String>> {
    let mut found = BTreeSet::new();
    if config["territories"].as_array().is_some_and(Vec::is_empty) {
        return Err("Choose at least one country, or worldwide".into());
    }
    for t in texts(config, "territories")? {
        if t.eq_ignore_ascii_case(WORLD) {
            return Ok(vec![WORLD.into()]);
        }
        let code = t.to_ascii_uppercase();
        if code.len() != 2 || !COUNTRIES.split_whitespace().any(|c| c == code) {
            return Err(format!("\"{t}\" is not a country code. Use two letters, such as US or GB, or worldwide"));
        }
        found.insert(code);
    }
    // Online video reaches everywhere, so that is what a grant or a request means unless it says less.
    Ok(if found.is_empty() { vec![WORLD.into()] } else { found.into_iter().collect() })
}

/// Every saved time must be one that can be read back.
fn in_range(t: &impl Datelike) -> bool {
    (1900..=9999).contains(&t.year())
}

/// A date covers whole local days: it starts at midnight, or ends when that day is over.
fn time(config: &Value, key: &str, end: bool) -> Result<Option<DateTime<Utc>>> {
    let Some(t) = text(config, key)? else { return Ok(None) };
    let bad = || format!("{key} must be a date such as 2027-06-30, or an exact time such as 2027-06-30T18:00:00Z");
    if let Ok(exact) = DateTime::parse_from_rfc3339(&t) {
        return Some(exact.to_utc()).filter(in_range).map(Some).ok_or_else(bad);
    }
    let mut day = NaiveDate::parse_from_str(&t, "%Y-%m-%d").ok().filter(in_range).ok_or_else(bad)?;
    if end {
        day = day.succ_opt().ok_or_else(bad)?;
    }
    let midnight = day.and_hms_opt(0, 0, 0).ok_or_else(bad)?;
    let local = midnight.and_local_timezone(Local).earliest()
        // A clock change can skip midnight.
        .or_else(|| (midnight + TimeDelta::hours(1)).and_local_timezone(Local).earliest());
    local.map(|t| t.to_utc()).filter(in_range).map(Some).ok_or_else(bad)
}

#[derive(Default)]
struct Grants {
    all: Vec<Grant>,
    by_id: HashMap<String, usize>,
}

impl Grants {
    fn get(&self, id: &str) -> Option<&Grant> {
        self.by_id.get(id).map(|i| &self.all[*i])
    }
    fn get_mut(&mut self, id: &str) -> Option<&mut Grant> {
        self.by_id.get(id).map(|i| &mut self.all[*i])
    }
}

fn apply(grants: &mut Grants, e: &Entry) -> Result<()> {
    if e.kind == "check" {
        return Ok(());
    }
    let v = e.value()?;
    match e.kind {
        "grant" => {
            let s = |k: &str| v[k].as_str().unwrap_or_default().to_owned();
            grants.by_id.entry(s("grant")).or_insert(grants.all.len());
            grants.all.push(Grant {
                id: s("grant"), kind: s("kind"), subject: s("subject"), name: s("name"),
                projects: strings(&v["projects"]), purposes: strings(&v["purposes"]), uses: strings(&v["uses"]),
                territories: strings(&v["territories"]),
                starts: when(&v["starts"]).ok_or("A grant has no start")?,
                expires: match &v["expires"] {
                    Value::Null => None,
                    t => Some(when(t).ok_or("A grant has an unreadable end")?),
                },
                verified: None, revoked: None,
            });
        }
        "verify" => {
            let evidence = |k: &str| v["evidence"][k].as_str().map(str::to_owned);
            if let Some(g) = v["grant"].as_str().and_then(|id| grants.get_mut(id)) {
                g.verified = Some(Verified { method: v["method"].as_str().unwrap_or_default().into(),
                    sha256: evidence("sha256"), stored: evidence("stored") });
            }
        }
        "revoke" => {
            for id in strings(&v["grants"]) {
                if let Some(g) = grants.get_mut(&id) {
                    g.revoked = Some(e.at);
                }
            }
        }
        // Entries may be missing, a revocation among them. Every grant has to be confirmed again.
        "reseal" => grants.all.iter_mut().for_each(|g| g.verified = None),
        other => return Err(format!("This record has an entry this version does not know: {other}. Update Studio.")),
    }
    Ok(())
}

fn open(config: &Value, create: bool) -> Result<(Ledger, Grants, DateTime<Utc>)> {
    let mut grants = Grants::default();
    let ledger = Ledger::open(&local_path(&config["record"])?, create, |e| apply(&mut grants, e))?;
    ledger.intact()?;
    let now = ledger.now()?;
    Ok((ledger, grants, now))
}

struct Proof {
    event: Value,
    bytes: Vec<u8>,
    stored: Option<String>,
}

/// Read and check the proof before anything is written.
fn proof(config: &Value) -> Result<Proof> {
    only(config, &["method", "confirmed_by", "evidence", "statement"])?;
    let method = needed(config, "method", "Say how this was confirmed: signed_release, recorded_statement, license or self")?;
    if !["signed_release", "recorded_statement", "license", "self"].contains(&method.as_str()) {
        return Err("method must be signed_release, recorded_statement, license or self".into());
    }
    let by = needed(config, "confirmed_by", "Say who confirmed this permission")?;
    let statement = text(config, "statement")?;
    if config["evidence"].is_null() {
        if method != "self" {
            return Err("Attach the signed release, recording or license".into());
        }
        let statement = statement.ok_or("For your own voice or face, add a statement such as \"This is my own voice\"")?;
        return Ok(Proof { event: json!({"method": method, "confirmed_by": by, "statement": statement}), bytes: vec![], stored: None });
    }
    let path = local_path(&config["evidence"])?;
    let size = fs::metadata(&path).ok().filter(|m| m.is_file()).ok_or("The attached proof does not exist")?.len();
    if size == 0 || size > EVIDENCE_LIMIT {
        return Err("The attached proof must have content and be under 100 MB".into());
    }
    let bytes = fs::read(&path).map_err(|e| format!("Cannot read the attached proof: {e}"))?;
    let sha256 = hash(&bytes);
    let kind: String = path.extension().and_then(|e| e.to_str()).unwrap_or("bin").chars()
        .filter(char::is_ascii_alphanumeric).take(8).collect::<String>().to_lowercase();
    let stored = format!("evidence/{sha256}.{kind}");
    Ok(Proof {
        event: json!({"method": method, "confirmed_by": by, "statement": statement, "evidence": {
            "name": path.file_name().map(|n| n.to_string_lossy()), "sha256": sha256, "bytes": bytes.len(), "stored": stored}}),
        bytes, stored: Some(stored),
    })
}

/// Put the proof in the record's folder. Returns true if it was not there before.
fn keep(dir: &Path, proof: &Proof) -> Result<bool> {
    let fail = |e: std::io::Error| format!("Cannot keep the attached proof: {e}");
    let Some(stored) = &proof.stored else { return Ok(false) };
    let to = dir.join(stored);
    fs::create_dir_all(dir.join("evidence")).map_err(fail)?;
    // The name is the content's hash, so a good copy never needs replacing.
    let new = !to.exists();
    if new {
        let mut part = Part::new(&dir.join("evidence"), "proof").map_err(fail)?;
        part.file().write_all(&proof.bytes).map_err(fail)?;
        part.finish(&to, false).map_err(fail)?;
    }
    if hash_file(&to).map_err(fail)? != stored[9..73] {
        return Err("The kept copy of this proof was changed. Remove it from the evidence folder and try again.".into());
    }
    Ok(new)
}

/// A private document must not stay behind for a permission that was never recorded.
fn discard(dir: &Path, proof: &Proof) {
    if let Some(stored) = &proof.stored {
        let _ = fs::remove_file(dir.join(stored));
    }
}

fn save_verify(ledger: &mut Ledger, now: DateTime<Utc>, grant: &str, proof: Proof) -> Result<()> {
    let mut event = proof.event;
    event["grant"] = grant.into();
    ledger.append(now, "verify", &event).map(|_| ())
}

/// Record what someone agreed to. It allows nothing until it is verified.
pub fn grant(_: &Path, config: &Value) -> Result<Value> {
    only(config, &["record", "kind", "subject", "name", "projects", "purposes", "uses", "territories", "starts", "expires", "note", "verify"])?;
    let kind = text(config, "kind")?.unwrap_or_else(|| "person".into());
    if kind != "person" && kind != "asset" {
        return Err("kind must be person or asset".into());
    }
    let subject = needed(config, "subject", "Say who or what this permission is for")?;
    let name = text(config, "name")?.unwrap_or_else(|| subject.clone());
    let projects = texts(config, "projects")?;
    let purposes = texts(config, "purposes")?;
    if projects.is_empty() || purposes.is_empty() {
        return Err("Name the projects and purposes this covers. Use any only if they agreed to any".into());
    }
    let (uses, territories) = (uses(config, true)?, territories(config)?);
    let proof = config.get("verify").filter(|v| !v.is_null()).map(proof).transpose()?;

    let (mut ledger, grants, now) = open(config, true)?;
    if let Some(g) = grants.all.iter().find(|g| g.subject == subject && (g.kind != kind || g.name != name)) {
        return Err(format!("\"{subject}\" already stands for {} ({}). Use another ID.", g.name, g.kind));
    }
    let starts = time(config, "starts", false)?.unwrap_or(now);
    let forever = text(config, "expires")?.is_some_and(|t| t.eq_ignore_ascii_case("never"));
    if forever && kind == "person" {
        return Err("A person's permission needs an end date".into());
    }
    let assumed = config.get("expires").is_none_or(Value::is_null);
    let end = if forever { None } else { time(config, "expires", true)? };
    let expires = match end {
        None if assumed => Some(starts.checked_add_signed(TimeDelta::days(365)).filter(in_range).ok_or("Choose an earlier start date")?),
        None if !forever => return Err("Add an end date, or leave it out for one year".into()),
        t => t,
    };
    if expires.is_some_and(|e| e <= starts || e <= now) {
        return Err("This permission would already be over. Check the dates.".into());
    }
    let id = format!("grant-{}", ledger.entries + 1);
    let note = text(config, "note")?;
    let new = proof.as_ref().map_or(Ok(false), |p| keep(&ledger.dir, p))?;
    let entry = ledger.append(now, "grant", &json!({"grant": id, "kind": kind, "subject": subject, "name": name,
        "projects": projects, "purposes": purposes, "uses": uses, "territories": territories, "starts": stamp(starts),
        "expires": expires.map(stamp), "note": note}))
        .inspect_err(|_| if let (true, Some(p)) = (new, &proof) { discard(&ledger.dir, p) })?;
    let verified = proof.is_some();
    if let Some(proof) = proof {
        save_verify(&mut ledger, now, &id, proof)
            .map_err(|e| format!("This permission was saved as {id} but is not verified yet, so it allows nothing. Verify {id} instead of adding it again. {e}"))?;
    }
    Ok(json!({"preset": "permission-grant", "grant": id, "entry": entry, "verified": verified, "uses": uses,
        "territories": territories, "starts": stamp(starts), "expires": expires.map(stamp), "expires_assumed": assumed,
        "position": ledger.position()}))
}

pub fn verify(_: &Path, config: &Value) -> Result<Value> {
    only(config, &["record", "grant", "method", "confirmed_by", "evidence", "statement"])?;
    let id = needed(config, "grant", "Choose the permission to verify")?;
    let mut rest = config.clone();
    rest.as_object_mut().unwrap().retain(|k, _| k != "record" && k != "grant");
    let proof = proof(&rest)?;
    let (mut ledger, grants, now) = open(config, false)?;
    let g = grants.get(&id).ok_or("There is no such permission")?;
    if g.revoked.is_some() {
        return Err("This permission was revoked. Record a new one.".into());
    }
    keep(&ledger.dir, &proof)?;
    save_verify(&mut ledger, now, &id, proof)?;
    Ok(json!({"preset": "permission-verify", "grant": id, "verified": true, "position": ledger.position()}))
}

/// Withdraw one grant, or everything for a person or asset. The next check already refuses.
pub fn revoke(_: &Path, config: &Value) -> Result<Value> {
    only(config, &["record", "grant", "subject", "reason", "revoked_by"])?;
    let (grant, subject) = (text(config, "grant")?, text(config, "subject")?);
    if grant.is_some() == subject.is_some() {
        return Err("Choose one permission, or one person or asset, to revoke".into());
    }
    let mut grants = Grants::default();
    let mut used: Vec<(String, Value)> = Vec::new();
    let mut ledger = Ledger::open(&local_path(&config["record"])?, false, |e| {
        if e.kind == "check" {
            let v = e.value()?;
            if v["allowed"] == true {
                let seen = json!({"project": v["project"], "uses": v["uses"], "item": v["item"], "at": stamp(e.at)});
                used.extend(strings(&v["grants"]).into_iter().map(|g| (g, seen.clone())));
            }
        }
        apply(&mut grants, e)
    })?;
    ledger.intact()?;
    // Revoking must work even when the clock is wrong.
    let now = ledger.now().or_else(|_| ledger.latest().ok_or("There is nothing to revoke"))?;
    let ids: Vec<String> = grants.all.iter().filter(|g| g.revoked.is_none())
        .filter(|g| grant.as_ref() == Some(&g.id) || subject.as_ref() == Some(&g.subject)).map(|g| g.id.clone()).collect();
    if ids.is_empty() {
        return Err("There is no current permission to revoke".into());
    }
    let entry = ledger.append(now, "revoke", &json!({"grants": ids, "subject": subject,
        "reason": text(config, "reason")?, "revoked_by": text(config, "revoked_by")?}))?;
    let gone: HashSet<&String> = ids.iter().collect();
    let used: Vec<Value> = used.into_iter().filter(|(g, _)| gone.contains(g)).map(|u| u.1).collect();
    Ok(json!({"preset": "permission-revoke", "revoked": ids, "entry": entry, "at": stamp(now), "already_used_in": used,
        "position": ledger.position()}))
}

/// How far a grant gets towards covering the request, and why it stops there.
struct Ask<'a> {
    project: &'a str,
    purpose: &'a str,
    territories: &'a [String],
    now: DateTime<Utc>,
    require_evidence: bool,
}

fn judge(g: &Grant, usage: &str, ask: &Ask) -> std::result::Result<(), (u8, String)> {
    let n = &g.name;
    let has = |list: &[String], want: &str| list.iter().any(|x| x.eq_ignore_ascii_case(ANY) || x.to_lowercase() == want.to_lowercase());
    let steps: [(bool, String); 8] = [
        (g.uses.iter().any(|u| u == usage), format!("{n} has not allowed {}", said(usage))),
        (has(&g.projects, ask.project), format!("{n} has not allowed {} in this project", said(usage))),
        (has(&g.purposes, ask.purpose), format!("{n} has not allowed {} for \"{}\"", said(usage), ask.purpose)),
        (g.territories.iter().any(|t| t == WORLD) || ask.territories.iter().all(|t| g.territories.contains(t)),
            format!("{n} has not allowed {} in every country requested ({})", said(usage), ask.territories.join(", "))),
        (g.revoked.is_none(), format!("{n}'s permission for {} was revoked", said(usage))),
        (g.verified.as_ref().is_some_and(|v| v.sha256.is_some() || !ask.require_evidence),
            format!("{n}'s permission for {} has not been verified{}", said(usage),
                if g.verified.is_some() { " with an attached document" } else { "" })),
        (g.starts <= ask.now, format!("{n}'s permission for {} has not started", said(usage))),
        (g.expires.is_none_or(|e| ask.now < e), format!("{n}'s permission for {} has expired", said(usage))),
    ];
    for (i, (ok, why)) in steps.into_iter().enumerate() {
        if !ok {
            return Err((i as u8, why));
        }
    }
    Ok(())
}

/// Each kept proof as it is now: its hash, or None if it is gone. Many grants can share one release.
#[derive(Default)]
struct Proofs(HashMap<String, Option<String>>);

impl Proofs {
    fn read(&mut self, dir: &Path, stored: &str) {
        if !self.0.contains_key(stored) {
            self.0.insert(stored.into(), hash_file(&dir.join(stored)).ok());
        }
    }
    /// None until it was read. A grant with nothing attached has nothing to check.
    fn good(&self, g: &Grant) -> Option<bool> {
        match &g.verified {
            Some(Verified { sha256: Some(want), stored: Some(stored), .. }) => self.0.get(stored).map(|h| h.as_ref() == Some(want)),
            _ => Some(true),
        }
    }
}

#[derive(Default)]
struct Decision {
    refused: Vec<Value>,
    used: BTreeSet<String>,
    bases: BTreeSet<String>,
    until: Option<DateTime<Utc>>,
    /// Proof to read before this decision can stand.
    unread: BTreeSet<String>,
}

fn decide(grants: &Grants, subjects: &[String], uses: &[String], ask: &Ask, proofs: &Proofs) -> Decision {
    let mut d = Decision::default();
    for subject in subjects {
        let theirs: Vec<&Grant> = grants.all.iter().filter(|g| g.subject == *subject).collect();
        for usage in uses {
            let (mut best, mut fits): (Option<(u8, String)>, _) = (None, Vec::new());
            for g in &theirs {
                match judge(g, usage, ask) {
                    Ok(()) => fits.push(*g),
                    Err(why) => if best.as_ref().is_none_or(|b| why.0 >= b.0) { best = Some(why) },
                }
            }
            // Prefer the grant that lasts longest, and read only the proof that decides.
            fits.sort_by_key(|g| Reverse(g.expires.unwrap_or(DateTime::<Utc>::MAX_UTC)));
            match fits.iter().find(|g| proofs.good(g) != Some(false)) {
                Some(g) => {
                    if proofs.good(g).is_none() {
                        d.unread.extend(g.verified.as_ref().and_then(|v| v.stored.clone()));
                    }
                    d.used.insert(g.id.clone());
                    d.bases.extend(g.verified.as_ref().map(|v| v.method.clone()));
                    d.until = match (d.until, g.expires) { (Some(a), Some(b)) => Some(a.min(b)), (a, b) => a.or(b) };
                }
                None => {
                    let why = match (fits.first(), best) {
                        (Some(g), _) => format!("The proof attached to {}'s permission is missing or was changed", g.name),
                        (None, Some(why)) => why.1,
                        (None, None) => format!("No permission is recorded for \"{subject}\""),
                    };
                    d.refused.push(json!({"subject": subject, "use": usage, "reason": why}));
                }
            }
        }
    }
    d
}

/// Ask before anything touches someone's voice, face or identity, before dubbing, and again just before
/// the result is saved, because a permission can be withdrawn while a long job runs. The decision is in
/// the record before it is returned. Proceed only if `allowed` is true; an error also means no.
pub fn check(config: &Value) -> Result<Value> {
    only(config, &["record", "subjects", "project", "purpose", "uses", "territories", "item", "require_evidence"])?;
    let subjects = texts(config, "subjects")?;
    if subjects.is_empty() {
        return Err("Say whose voice, face or work this uses".into());
    }
    let project = needed(config, "project", "Say which project this is for")?;
    let purpose = needed(config, "purpose", "Say what this is for")?;
    if project.eq_ignore_ascii_case(ANY) || purpose.eq_ignore_ascii_case(ANY) {
        return Err("Ask about one project and one purpose".into());
    }
    let (uses, territories) = (uses(config, false)?, territories(config)?);
    let (item, require_evidence) = (text(config, "item")?, flag(config, "require_evidence")?);
    let mut proofs = Proofs::default();
    let mut opened = open(config, false)?;
    let d = loop {
        let (ledger, grants, now) = &opened;
        let ask = Ask { project: &project, purpose: &purpose, territories: &territories, now: *now, require_evidence };
        let d = decide(grants, &subjects, &uses, &ask, &proofs);
        if d.unread.is_empty() {
            break d;
        }
        let dir = ledger.dir.clone();
        let size: u64 = d.unread.iter().filter_map(|p| fs::metadata(dir.join(p)).ok()).map(|m| m.len()).sum();
        if size > QUICK {
            // Let go of the record while reading, then decide again on what it says by then.
            drop(opened);
            d.unread.iter().for_each(|p| proofs.read(&dir, p));
            opened = open(config, false)?;
        } else {
            d.unread.iter().for_each(|p| proofs.read(&dir, p));
        }
    };
    let (mut ledger, _, now) = opened;
    let Decision { refused, used, bases, until, .. } = d;
    let allowed = refused.is_empty();
    let entry = ledger.append(now, "check", &json!({"allowed": allowed, "subjects": subjects, "project": project,
        "purpose": purpose, "uses": uses, "territories": territories, "item": item, "grants": used, "refused": refused}))?;
    Ok(json!({"preset": "permission-check", "allowed": allowed, "refused": refused, "grants": used, "verified_by": bases,
        "valid_until": until.filter(|_| allowed).map(stamp), "checked_at": stamp(now), "entry": entry,
        "check_again_before_saving": true, "position": ledger.position()}))
}

/// `check` for Rust callers: anything but a clear yes is an error with a sentence to show.
pub fn require(config: &Value) -> Result<()> {
    let r = check(config)?;
    if r["allowed"] == true {
        return Ok(());
    }
    let why: Vec<_> = r["refused"].as_array().into_iter().flatten().filter_map(|x| x["reason"].as_str()).collect();
    Err(format!("{}.", why.join(". ")))
}

pub fn check_job(_: &Path, config: &Value) -> Result<Value> {
    check(config)
}

fn status(g: &Grant, now: DateTime<Utc>) -> &'static str {
    if g.revoked.is_some() {
        "revoked"
    } else if g.expires.is_some_and(|e| now >= e) {
        "expired"
    } else if g.verified.is_none() {
        "not verified"
    } else if now < g.starts {
        "not started"
    } else {
        "current"
    }
}

fn describe(g: &Grant, now: DateTime<Utc>) -> Value {
    json!({"grant": g.id, "kind": g.kind, "subject": g.subject, "name": g.name, "status": status(g, now),
        "projects": g.projects, "purposes": g.purposes, "uses": g.uses, "territories": g.territories,
        "starts": stamp(g.starts), "expires": g.expires.map(stamp), "revoked": g.revoked.map(stamp),
        "verified_by": g.verified.as_ref().map(|v| &v.method)})
}

/// Every grant and where it stands today, for a panel to show.
pub fn list(_: &Path, config: &Value) -> Result<Value> {
    only(config, &["record", "subject"])?;
    let subject = text(config, "subject")?;
    let mut grants = Grants::default();
    let ledger = Ledger::view(&local_path(&config["record"])?, |e| apply(&mut grants, e))?;
    ledger.intact()?;
    let now = ledger.now()?;
    let shown: Vec<_> = grants.all.iter().filter(|g| subject.as_ref().is_none_or(|s| *s == g.subject)).map(|g| describe(g, now)).collect();
    let uses: Vec<_> = USES.iter().map(|u| json!({"use": u.0, "group": u.1, "label": u.2})).collect();
    Ok(json!({"preset": "permission-list", "grants": shown, "uses": uses, "position": ledger.position()}))
}

fn sentence(kind: &str, v: &Value) -> String {
    let list = |k: &str| strings(&v[k]).join(", ");
    let s = |k: &str| v[k].as_str().unwrap_or("").to_owned();
    match kind {
        "grant" => format!("{} for {} ({}): {}. Projects: {}. Purposes: {}. Where: {}. From {} to {}.{}", s("grant"), s("name"),
            s("kind"), list("uses"), list("projects"), list("purposes"), list("territories"), s("starts"),
            v["expires"].as_str().unwrap_or("no end date"), v["note"].as_str().map(|n| format!(" Note: {n}")).unwrap_or_default()),
        "verify" => format!("{} confirmed by {} ({}).{}{}", s("grant"), s("confirmed_by"), s("method"),
            v["statement"].as_str().map(|t| format!(" Statement: {t}.")).unwrap_or_default(),
            v["evidence"]["name"].as_str().map(|n| format!(" Proof: {n}, SHA-256 {}.", v["evidence"]["sha256"].as_str().unwrap_or("")))
                .unwrap_or_default()),
        "revoke" => format!("{} revoked{}.{}", list("grants"), v["revoked_by"].as_str().map(|b| format!(" by {b}")).unwrap_or_default(),
            v["reason"].as_str().map(|r| format!(" Reason: {r}")).unwrap_or_default()),
        "check" => {
            let why: Vec<_> = v["refused"].as_array().into_iter().flatten().filter_map(|r| r["reason"].as_str()).collect();
            format!("{}: {} for {} in {}, for {}, {}.{}{}", if v["allowed"] == true { "Allowed" } else { "Refused" }, list("uses"),
                list("subjects"), s("project"), s("purpose"), list("territories"),
                v["item"].as_str().map(|i| format!(" Item: {i}.")).unwrap_or_default(),
                if why.is_empty() { format!(" Under {}.", list("grants")) } else { format!(" {}.", why.join(". ")) })
        }
        "reseal" => format!("Record sealed again after \"{}\". Every permission must be verified again. Reason: {}", s("problem"), s("reason")),
        _ => v.to_string(),
    }
}

/// Export the whole record to read, to open in a spreadsheet, and to verify somewhere else.
pub fn audit(output: &Path, config: &Value) -> Result<Value> {
    let ours = ["audit.txt", "audit.csv", "audit.part", LOG, HEAD].map(|n| output.join(n));
    if let Some(p) = ours.iter().find(|p| p.exists()) {
        return Err(format!("The job folder already has a file named {}. Use a new one.", p.file_name().unwrap_or_default().to_string_lossy()));
    }
    // Only what this job made is removed again, not a file that somebody saved here in the meantime.
    let mut made = Vec::new();
    export(output, config, &mut made).inspect_err(|_| made.iter().for_each(|p| { let _ = fs::remove_file(p); }))
}

fn export(output: &Path, config: &Value, made: &mut Vec<PathBuf>) -> Result<Value> {
    let mut create = |name: &str| {
        let path = output.join(name);
        File::create_new(&path).inspect(|_| made.push(path))
    };
    only(config, &["record", "expected"])?;
    let expected = config.get("expected").filter(|v| !v.is_null());
    let expected = expected.map(|v| {
        only(v, &["entry", "hash"])?;
        Ok::<_, String>((v["entry"].as_u64().ok_or("expected needs an entry number")?, needed(v, "hash", "expected needs a hash")?))
    }).transpose()?;
    let fail = |e: std::io::Error| format!("Cannot export the permission record: {e}");
    // A spreadsheet runs a cell that starts like a formula.
    let cell = |s: &str| format!("\"{}{}\"", if s.starts_with(['=', '+', '-', '@']) { "'" } else { "" }, s.replace('"', "\"\""));
    let mut csv = std::io::BufWriter::new(create("audit.csv").map_err(fail)?);
    let body_path = output.join("audit.part");
    let mut body = std::io::BufWriter::new(create("audit.part").map_err(fail)?);
    csv.write_all("\u{feff}Entry,Time (UTC),Type,Details,Hash\r\n".as_bytes()).map_err(fail)?;
    let (mut grants, mut anchor) = (Grants::default(), None);
    let mut counts = [0u64; 2];
    let mut ledger = Ledger::view(&local_path(&config["record"])?, |e| {
        let v = e.value()?;
        if e.kind == "check" {
            counts[(v["allowed"] != true) as usize] += 1;
        }
        if expected.as_ref().is_some_and(|x| x.0 == e.number) {
            anchor = Some(e.hash.to_owned());
        }
        let said = sentence(e.kind, &v);
        writeln!(body, "{}  {}  {}\r\n    {}\r", e.number, stamp(e.at), e.kind, said).map_err(fail)?;
        write!(csv, "{},{},{},{},{}\r\n", e.number, stamp(e.at), e.kind, cell(&said), e.hash).map_err(fail)?;
        apply(&mut grants, e)
    })?;
    csv.flush().and_then(|_| body.flush()).map_err(fail)?;
    drop(body);
    let mut problems: Vec<String> = ledger.problem.iter().cloned().collect();
    if let Some((n, want)) = &expected {
        match &anchor {
            None => problems.push(format!("The record no longer has entry {n}, which was noted earlier")),
            Some(found) if !found.eq_ignore_ascii_case(want) => problems.push(format!("Entry {n} is not the one noted earlier. The record was rewritten")),
            _ => (),
        }
    }
    let intact = problems.is_empty();
    // An export holds no private documents, so only the original record can be checked for them. An
    // original whose evidence folder is gone has lost its proof.
    let evidence = ledger.dir.join("evidence").is_dir() || !ledger.dir.join("audit.csv").is_file();
    let mut proofs = Proofs::default();
    let mut lost = BTreeSet::new();
    for g in grants.all.iter().filter(|_| evidence) {
        if let Some(stored) = g.verified.as_ref().and_then(|v| v.stored.as_ref()) {
            proofs.read(&ledger.dir, stored);
            if proofs.good(g) == Some(false) {
                lost.insert(g.id.as_str());
            }
        }
    }
    let listed = lost.iter().copied().collect::<Vec<_>>().join(", ");
    let now = Utc::now();
    let mut out = std::io::BufWriter::new(create("audit.txt").map_err(fail)?);
    let mut head = format!("Permission record\r\nExported {}\r\n{} entries. {} checks allowed, {} refused.\r\n", stamp(now), ledger.entries, counts[0], counts[1]);
    head += &if intact {
        let found = if !lost.is_empty() { "The entries were not changed, but proof was." } else if evidence { "No change was found." }
            else { "No change was found in the entries. Proof was not checked, because an exported copy does not include it." };
        format!("{found} Last entry {}, hash {}\r\n", ledger.entries, ledger.head)
    } else {
        format!("DO NOT RELY ON THIS RECORD. {}.\r\nOnly the entries before the problem are listed.\r\n", problems.join(". "))
    };
    if !lost.is_empty() {
        let said = format!("The attached proof is missing or was changed for {listed}");
        head += &format!("{said}. Nothing is allowed under a permission without its proof.\r\n");
        problems.push(said);
    }
    head += "To check for a rewrite later, keep that number and hash somewhere else.\r\n\r\nPermissions\r\n";
    for g in &grants.all {
        let proof = if lost.contains(g.id.as_str()) { ", proof missing or changed" } else { "" };
        head += &format!("    {}  {}{proof}  {}: {}. Ends {}\r\n", g.id, status(g, now), g.name, g.uses.join(", "), g.expires.map_or("never".into(), stamp));
    }
    head += "\r\nHistory\r\n";
    out.write_all(head.as_bytes()).map_err(fail)?;
    std::io::copy(&mut File::open(&body_path).map_err(fail)?, &mut out).map_err(fail)?;
    out.flush().map_err(fail)?;
    fs::remove_file(&body_path).map_err(fail)?;
    ledger.copy_to(&mut create)?;
    Ok(json!({"preset": "permission-audit", "intact": intact, "problems": problems, "entries": ledger.entries,
        "allowed": counts[0], "refused": counts[1], "grants": grants.all.iter().map(|g| describe(g, now)).collect::<Vec<_>>(),
        "evidence_checked": evidence, "evidence_missing_or_changed": lost, "position": ledger.position(),
        "files": ["audit.txt", "audit.csv", LOG]}))
}

/// Accept a record that lost its seal or its last entries. Nothing is allowed afterwards until each
/// permission is verified again, because a revocation may be among what was lost.
pub fn reseal(_: &Path, config: &Value) -> Result<Value> {
    only(config, &["record", "reason", "confirm"])?;
    let reason = needed(config, "reason", "Say why the record needs a new seal")?;
    if !flag(config, "confirm")? {
        return Err("Confirm that every permission must be verified again".into());
    }
    let mut ledger = Ledger::open(&local_path(&config["record"])?, false, |_| Ok(()))?;
    let clock = ledger.now().err();
    let problem = match (&ledger.problem, clock) {
        (Some(p), _) if ledger.can_reseal => p.clone(),
        (Some(p), _) => return Err(format!("{p}. This record cannot be repaired. Export it, then start a new one.")),
        (None, Some(_)) => "The clock was wrong".into(),
        (None, None) => return Err("The record is intact and needs no new seal".into()),
    };
    let entry = ledger.append(Utc::now(), "reseal", &json!({"problem": problem, "reason": reason}))?;
    Ok(json!({"preset": "permission-reseal", "entry": entry, "problem": problem, "verify_again": true, "position": ledger.position()}))
}
