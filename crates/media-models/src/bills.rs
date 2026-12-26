//! The bill of one job, read only from the place that the plugin declares. Studio does not look for costs anywhere else.
//! What is not cash in the currency of the job is never guessed at: it is shown, and the person enters the amount.
use crate::{plugin::Charged, util::Money};
use serde_json::{json, Value};

#[derive(Default, Debug, PartialEq)]
pub struct Bill {
    /// The sum of the rows that are cash in the currency of the job.
    pub cash: Option<Money>,
    /// The rows that are not: `{"amount", "unit", "why"}`. `why` is `units`, `no_currency`, `other_currency` or `odd_number`.
    pub unread: Vec<Value>,
}

fn plain(v: &Value) -> String {
    v.as_str().map_or_else(|| v.to_string(), |t| t.trim().to_owned())
}

/// A number or a unit as the service wrote it, if it has the strict shape of one. Anything else is not repeated.
fn number(text: &str) -> Value {
    let fits = (1..=16).contains(&text.len()) && text.bytes().any(|b| b.is_ascii_digit()) && text.bytes().all(|b| b.is_ascii_digit() || b"+-.,eE".contains(&b));
    json!(fits.then_some(text))
}

fn unit(text: &str) -> Value {
    json!(((1..=16).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_alphabetic() || b == b'_')).then_some(text))
}

/// `own` is the currency of the job. `over` is true in an answer that ends it: before that, a row may still be empty.
/// The texts are the unread rows as the service wrote them, all of them. They are compared and told, and never saved.
pub fn read(json: &Value, place: &Charged, own: &str, over: bool) -> (Bill, Vec<String>) {
    let (mut bill, mut texts) = (Bill::default(), Vec::new());
    let rows = match json.pointer(&place.at) {
        Some(Value::Array(all)) => all.iter().collect(),
        Some(one) => vec![one],
        None => vec![],
    };
    for row in rows.into_iter().filter(|r| !r.is_null()) {
        let Some(amount) = row.pointer(&place.amount).filter(|v| !v.is_null()).map(plain) else {
            if over && !place.settles_later {
                bill.unread.push(json!({"amount": null, "unit": null, "why": "odd_number"}));
                texts.push(String::new());
            }
            continue;
        };
        let currency = place.currency.as_deref().and_then(|p| row.pointer(p)).filter(|v| !v.is_null()).map(plain).filter(|c| !c.is_empty());
        let cash = Money::written(&amount);
        // Nothing is nothing in every currency.
        if cash == Some(Money(0)) {
            bill.cash = Some(bill.cash.unwrap_or_default());
            continue;
        }
        // What the plugin does not call money is none, even when it names a currency.
        let money = place.unit.is_none() && place.only.iter().all(|(k, want)| row.get(k) == Some(want));
        let currency = currency.filter(|_| money);
        let why = match (&currency, cash) {
            _ if !money => "units",
            (_, None) => "odd_number",
            (None, _) => "no_currency",
            (Some(c), Some(sum)) if c.eq_ignore_ascii_case(own) => {
                bill.cash = Some(bill.cash.unwrap_or_default() + sum);
                continue;
            }
            _ => "other_currency",
        };
        texts.push(format!("{amount} {}", place.unit.as_ref().or(currency.as_ref()).map_or("", |t| t)).trim().to_owned());
        let name = place.unit.as_deref().or(currency.as_deref()).map_or(Value::Null, unit);
        bill.unread.push(json!({"amount": number(&amount), "unit": name, "why": why}));
    }
    bill.unread.truncate(5);
    (bill, texts)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(json: &Value, place: &Charged, own: &str, over: bool) -> Bill {
        super::read(json, place, own, over).0
    }

    fn place(more: Value) -> Charged {
        let mut all = json!({"at": "/data/bills", "amount": "/amount", "currency": "/currency"});
        all.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        serde_json::from_value(all).unwrap()
    }

    fn of(rows: Value) -> Bill {
        read(&json!({"data": {"bills": rows}, "cost": 99, "usage": {"charged_amount": "50.00", "currency": "USD"}}), &place(json!({})), "USD", true)
    }

    #[test]
    fn only_cash_in_the_own_currency_is_read() {
        assert_eq!(of(json!([{"amount": "1.20", "currency": "USD"}, {"amount": 0.3, "currency": "usd"}])), Bill { cash: Money::parse("1.50"), unread: vec![] });
        assert_eq!(of(json!({"amount": "1.2e1", "currency": "USD"})).cash, Money::parse("12"));
        assert_eq!(of(json!([])), Bill::default());
        for (row, why) in [
            (json!({"amount": "8", "currency": "CNY"}), "other_currency"),
            (json!({"amount": "8", "currency": "units"}), "other_currency"),
            (json!({"amount": "8"}), "no_currency"),
            (json!({"amount": "8", "currency": ""}), "no_currency"),
            (json!({"amount": "$8", "currency": "USD"}), "odd_number"),
            (json!({"amount": "-8", "currency": "USD"}), "odd_number"),
            (json!({"amount": "8,50", "currency": "USD"}), "odd_number"),
            (json!({"amount": {"value": 8}, "currency": "USD"}), "odd_number"),
            (json!({"currency": "USD"}), "odd_number"),
            (json!("8.00"), "odd_number"),
        ] {
            let bill = of(json!([row]));
            assert_eq!((bill.cash, bill.unread.len(), &bill.unread[0]["why"]), (None, 1, &json!(why)), "{row}");
        }
    }

    #[test]
    fn a_row_that_is_not_cash_is_told_beside_one_that_is() {
        let bill = of(json!([{"amount": "1.20", "currency": "USD"}, {"amount": "80", "currency": "unit"}]));
        assert_eq!(bill, Bill { cash: Money::parse("1.20"), unread: vec![json!({"amount": "80", "unit": "unit", "why": "other_currency"})] });
        // Free text is not repeated.
        assert_eq!(of(json!([{"amount": "call me", "currency": "see http://x"}])).unread, [json!({"amount": null, "unit": null, "why": "odd_number"})]);
    }

    #[test]
    fn units_are_never_turned_into_money() {
        let credits: Charged = serde_json::from_value(json!({"at": "/cost", "amount": "/credits", "unit": "credits"})).unwrap();
        assert_eq!(read(&json!({"cost": {"credits": 120}}), &credits, "USD", true).unread, [json!({"amount": "120", "unit": "credits", "why": "units"})]);
        assert_eq!(read(&json!({"cost": {"credits": 0}}), &credits, "USD", true).cash, Some(Money(0)));
    }

    #[test]
    fn only_rows_that_the_plugin_calls_money_are_read() {
        let only = place(json!({"where": {"kind": "cash"}}));
        let of = |rows: Value| read(&json!({"data": {"bills": rows}}), &only, "USD", true);
        let units = |row: Value| {
            let bill = of(json!([row, {"kind": "cash", "amount": "1.20", "currency": "USD"}]));
            assert_eq!(bill, Bill { cash: Money::parse("1.20"), unread: vec![json!({"amount": "5", "unit": null, "why": "units"})] }, "{row}");
        };
        units(json!({"kind": "unit", "amount": "5", "currency": "USD"}));
        units(json!({"kind": "unit", "amount": "5"}));
        units(json!({"amount": "5", "currency": "USD"}));
        assert_eq!(of(json!([{"kind": "unit", "amount": "0"}])).cash, Some(Money(0)));
    }

    #[test]
    fn a_bill_that_settles_later_is_no_odd_number() {
        let later = |more: Value| {
            let mut all = json!({"at": "/usage", "amount": "/credits", "unit": "credits"});
            all.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            read(&json!({"usage": {"credits": null}}), &serde_json::from_value(all).unwrap(), "USD", true)
        };
        assert_eq!(later(json!({"settles_later": true})), Bill::default());
        assert_eq!(later(json!({})).unread.len(), 1);
    }

    #[test]
    fn an_empty_row_waits_for_the_end() {
        let json = json!({"data": {"bills": [{"currency": "USD"}]}});
        assert_eq!(read(&json, &place(json!({})), "USD", false), Bill::default());
        assert_eq!(read(&json, &place(json!({})), "USD", true).unread.len(), 1);
    }
}
