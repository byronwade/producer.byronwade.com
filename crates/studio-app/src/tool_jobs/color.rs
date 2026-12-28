//! Automatic color correction, shot matching, and looks from a reference picture.
//! Runs `media-color` with `lut: "none"` so every result maps cleanly onto Studio's
//! five color sliders and built-in look without writing loose LUT files.
use super::{
    run,
    tools::{explain, About, Takes, UNREADABLE},
};
use crate::StudioResult;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::{collections::HashSet, path::Path};

pub(crate) const AUTO: &str = "auto-color";
pub(crate) const MATCH: &str = "match-color";
pub(crate) const LOOK: &str = "copy-look";

pub(crate) fn needs_reference(tool_id: &str) -> bool {
    matches!(tool_id, MATCH | LOOK)
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum LookName {
    Neutral,
    Warm,
    Cool,
}
impl LookName {
    fn as_str(self) -> &'static str {
        match self {
            Self::Neutral => "neutral",
            Self::Warm => "warm",
            Self::Cool => "cool",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
enum WhiteBalance {
    Auto,
    Keep,
    Neutral,
}
impl WhiteBalance {
    fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Keep => "keep",
            Self::Neutral => "neutral",
        }
    }
}
fn default_wb() -> WhiteBalance {
    WhiteBalance::Auto
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
enum MatchPart {
    Exposure,
    WhiteBalance,
    Contrast,
    Saturation,
}
impl MatchPart {
    fn as_str(self) -> &'static str {
        match self {
            Self::Exposure => "exposure",
            Self::WhiteBalance => "white_balance",
            Self::Contrast => "contrast",
            Self::Saturation => "saturation",
        }
    }
}
fn default_parts() -> Vec<MatchPart> {
    vec![
        MatchPart::Exposure,
        MatchPart::WhiteBalance,
        MatchPart::Contrast,
        MatchPart::Saturation,
    ]
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
enum CastMode {
    Respect,
    Match,
}
impl CastMode {
    fn as_str(self) -> &'static str {
        match self {
            Self::Respect => "respect",
            Self::Match => "match",
        }
    }
}
fn default_cast() -> CastMode {
    CastMode::Respect
}

fn yes() -> bool {
    true
}
fn full() -> f64 {
    1.0
}
fn look_strength() -> f64 {
    0.8
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct GradeInput {
    exposure: Option<f64>,
    contrast: Option<f64>,
    temperature: Option<f64>,
    tint: Option<f64>,
    saturation: Option<f64>,
    look: Option<LookName>,
}

fn bounded(v: Option<f64>, lo: f64, hi: f64, what: &str) -> StudioResult<()> {
    if let Some(n) = v {
        if !n.is_finite() || !(lo..=hi).contains(&n) {
            return Err(format!("Choose a valid {what} value."));
        }
    }
    Ok(())
}

impl GradeInput {
    fn validate(&self) -> StudioResult<()> {
        bounded(self.exposure, -2.0, 2.0, "exposure")?;
        bounded(self.contrast, -1.0, 1.0, "contrast")?;
        bounded(self.temperature, -1.0, 1.0, "temperature")?;
        bounded(self.tint, -1.0, 1.0, "tint")?;
        bounded(self.saturation, -1.0, 2.0, "saturation")?;
        Ok(())
    }

    fn to_json(&self) -> Value {
        let mut map = Map::new();
        for (key, value) in [
            ("exposure", self.exposure),
            ("contrast", self.contrast),
            ("temperature", self.temperature),
            ("tint", self.tint),
            ("saturation", self.saturation),
        ] {
            if let Some(n) = value {
                map.insert(key.into(), json!(n));
            }
        }
        if let Some(look) = self.look {
            map.insert("look".into(), json!(look.as_str()));
        }
        Value::Object(map)
    }
}

fn check_trim(start: Option<f64>, end: Option<f64>) -> StudioResult<()> {
    bounded(start, 0.0, 1e7, "start time")?;
    bounded(end, 0.0, 1e7, "end time")?;
    if let Some(e) = end {
        if e <= start.unwrap_or(0.0) {
            return Err("A shot must end after it starts.".into());
        }
    }
    Ok(())
}

fn check_gray(gray: Option<[f64; 4]>) -> StudioResult<()> {
    if let Some([x, y, w, h]) = gray {
        let valid = [x, y, w, h].iter().all(|v| v.is_finite())
            && x >= 0.0
            && y >= 0.0
            && w >= 0.005
            && h >= 0.005
            && x + w <= 1.0001
            && y + h <= 1.0001;
        if !valid {
            return Err("Pick a neutral area inside the picture.".into());
        }
    }
    Ok(())
}

fn build_shot(
    start: Option<f64>,
    end: Option<f64>,
    gray: Option<[f64; 4]>,
    manual: Option<&GradeInput>,
    grade: Option<&GradeInput>,
) -> Value {
    let mut shot = Map::new();
    if let Some(s) = start {
        shot.insert("start".into(), json!(s));
    }
    if let Some(e) = end {
        shot.insert("end".into(), json!(e));
    }
    if let Some(g) = gray {
        shot.insert("gray".into(), json!(g));
    }
    if let Some(m) = manual {
        let obj = m.to_json();
        if obj.as_object().is_some_and(|o| !o.is_empty()) {
            shot.insert("manual".into(), obj);
        }
    }
    if let Some(g) = grade {
        let obj = g.to_json();
        if obj.as_object().is_some_and(|o| !o.is_empty()) {
            shot.insert("grade".into(), obj);
        }
    }
    // Always explicit so media-color never warns about a missing external LUT.
    shot.insert("lut".into(), Value::Null);
    Value::Object(shot)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AutoAsked {
    #[serde(default = "default_wb")]
    white_balance: WhiteBalance,
    #[serde(default = "yes")]
    exposure: bool,
    #[serde(default = "full")]
    strength: f64,
    start: Option<f64>,
    end: Option<f64>,
    gray: Option<[f64; 4]>,
    manual: Option<GradeInput>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MatchAsked {
    #[serde(default = "default_parts")]
    parts: Vec<MatchPart>,
    #[serde(default = "default_cast")]
    cast: CastMode,
    #[serde(default = "full")]
    strength: f64,
    start: Option<f64>,
    end: Option<f64>,
    manual: Option<GradeInput>,
    reference_start: Option<f64>,
    reference_end: Option<f64>,
    reference_grade: Option<GradeInput>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LookAsked {
    #[serde(default = "look_strength")]
    strength: f64,
    start: Option<f64>,
    end: Option<f64>,
    grade: Option<GradeInput>,
    reference_start: Option<f64>,
    reference_end: Option<f64>,
    reference_grade: Option<GradeInput>,
}

pub(super) fn auto_settings(asked: &Value, about: &About) -> StudioResult<Value> {
    if !about.video {
        return Err("This clip has no picture to color-correct.".into());
    }
    let a: AutoAsked = serde_json::from_value(asked.clone())
        .map_err(|_| "Check the color settings and try again.")?;
    bounded(Some(a.strength), 0.0, 1.0, "strength")?;
    check_trim(a.start, a.end)?;
    check_gray(a.gray)?;
    if let Some(m) = &a.manual {
        m.validate()?;
    }
    let shot = build_shot(a.start, a.end, a.gray, a.manual.as_ref(), None);
    Ok(json!({
        "shots": [shot],
        "white_balance": a.white_balance.as_str(),
        "exposure": a.exposure,
        "strength": a.strength,
        "lut": "none",
        "preview": false,
    }))
}

pub(super) fn match_settings(asked: &Value, about: &About) -> StudioResult<Value> {
    if !about.video {
        return Err("This clip has no picture to color-correct.".into());
    }
    let m: MatchAsked = serde_json::from_value(asked.clone())
        .map_err(|_| "Check the shot-matching settings and try again.")?;
    let unique: HashSet<_> = m.parts.iter().copied().collect();
    if m.parts.is_empty() || unique.len() != m.parts.len() {
        return Err("Choose at least one part to match.".into());
    }
    bounded(Some(m.strength), 0.0, 1.0, "strength")?;
    check_trim(m.start, m.end)?;
    check_trim(m.reference_start, m.reference_end)?;
    if let Some(manual) = &m.manual {
        manual.validate()?;
    }
    if let Some(rg) = &m.reference_grade {
        rg.validate()?;
    }
    let shot = build_shot(m.start, m.end, None, m.manual.as_ref(), None);
    let reference = build_shot(
        m.reference_start,
        m.reference_end,
        None,
        None,
        m.reference_grade.as_ref(),
    );
    let parts: Vec<&str> = m.parts.iter().map(|p| p.as_str()).collect();
    Ok(json!({
        "shots": [shot],
        "reference": reference,
        "match": parts,
        "cast": m.cast.as_str(),
        "strength": m.strength,
        "lut": "none",
        "preview": false,
    }))
}

pub(super) fn look_settings(asked: &Value, about: &About) -> StudioResult<Value> {
    if !about.video {
        return Err("This clip has no picture to color-correct.".into());
    }
    let l: LookAsked = serde_json::from_value(asked.clone())
        .map_err(|_| "Check the look settings and try again.")?;
    bounded(Some(l.strength), 0.0, 1.0, "strength")?;
    check_trim(l.start, l.end)?;
    check_trim(l.reference_start, l.reference_end)?;
    if let Some(g) = &l.grade {
        g.validate()?;
    }
    if let Some(rg) = &l.reference_grade {
        rg.validate()?;
    }
    let shot = build_shot(l.start, l.end, None, None, l.grade.as_ref());
    let reference = build_shot(
        l.reference_start,
        l.reference_end,
        None,
        None,
        l.reference_grade.as_ref(),
    );
    Ok(json!({
        "shots": [shot],
        "reference": reference,
        "strength": l.strength,
        "lut": "none",
        "preview": false,
    }))
}

/// Inject the verified reference clip path right before launching `media-color`.
pub(crate) fn prepare(settings: &mut Value, reference: &Path) {
    if let Some(obj) = settings.get_mut("reference").and_then(Value::as_object_mut) {
        obj.insert("file".into(), json!(reference));
    }
}

fn round2(v: f64) -> f64 {
    let r = (v * 100.0).round() / 100.0;
    if r == 0.0 { 0.0 } else { r }
}

fn read_grade(value: &Value) -> StudioResult<Value> {
    let obj = value.as_object().ok_or(UNREADABLE)?;
    let num_field = |key: &str, lo: f64, hi: f64| -> StudioResult<f64> {
        let n = obj
            .get(key)
            .and_then(Value::as_f64)
            .filter(|n| n.is_finite() && (lo..=hi).contains(n))
            .ok_or(UNREADABLE)?;
        Ok(round2(n))
    };
    let look = match obj.get("look").and_then(Value::as_str) {
        Some(name @ ("neutral" | "warm" | "cool")) => name,
        None => "neutral",
        _ => return Err(UNREADABLE.into()),
    };
    Ok(json!({
        "exposure": num_field("exposure", -2.0, 2.0)?,
        "contrast": num_field("contrast", -1.0, 1.0)?,
        "temperature": num_field("temperature", -1.0, 1.0)?,
        "tint": num_field("tint", -1.0, 1.0)?,
        "saturation": num_field("saturation", -1.0, 2.0)?,
        "look": look,
    }))
}

fn finite_num(value: &Value) -> Option<f64> {
    value.as_f64().filter(|n| n.is_finite()).map(round2)
}

fn scrub_warnings(lists: &[Option<&Value>]) -> Vec<Value> {
    let mut out = Vec::new();
    for list in lists.iter().flatten() {
        let Some(items) = list.as_array() else { continue };
        for w in items.iter().take(24) {
            let code = w.get("code").and_then(Value::as_str).unwrap_or("");
            let msg = if code == "sliders_fall_short" {
                "The five color sliders can only approximate part of this correction; fine-tune by eye if needed.".to_owned()
            } else if let Some(raw) = w.get("message").and_then(Value::as_str) {
                run::plain(raw, &[])
            } else {
                continue;
            };
            let clean_code: String = code
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
                .take(48)
                .collect();
            out.push(json!({ "code": clean_code, "message": msg }));
        }
    }
    out
}

fn first_shot(raw: &Value) -> StudioResult<&Value> {
    let shot = raw["shots"].get(0).ok_or(UNREADABLE)?;
    if let Some(err) = shot["error"].as_str().filter(|s| !s.is_empty()) {
        return Err(explain(Takes::Clip, err).text);
    }
    Ok(shot)
}

pub(super) fn auto_result(raw: &Value, _: &About, _: &Path) -> StudioResult<Value> {
    let shot = first_shot(raw)?;
    let grade = read_grade(&shot["grade"])?;
    let if_not_intended = match shot.get("if_not_intended") {
        Some(v) if !v.is_null() => Some(read_grade(v)?),
        _ => None,
    };
    let m = &shot["measured"];
    let measured = json!({
        "by": m["by"].as_str().filter(|s| matches!(*s, "chart" | "marked gray" | "picture")),
        "light": m["light"].as_str().filter(|s| matches!(*s, "even" | "unknown" | "sunset" | "colored" | "mixed")),
        "exposure_stops": finite_num(&m["exposure_stops"]),
        "blown_percent": finite_num(&m["blown_percent"]),
        "black_percent": finite_num(&m["black_percent"]),
    });
    Ok(json!({
        "grade": grade,
        "if_not_intended": if_not_intended,
        "slider_difference": finite_num(&shot["slider_difference"]),
        "measured": measured,
        "warnings": scrub_warnings(&[raw.get("warnings"), shot.get("warnings")]),
    }))
}

pub(super) fn match_result(raw: &Value, _: &About, _: &Path) -> StudioResult<Value> {
    let shot = first_shot(raw)?;
    let grade = read_grade(&shot["grade"])?;
    let m = &shot["measured"];
    let measured = json!({
        "distance_before": finite_num(&m["distance_before"]),
        "distance_after": finite_num(&m["distance_after"]),
        "shared_colors": finite_num(&m["shared_colors"]),
        "exposure_stops": finite_num(&m["exposure_stops"]),
    });
    Ok(json!({
        "grade": grade,
        "slider_difference": finite_num(&shot["slider_difference"]),
        "measured": measured,
        "warnings": scrub_warnings(&[raw.get("warnings"), shot.get("warnings")]),
    }))
}

pub(super) fn look_result(raw: &Value, _: &About, _: &Path) -> StudioResult<Value> {
    let shot = first_shot(raw)?;
    let grade = read_grade(&shot["one_grade"])?;
    let look_grade = read_grade(&raw["look"]["grade"])?;
    let s = &raw["scopes"];
    let measured = json!({
        "distance_before": finite_num(&s["distance_before"]),
        "distance_after": finite_num(&s["distance_after"]),
        "strength": finite_num(&raw["look"]["strength"]),
    });
    Ok(json!({
        "grade": grade,
        "look_grade": look_grade,
        "slider_difference": finite_num(&shot["one_grade_difference"]),
        "measured": measured,
        "warnings": scrub_warnings(&[raw.get("warnings"), shot.get("warnings")]),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video() -> About {
        About {
            title: "Clip".into(),
            video: true,
            audio: true,
            ..About::default()
        }
    }

    fn audio_only() -> About {
        About {
            title: "Voice".into(),
            video: false,
            audio: true,
            ..About::default()
        }
    }

    #[test]
    fn settings_enforce_bounds_keys_and_video() {
        let auto = auto_settings(
            &json!({"white_balance":"neutral","exposure":true,"strength":0.7,"start":1.0,"end":4.5,"gray":[0.1,0.2,0.1,0.1],"manual":{"contrast":0.2}}),
            &video(),
        )
        .unwrap();
        assert_eq!(auto["lut"], "none");
        assert_eq!(auto["preview"], false);
        assert_eq!(auto["shots"][0]["lut"], Value::Null);
        assert_eq!(auto["shots"][0]["manual"], json!({"contrast":0.2}));
        assert!(auto["shots"][0].get("file").is_none());

        assert!(auto_settings(&json!({}), &audio_only()).is_err());
        assert!(match_settings(&json!({}), &audio_only()).is_err());
        assert!(look_settings(&json!({}), &audio_only()).is_err());

        for bad in [
            json!({"file":"C:/secret.mp4"}),
            json!({"lut":"after_sliders"}),
            json!({"strength":1.5}),
            json!({"strength":-0.1}),
            json!({"white_balance":"daylight"}),
            json!({"start":5.0,"end":4.0}),
            json!({"start":-1.0}),
            json!({"gray":[0.9,0.2,0.2,0.1]}),
            json!({"gray":[0.2,0.2,0.001,0.1]}),
            json!({"manual":{"exposure":3.0}}),
            json!({"manual":{"lut":"x.cube"}}),
        ] {
            assert!(auto_settings(&bad, &video()).is_err(), "{bad}");
        }

        let matched = match_settings(
            &json!({"parts":["exposure","white_balance"],"cast":"match","strength":0.5,"reference_grade":{"exposure":0.3,"look":"warm"}}),
            &video(),
        )
        .unwrap();
        assert_eq!(matched["lut"], "none");
        assert_eq!(matched["match"], json!(["exposure", "white_balance"]));
        assert_eq!(matched["reference"]["lut"], Value::Null);
        assert_eq!(matched["reference"]["grade"], json!({"exposure":0.3,"look":"warm"}));
        for bad in [
            json!({"parts":[]}),
            json!({"parts":["exposure","exposure"]}),
            json!({"parts":["hue"]}),
            json!({"cast":"force"}),
            json!({"reference":"C:/other.mp4"}),
            json!({"reference_start":4.0,"reference_end":2.0}),
        ] {
            assert!(match_settings(&bad, &video()).is_err(), "{bad}");
        }

        let look = look_settings(
            &json!({"strength":0.8,"start":0.5,"end":3.0,"grade":{"exposure":-0.2},"reference_start":1.0,"reference_end":2.0}),
            &video(),
        )
        .unwrap();
        assert_eq!(look["lut"], "none");
        assert_eq!(look["shots"][0]["lut"], Value::Null);
        assert_eq!(look["reference"]["lut"], Value::Null);
        assert!(look.get("start").is_none());
        assert!(look.get("grade").is_none());
        assert!(look_settings(&json!({"strength":2.0}), &video()).is_err());
        assert!(look_settings(&json!({"shots":[]}), &video()).is_err());

        let mut injected = matched.clone();
        prepare(&mut injected, Path::new(r"C:\Media\ref.mp4"));
        assert_eq!(injected["reference"]["file"], r"C:\Media\ref.mp4");
    }

    #[test]
    fn results_strip_paths_rewrite_warnings_and_reject_bad_answers() {
        let dir = Path::new("");
        let auto_raw = json!({
            "shots":[{
                "file": r"C:\Users\Jo Smith\clip.mp4",
                "grade":{"exposure":0.666,"contrast":0.124,"temperature":-0.001,"tint":0.0,"saturation":0.1,"look":"neutral"},
                "if_not_intended":{"exposure":0.5,"contrast":0.0,"temperature":0.22,"tint":-0.04,"saturation":0.0,"look":"warm"},
                "slider_difference":2.345,
                "measured":{"by":"picture","light":"sunset","exposure_stops":0.67,"blown_percent":1.23,"black_percent":0.0},
                "warnings":[
                    {"code":"sliders_fall_short","message":"Allow a color file to finish it."},
                    {"code":"intended_color","message":r"Saw warm sun in C:\Users\Jo Smith\clip.mp4: keep."}
                ]
            }]
        });
        let a = auto_result(&auto_raw, &video(), dir).unwrap();
        assert_eq!(a["grade"]["exposure"], 0.67);
        assert_eq!(a["grade"]["temperature"], 0.0);
        assert_eq!(a["if_not_intended"]["look"], "warm");
        assert!(!a.to_string().contains("Jo Smith"));
        assert!(a["warnings"][0]["message"].as_str().unwrap().contains("five color sliders"));
        assert!(!a["warnings"][0]["message"].as_str().unwrap().contains("color file"));
        assert!(a["warnings"][1]["message"].as_str().unwrap().contains("the file"));

        let err_raw = json!({"shots":[{"error":"This is an HDR file. Convert it first."}]});
        assert!(auto_result(&err_raw, &video(), dir).unwrap_err().contains("HDR"));
        assert!(auto_result(&json!({"shots":[]}), &video(), dir).is_err());

        let match_raw = json!({
            "reference":{"file":r"C:\Secret\ref.mp4"},
            "shots":[{
                "file":r"C:\Secret\a.mp4",
                "grade":{"exposure":-0.25,"contrast":0.05,"temperature":0.15,"tint":-0.02,"saturation":0.08,"look":"neutral"},
                "slider_difference":0.8,
                "measured":{"distance_before":14.23,"distance_after":2.41,"shared_colors":0.84,"exposure_stops":-0.3},
                "warnings":[]
            }],
            "warnings":[]
        });
        let m = match_result(&match_raw, &video(), dir).unwrap();
        assert!(!m.to_string().contains("Secret"));
        assert_eq!(m["measured"]["distance_after"], 2.41);

        let look_raw = json!({
            "look":{"grade":{"exposure":0.1,"contrast":0.2,"temperature":0.1,"tint":0.0,"saturation":0.15,"look":"neutral"},"strength":0.8},
            "scopes":{"distance_before":11.8,"distance_after":3.9},
            "shots":[{
                "file":r"C:\Secret\a.mp4",
                "one_grade":{"exposure":0.3,"contrast":0.25,"temperature":0.12,"tint":-0.01,"saturation":0.18,"look":"neutral"},
                "one_grade_difference":1.1,
                "warnings":[]
            }],
            "warnings":[]
        });
        let l = look_result(&look_raw, &video(), dir).unwrap();
        assert_eq!(l["grade"]["exposure"], 0.3);
        assert_eq!(l["look_grade"]["contrast"], 0.2);
        assert!(!l.to_string().contains("Secret"));
        assert!(look_result(&json!({"look":{"grade":{}},"shots":[{"grade":{}}]}), &video(), dir).is_err());
    }
}
