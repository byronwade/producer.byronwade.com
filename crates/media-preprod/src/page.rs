//! The printable call sheet. One plain file with no scripts and nothing loaded from elsewhere.
use serde_json::Value;

const STYLE: &str = include_str!("callsheet.css");

fn safe(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;").replace('\n', "<br>")
}

fn plain(v: &Value) -> String {
    v.as_str().map(safe).unwrap_or_default()
}

/// A value, or words that say why it is not here. Never color alone.
fn fact(v: &Value) -> String {
    match v["state"].as_str() {
        Some("shown") => plain(&v["value"]),
        Some("missing") => "<span class=\"open\">Missing</span>".into(),
        Some("not_approved") => "<span class=\"open\">Not approved yet</span>".into(),
        Some("private") => "<span class=\"kept\">Kept private</span>".into(),
        _ => String::new(),
    }
}

fn wrap(tag: &str, class: &str, inner: &str) -> String {
    if inner.is_empty() { String::new() } else { format!("<{tag} class=\"{class}\">{inner}</{tag}>") }
}

fn list<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v[key].as_array().map_or(&[], Vec::as_slice)
}

fn contact(p: &Value) -> String {
    let mut out = String::new();
    if let Some(n) = p["phone"].as_str() {
        let dial: String = n.chars().filter(|c| c.is_ascii_digit() || *c == '+').collect();
        out += &format!("<a href=\"tel:{dial}\">{}</a>", safe(n));
    }
    if let Some(e) = p["email"].as_str() {
        out += &format!("<a href=\"mailto:{}\">{}</a>", safe(e), safe(e));
    }
    out + &wrap("span", "quiet", &plain(&p["address"])) + &wrap("span", "quiet", &plain(&p["private_notes"]))
}

/// One table shape for cast and crew, so names and calls line up down the page.
fn people(title: &str, first: &str, rows: &[&Value], on_set: bool) -> String {
    if rows.is_empty() {
        return String::new();
    }
    let mut head = format!("<th scope=\"col\" class=\"role\">{first}</th><th scope=\"col\" class=\"name\">Name</th><th scope=\"col\" class=\"call\">Call</th>");
    if on_set {
        head += "<th scope=\"col\" class=\"set\">On set</th>";
    }
    let body: String = rows.iter().map(|p| {
        let role = if on_set { plain(&p["character"]) } else { plain(&p["role"]) };
        let role = if role.is_empty() { plain(&p["role"]) } else { role };
        let mut row = format!("<td class=\"role\">{role}</td><td class=\"name\"><span class=\"who\">{}</span>{}{}</td><td class=\"time call\">{}</td>",
            fact(&p["name"]), wrap("span", "quiet", &plain(&p["notes"])), wrap("div", "reach", &contact(p)), fact(&p["call"]));
        if on_set {
            let set = plain(&p["on_set"]);
            row += &format!("<td class=\"time set\">{}</td>", if set.is_empty() { String::new() } else { format!("<span class=\"phone\">On set </span>{set}") });
        }
        format!("<tr>{row}</tr>")
    }).collect();
    format!("<section><h2>{title}</h2><table class=\"people{}\"><thead><tr>{head}</tr></thead><tbody>{body}</tbody></table></section>", if on_set { " cast" } else { "" })
}

pub fn html(v: &Value) -> String {
    let private = v["copy"] == "private";
    let title = fact(&v["title"]);
    let count = match (v["day"].as_u64(), v["days"].as_u64()) {
        (Some(n), Some(of)) => format!("Shoot day {n} of {of}"),
        (Some(n), None) => format!("Shoot day {n}"),
        _ => String::new(),
    };
    let company = plain(&v["company"]);
    let line: Vec<String> = [count, company].into_iter().filter(|s| !s.is_empty()).collect();
    let mut b = String::new();
    if private {
        b += "<p class=\"private\">Private copy. It holds personal details, so do not forward or post it.</p>";
    }
    b += &format!("<header><p class=\"title\">{title}</p><h1>{}</h1>{}</header>", plain(&v["date_long"]), wrap("p", "quiet", &line.join(", ")));

    let times = &v["times"];
    let rest: String = ["first_shot", "meal", "wrap", "sunrise", "sunset"].iter().filter(|k| !times[**k].is_null())
        .map(|k| format!("<div><dt>{}</dt><dd>{}</dd></div>", plain(&times[*k]["label"]), fact(&times[*k]))).collect();
    b += &format!("<section class=\"times\"><h2 class=\"hidden\">Times</h2><dl><div class=\"main\"><dt>Call</dt><dd>{}</dd></div>{rest}</dl></section>", fact(&times["call"]));

    let spots: String = list(v, "locations").iter().map(|l| {
        let parking = plain(&l["parking"]);
        let parking = if parking.is_empty() { parking } else { format!("<span class=\"quiet\">Parking</span> {parking}") };
        format!("<div class=\"spot\"><p class=\"strong\">{}</p>{}{}{}</div>", fact(&l["name"]), wrap("p", "", &fact(&l["address"])), wrap("p", "", &parking), wrap("p", "", &plain(&l["notes"])))
    }).collect();
    let safety = &v["safety"];
    let safe_rows = format!("<div><dt>Emergency</dt><dd>{}</dd></div><div><dt>Hospital</dt><dd>{}{}</dd></div>{}", fact(&safety["emergency"]), fact(&safety["hospital"]),
        wrap("span", "quiet", &plain(&safety["hospital_address"])),
        if safety["first_aid"].is_null() { String::new() } else { format!("<div><dt>First aid</dt><dd>{}</dd></div>", plain(&safety["first_aid"])) });
    let office = &v["public_contact"];
    let office = if office.is_null() { String::new() } else {
        let label = plain(&office["label"]);
        format!("<div><dt>{}</dt><dd>{}</dd></div>", if label.is_empty() { "Questions" } else { &label }, fact(&office["value"]))
    };
    b += &format!("<div class=\"pair\"><section><h2>Location</h2>{spots}</section><section><h2>Weather and safety</h2><dl class=\"facts\"><div><dt>Weather</dt><dd>{}</dd></div>{safe_rows}{office}</dl></section></div>", fact(&v["weather"]));

    let notes: String = list(v, "notes").iter().map(|n| format!("<li>{}</li>", plain(n))).collect();
    if !notes.is_empty() {
        b += &format!("<section><h2>Notes</h2><ul>{notes}</ul></section>");
    }

    let scenes = list(v, "scenes");
    let several = scenes.iter().any(|s| s["location"] != scenes[0]["location"]);
    let rows: String = scenes.iter().map(|s| {
        let light = match s["light"].as_str() { Some("day") => "Day", Some("night") => "Night", _ => "" };
        let place = [if several { plain(&s["location"]) } else { String::new() }, light.to_string()].into_iter().filter(|x| !x.is_empty() && *x != plain(&s["set"])).collect::<Vec<_>>().join(", ");
        let cast = list(s, "cast").iter().map(plain).collect::<Vec<_>>().join(", ");
        format!("<tr><td class=\"time call\">{}</td><td class=\"scene\"><span class=\"phone\">Scene </span>{}</td><td class=\"what\"><p><span class=\"strong\">{}</span>{}</p>{}</td><td class=\"with\">{cast}</td></tr>",
            fact(&s["start"]), s["number"].as_str().map(safe).unwrap_or_default(), plain(&s["set"]), if place.is_empty() { String::new() } else { format!(" <span class=\"quiet\">{place}</span>") }, wrap("p", "", &plain(&s["description"])))
    }).collect();
    b += "<section><h2>Scenes</h2>";
    b += &if rows.is_empty() { "<p><span class=\"open\">Missing</span></p>".to_string() } else {
        format!("<table class=\"scenes\"><thead><tr><th scope=\"col\" class=\"time\">Start</th><th scope=\"col\">Scene</th><th scope=\"col\">Set</th><th scope=\"col\">Cast</th></tr></thead><tbody>{rows}</tbody></table>")
    };
    b += "</section>";

    let (cast, crew) = (list(v, "cast"), list(v, "crew"));
    b += &people("Cast", "Character", &cast.iter().collect::<Vec<_>>(), true);
    let mut departments: Vec<&Value> = Vec::new();
    crew.iter().for_each(|p| if !departments.contains(&&p["department"]) { departments.push(&p["department"]) });
    for d in departments {
        let name = plain(d);
        b += &people(if name.is_empty() { "Crew" } else { &name }, "Role", &crew.iter().filter(|p| p["department"] == *d).collect::<Vec<_>>(), false);
    }

    let needed: String = list(v, "still_needed").iter().map(|n| format!("<li>{}</li>", plain(&n["message"]))).collect();
    if !needed.is_empty() {
        b += &format!("<section class=\"needed\"><h2>Still to confirm</h2><ul>{needed}</ul></section>");
    }
    if !private {
        b += "<footer>Personal contact details are left out of this copy unless someone agreed to share them.</footer>";
    }
    let name = v["title"]["value"].as_str().map(safe).unwrap_or_else(|| "Untitled".into());
    format!("<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\n<meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'\">\n<meta name=\"robots\" content=\"noindex\">\n<meta name=\"format-detection\" content=\"telephone=no\">\n<title>{}Call sheet, {name}, {}</title>\n<style>\n{STYLE}</style>\n</head>\n<body>\n<main>{b}</main>\n</body>\n</html>\n",
        if private { "Private. " } else { "" }, plain(&v["date_long"]))
}
