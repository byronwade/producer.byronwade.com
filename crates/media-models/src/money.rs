//! What a paid request counts against the limits. This is the one place that decides it.
//!
//! A request counts the highest amount that is known for it: its estimate, its bill, or what the person entered. It counts for
//! the day and the month in which it was sent, from before it leaves, for good. Nothing that anyone clicks, types, removes or
//! restarts lowers that. As long as nobody knows what it really cost, it also counts on every later day.
use crate::{
    jobs::over,
    util::{parse_time, stamp, Money},
};
use serde_json::{json, Value};

fn amount(v: &Value) -> Option<Money> {
    v.as_str().and_then(Money::stored)
}

/// The highest bill of the service, or what the person entered last. The next clip of the model is priced with it.
pub fn known(rec: &Value) -> Money {
    amount(&rec["job"]["cost"]["charged"]).max(amount(&rec["job"]["cost"]["entered"])).unwrap_or_default()
}

/// A clip was made, whether or not Studio has the file.
pub fn made(rec: &Value) -> bool {
    rec["ready"] == true || rec["job"]["state"] == "finished"
}

/// Whether the paid request may have left this computer. A record that does not say so, that is unknown, or that has a bill or a clip,
/// counts as if it had.
pub fn left(rec: &Value) -> bool {
    rec["local"] != true && (rec["job"]["sends"] != 0 || rec["job"]["state"] == "unknown" || made(rec) || !rec["job"]["cost"]["charged"].is_null())
}

/// Studio sends it or follows it, so nothing about it waits for the person.
pub fn moving(rec: &Value) -> bool {
    !over(rec) && !matches!(rec["job"]["state"].as_str(), Some("unknown" | "needs_host"))
}

/// A question about this job is on its way, and what comes back is not on disk yet. It is written down before the question leaves,
/// and before the paid request does.
pub fn asking(rec: &Value) -> bool {
    rec["asking"] == true
}

/// Studio stopped while such a question was open, so a bill or a clip may be lost. It stops every paid clip until the person says
/// what this one cost. A later bill cannot tell whether it is the one that was lost.
pub fn lost(rec: &Value) -> bool {
    rec["lost"] == true
}

/// The service gave a cost that is not cash in the currency of the job, and the person has not said what it was.
pub fn unread(rec: &Value) -> bool {
    !rec["job"]["cost"]["unread"].is_null()
}

/// What it counts. The amount that was written down before is part of it, so a lower one that comes later changes nothing.
pub fn counted(rec: &Value) -> Money {
    if rec["local"] == true || over(rec) && !left(rec) {
        return Money(0);
    }
    let cost = &rec["job"]["cost"];
    known(rec).max(amount(&cost["counted"]).unwrap_or_default()).max(amount(&cost["estimate"]).unwrap_or(Money::TOP))
}

/// A bill came with its end. That a clip was made, that it failed, or that the service named a zero, is no bill.
pub fn billed(rec: &Value) -> bool {
    (over(rec) || made(rec)) && !unread(rec) && amount(&rec["job"]["cost"]["charged"]) > Some(Money(0))
}

/// Nobody knows what it really cost: there is no such bill, and the person entered nothing.
pub fn open(rec: &Value) -> bool {
    left(rec) && (lost(rec) || unread(rec) || rec["job"]["cost"]["entered"].is_null() && !billed(rec))
}

/// It counts on every day, and not only on the one on which it was sent.
pub fn daily(rec: &Value) -> bool {
    open(rec) || !over(rec) && !left(rec)
}

/// What the person can do about it. The page draws its buttons from this.
pub fn offers(rec: &Value) -> Vec<&'static str> {
    let j = &rec["job"];
    if !left(rec) || moving(rec) && !lost(rec) {
        return vec![];
    }
    let held = j["state"] == "needs_host";
    // By the number of the service or by a search, and with the plugin and its key.
    let way = (!j["task_id"].is_null() || rec["finds"] != false) && !matches!(j["error"]["code"].as_str(), Some("plugin" | "key"));
    let look = !moving(rec) && !held && way && (j["state"] != "finished" || open(rec));
    [(held, "host"), (look, "look"), (true, "cost")].into_iter().filter(|x| x.0).map(|x| x.1).collect()
}

/// What the clips of a plugin really cost, for the price of its next one.
pub fn past<'a>(jobs: impl Iterator<Item = &'a Value>, plugin: &str) -> Vec<Value> {
    let paid = |r: &&Value| r["job"]["connection"] == plugin && known(r) > Money(0);
    let one = |r: &Value| json!({"model": r["job"]["model"], "mode": r["job"]["mode"], "settings": r["made"]["settings"], "currency": r["job"]["cost"]["currency"], "known": known(r).to_string()});
    jobs.filter(paid).map(one).collect()
}

/// `print` stands for the cost as the service wrote it. Returns whether it is another one than the last that was not money.
pub fn new_text(rec: &mut Value, print: String) -> bool {
    let new = rec["print"] != print;
    if new {
        rec["print"] = json!(print);
        rec["answered"] = Value::Null;
    }
    new
}

/// Keep what the declared place says. It can only raise what counts. What is not money stays open until the person enters the
/// amount, whatever a later answer says.
pub fn report(rec: &mut Value, bill: crate::bills::Bill) {
    let before = amount(&rec["job"]["cost"]["charged"]);
    if let Some(cash) = bill.cash.filter(|c| before.is_none_or(|b| *c > b)) {
        rec["job"]["cost"]["charged"] = json!(cash.to_string());
    }
    // What the person has already answered is not asked again.
    if !bill.unread.is_empty() && rec["answered"] != json!(bill.unread) {
        rec["job"]["cost"]["unread"] = json!(bill.unread);
    }
}

/// The person says what it cost. That ends the stop and the carry-over onto later days, and nothing else.
pub fn enter(rec: &mut Value, sum: Money) {
    rec["job"]["cost"]["entered"] = json!(sum.to_string());
    rec["lost"] = json!(false);
    if unread(rec) {
        rec["answered"] = rec["job"]["cost"]["unread"].take();
    }
}

/// A record from an older version of Studio. It counts as much as it did there or more, on the same day. An estimate that was
/// given back there counts again, and a clip that was given up is looked for again.
pub fn adopt(rec: &mut Value) {
    let older = rec["finds"].is_null();
    let Some(o) = rec.as_object_mut() else { return };
    let gone = ["settled", "released", "highest", "returned", "refused", "keys", "opened", "hosts", "blank", "seen_bill", "stuck", "closed", "until"].map(|k| o.remove(k).unwrap_or_default());
    let [settled, released, highest, ..] = &gone;
    for (at, names) in [("/job", &["host_note", "settle", "checking", "cannot_ask"][..]), ("/job/error", &["service"]), ("/job/cost", &["told", "released"])] {
        if let Some(o) = rec.pointer_mut(at).and_then(Value::as_object_mut) {
            names.iter().for_each(|n| drop(o.remove(*n)));
        }
    }
    let cost = &mut rec["job"]["cost"];
    if amount(highest) > amount(&cost["charged"]) {
        cost["charged"] = highest.clone();
    }
    // The person settled it there. What they said ends the carry-over here too.
    if cost["entered"].is_null() {
        if *released == true || settled == "not_made" || settled == "reported" {
            cost["entered"] = json!("0.00");
        } else if settled == "charged" {
            let most = ["counted", "estimate", "charged"].iter().filter_map(|k| amount(&cost[*k])).max();
            cost["entered"] = json!(most.map(|m| m.to_string()));
        }
    }
    if cost["unread"].is_string() {
        cost["unread"] = if settled.is_null() { json!([{"amount": null, "unit": null, "why": "odd_number"}]) } else { Value::Null };
    }
    let held = older && rec["job"]["state"] == "needs_host";
    if held {
        rec["ready"] = json!(true);
    }
    let name = rec["name"].clone();
    let j = &mut rec["job"];
    if held || j["error"]["code"] == "charged" || j["words"] == "Released by you" {
        (j["state"], j["words"], j["error"]) = (json!("unknown"), json!("Needs a look"), Value::Null);
    }
    if older {
        (j["host"], j["new_key"]) = (Value::Null, json!(false));
        rec["finds"] = json!(true);
    }
    let j = &mut rec["job"];
    if j["searches"].is_null() {
        j["searches"] = json!([]);
    }
    // Nothing is being looked for before Studio has started.
    j["looking"] = json!(false);
    if j["service"].is_null() {
        j["service"] = name;
    }
    if rec["expected"].is_null() {
        // Nobody wrote down how long this service takes, so a day must do.
        let sent = rec["day"].as_str().or_else(|| rec["job"]["started"].as_str()).and_then(parse_time);
        rec["expected"] = json!(sent.map(|t| stamp(t + chrono::TimeDelta::days(1))));
    }
    show(rec);
}

/// Write down what counts, and for the page what the person can do.
pub fn show(rec: &mut Value) {
    let (counted, held, unknown) = (counted(rec).to_string(), open(rec) && !moving(rec), rec["job"]["state"] == "unknown");
    (rec["job"]["cost"]["counted"], rec["job"]["cost"]["held"]) = (json!(counted), json!(held));
    (rec["job"]["unchecked"], rec["job"]["offers"]) = (json!(lost(rec)), json!(offers(rec)));
    rec["job"]["sent"] = rec["day"].clone();
    // Until when an empty usage page says nothing about a clip that Studio lost.
    rec["job"]["wait"] = if unknown { rec["expected"].clone() } else { Value::Null };
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATES: [&str; 10] = ["queued", "sending", "waiting", "running", "downloading", "needs_host", "unknown", "finished", "failed", "cancelled"];

    fn job(state: &str, charged: Value, entered: Value) -> Value {
        json!({"finds": true, "local": false, "day": "2026-12-24T12:00:00Z", "job": {"id": "a", "state": state, "sends": 1, "cost": {"estimate": "1.175", "charged": charged, "entered": entered}}})
    }

    #[test]
    fn what_left_counts_its_highest_amount_in_every_state_and_never_less() {
        for state in STATES {
            for (charged, entered, need) in [(json!(null), json!(null), "1.175"), (json!(null), json!("0"), "1.175"), (json!("0"), json!("0"), "1.175"), (json!("0.80"), json!(null), "1.175"), (json!("2"), json!("0"), "2"), (json!("2"), json!("3"), "3")] {
                let mut r = job(state, charged, entered);
                show(&mut r);
                assert_eq!(r["job"]["cost"]["counted"], json!(Money::parse(need).unwrap().to_string()), "{r}");
                // The person types again, and lower. Then nothing about the clip is known any more.
                enter(&mut r, Money::parse("9").unwrap());
                show(&mut r);
                enter(&mut r, Money(0));
                (r["lost"], r["ready"]) = (json!(true), json!(false));
                show(&mut r);
                assert_eq!(counted(&r), Money::parse("9").unwrap(), "{r}");
                assert_eq!(known(&r), amount(&r["job"]["cost"]["charged"]).unwrap_or_default());
            }
        }
        let mut damaged = job("failed", json!(null), json!("0"));
        damaged["job"]["cost"]["estimate"] = json!("a lot");
        assert_eq!(counted(&damaged), Money::TOP);
        let mut unsent = job("failed", json!(null), json!(null));
        unsent["job"]["sends"] = json!(0);
        assert_eq!(counted(&unsent), Money(0));
    }

    #[test]
    fn an_older_record_counts_as_much_as_it_did_or_more_and_keeps_its_day() {
        for state in STATES {
            for old in [json!({}), json!({"released": true}), json!({"settled": "not_made"}), json!({"settled": "reported"}), json!({"settled": "charged"}), json!({"highest": "4", "released": true}), json!({"stuck": "key", "closed": true})] {
                let mut r = job(state, json!("0.50"), json!(null));
                r.as_object_mut().unwrap().remove("finds");
                r["job"]["cost"]["counted"] = json!(if old["highest"].is_null() { "0.50" } else { "4" });
                r["job"]["cost"]["released"] = json!(true);
                old.as_object().unwrap().iter().for_each(|(k, v)| r[k] = v.clone());
                adopt(&mut r);
                assert!(counted(&r) >= Money::parse(if old["highest"].is_null() { "1.175" } else { "4" }).unwrap(), "{r}");
                assert_eq!(r["day"], "2026-12-24T12:00:00Z");
                assert!(old.as_object().unwrap().keys().all(|k| r[k].is_null()) && r["job"]["cost"]["released"].is_null(), "{r}");
                // Read again, it says the same.
                let once = r.clone();
                adopt(&mut r);
                assert_eq!(r, once);
            }
        }
    }
}
