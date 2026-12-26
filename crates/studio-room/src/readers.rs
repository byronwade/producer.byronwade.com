//! Turns the plain JSON of code that already knows devices into looks and abilities. Nothing here is a dependency on
//! that code, and nothing here talks to a device.
use serde_json::Value as Json;

/// Text from outside, on one line and not endless.
fn text(v: &Json) -> String {
    line(v, 160)
}

fn line(v: &Json, most: usize) -> String {
    let line: String = v.as_str().unwrap_or("").chars().filter(|c| !c.is_control()).take(most).collect();
    line.trim().into()
}

/// 0 in a report means that nobody counted.
fn number(v: &Json) -> Option<f64> {
    v.as_f64().filter(|n| n.is_finite() && *n > 0.0)
}

fn list(v: &Json) -> &[Json] {
    let all = v.as_array().map_or(&[][..], Vec::as_slice);
    &all[..all.len().min(40)]
}

/// `crates/camera-link`: phones and tablets in a browser.
pub mod camera_link {
    use super::{line, list, number, text, Json};
    use crate::{plain, Ability, Answer, Connection, DeviceKind, End, Health, KeyIs, Known, Live, Look, Ms, Picture, Says, Seen, Setting, Shape, Source, Tried, What, Word};

    pub const PROVIDER: &str = "camera-link";
    /// The name of the fact that says what a recording lacks.
    pub const PROBLEMS: &str = "problems in the recording";

    /// The device rows of `Link::state`. Without `online` in every row the look is only partial.
    pub fn look(devices: &Json, when: Ms) -> Result<Look, String> {
        let Some(rows) = devices.as_array() else { return plain("That is not a list of phones.") };
        let seen = rows.iter().map(seen).collect::<Result<Vec<_>, _>>()?;
        let complete = rows.iter().all(|r| r["online"].is_boolean());
        Ok(Look { provider: PROVIDER.into(), when, end: if complete { End::Complete } else { End::Partial }, seen })
    }

    /// One row, for the moment a phone has paired.
    pub fn seen(device: &Json) -> Result<Seen, String> {
        let Some(id) = device["id"].as_str().filter(|id| !id.is_empty()) else {
            return plain("A phone in the list has no pairing id.");
        };
        let trouble = device["stage"]["stage"] == "problem";
        // Every other stage is a test or a recording, also one that this reader does not know yet.
        let idle = |stage: &str| matches!(stage, "waiting" | "ready" | "done" | "problem");
        let working = device["stage"]["stage"].as_str().is_some_and(|stage| !idle(stage));
        Ok(Seen {
            key: Some(id.into()),
            key_is: KeyIs::Pairing,
            place: String::new(),
            kind: DeviceKind::Camera,
            says: Says { name: text(&device["name"]), model: text(&device["system"]), role: text(&device["role"]) },
            live: Live {
                connection: match device["online"].as_bool() {
                    Some(true) if working => Connection::InUse,
                    Some(true) => Connection::Connected,
                    Some(false) => Connection::Away,
                    None => Connection::Unknown,
                },
                health: if trouble { Health::Problem } else { Health::Unknown },
                why: if trouble { text(&device["stage"]["text"]) } else { String::new() },
                ..Live::default()
            },
        })
    }

    /// The pairing id and what one camera test found out. Reads `report.json`, version 1. No row can be set, because
    /// the phone program cannot send a phone a setting.
    pub fn abilities(report: &Json) -> Result<(String, Vec<Ability>), String> {
        let about = &report["about"];
        match report["version"].as_u64() {
            Some(1) => {}
            Some(n) if n > 1 => return plain("This camera test was made by a newer LogicCut."),
            _ => return plain("That is not a camera test."),
        }
        let device = about["device"].as_str().unwrap_or("");
        let (false, Some(when)) = (device.is_empty(), about["started"].as_u64().filter(|when| *when > 0)) else {
            return plain("This camera test does not say which phone it is about, and when.");
        };
        let cut = about["interrupted"] == true;
        let test = Test { when, cut, report: text(&about["id"]), part: text(&report["reported_by_browser"]["camera"]["label"]) };
        let mut rows = test.file(report);
        rows.extend(test.browser(&report["reported_by_browser"]));
        rows.retain(|r| r.check().is_ok());
        Ok((device.into(), rows))
    }

    struct Test {
        when: Ms,
        /// It stopped before its end.
        cut: bool,
        report: String,
        /// The camera that was tested, in the words of the browser.
        part: String,
    }

    impl Test {
        fn known(&self, by: Source, more: &str) -> Known {
            Known { by, name: format!("Camera test{}{more}", if self.cut { ", interrupted" } else { "" }), when: self.when, report: self.report.clone() }
        }

        fn row(&self, what: What, answer: Answer, value: Option<Shape>, by: Source) -> Ability {
            Ability { what, part: self.part.clone(), answer, value, set: None, known: self.known(by, "") }
        }

        fn fact(&self, what: What, value: Setting) -> Ability {
            self.row(what, Answer::Yes, Some(Shape::Fact { value }), Source::File)
        }

        fn tried(&self, what: Word, list: Vec<Tried>, by: Source) -> Option<Ability> {
            let answer = Tried::answer(&list);
            (!list.is_empty()).then(|| self.row(What::Word(what), answer, Some(Shape::Tried { list }), by))
        }

        /// What LogicCut found when it opened the recorded file.
        fn file(&self, report: &Json) -> Vec<Ability> {
            let file = &report["measured_in_file"];
            if !file.is_object() {
                return vec![];
            }
            let mut rows = vec![];
            let mut problems: Vec<String> = list(&file["damage"]).iter().map(text).filter(|t| !t.is_empty()).collect();
            // The phone program looks for gaps in the whole file, and only its answer counts.
            let whole = report["complete"].as_str();
            let why = match line(&report["why"], 400) {
                why if !why.is_empty() => why,
                _ if whole == Some("no") => "The recording is not whole.".into(),
                _ => "It does not say whether the recording is whole.".into(),
            };
            if whole == Some("no") {
                problems.insert(0, why.clone());
            }
            let sizes: Vec<String> = list(&file["sizes"]).iter().filter_map(picture).map(|p| Setting::Picture(p).to_string()).collect();
            if sizes.len() > 1 {
                problems.push(format!("The picture size changed: {}.", sizes.join(", ")));
            } else if let Some(p) = picture(file) {
                // With pictures missing, the rate of the file is not the rate of the phone.
                rows.push(self.fact(What::Word(Word::RecordedPicture), Setting::Picture(Picture { fps: p.fps.filter(|_| whole != Some("no")), ..p })));
            }
            let (format, container) = (format!("{} {}", codec(&file["codec"]), text(&file["profile"])), text(&file["container"]));
            if !format.trim().is_empty() && !container.is_empty() {
                rows.push(self.fact(What::Word(Word::RecordedFormat), Setting::Text(format!("{} in {container}", format.trim()))));
            }
            let sound = &file["audio"];
            if number(&sound["seconds"]).is_some() {
                let rate = number(&sound["sample_rate"]).map_or(String::new(), |r| format!("{} kHz", r / 1000.0));
                let channels = number(&sound["channels"]).map_or(String::new(), |n| if n == 1.0 { "mono".into() } else { format!("{n} channels") });
                let parts: Vec<String> = [codec(&sound["codec"]), rate, channels].into_iter().filter(|p| !p.is_empty()).collect();
                rows.push(self.fact(What::Word(Word::RecordedSound), Setting::Text(parts.join(", "))));
            } else if sound.is_null() && !self.cut {
                rows.push(self.row(What::Word(Word::RecordedSound), Answer::No, None, Source::File));
            }
            let what = What::Other(PROBLEMS.into());
            rows.push(if !problems.is_empty() {
                self.fact(what, Setting::Text(problems.join(" ").chars().take(500).collect()))
            } else if whole == Some("yes") {
                self.fact(what, Setting::Text("none found".into()))
            } else {
                Ability { known: self.known(Source::File, &format!(". {why}")), ..self.row(what, Answer::Unknown, None, Source::File) }
            });
            rows
        }

        /// What the page on the phone tried, and what its browser only claims.
        fn browser(&self, page: &Json) -> Vec<Ability> {
            let mut rows = vec![];
            let modes = list(&page["modes"]).iter().filter_map(|m| {
                let (asked, got) = (picture(&m["asked"])?, picture(&m["delivered"]));
                let long = |p: &Picture| (p.width.max(p.height), p.width.min(p.height));
                let works = match (&got, asked.fps) {
                    // Refused. A picture without a size means that nobody could tell.
                    (None, _) => m["delivered"].is_null().then_some(false),
                    (Some(g), _) if long(g) != long(&asked) => Some(false),
                    (Some(g), Some(wanted)) => g.fps.map(|fps| fps >= wanted * 0.9),
                    (Some(_), None) => None,
                };
                Some(Tried { asked: Setting::Picture(asked), got: got.map(Setting::Picture), works, why: text(&m["reason"]), when: self.when })
            });
            rows.extend(self.tried(Word::Picture, modes.collect(), Source::Frames));
            if let Some(largest) = picture(&page["camera"]["offered"]) {
                let listed = Shape::Choices { list: vec![Setting::Picture(largest)] };
                rows.push(Ability { known: self.known(Source::Browser, ", the largest size it lists"), ..self.row(What::Word(Word::Picture), Answer::Yes, Some(listed), Source::Browser) });
            }
            let formats = list(&page["formats"]).iter().filter(|f| !text(&f["type"]).is_empty()).map(|f| {
                let claimed = f["claimed"] == true;
                let why = if claimed { text(&f["reason"]) } else { "The browser does not offer it, so it was not tried.".into() };
                Tried { asked: Setting::Text(text(&f["type"])), got: None, works: claimed.then_some(f["recorded"] == true), why, when: self.when }
            });
            rows.extend(self.tried(Word::Format, formats.collect(), Source::Browser));
            for (key, word) in [("focus", Word::Focus), ("exposure", Word::Exposure), ("whiteBalance", Word::WhiteBalance), ("torch", Word::Torch), ("zoom", Word::Zoom)] {
                let control = &page["controls"][key];
                let tries = |labels: &Json, works: bool| -> Vec<Tried> {
                    let asked = list(labels).iter().filter_map(|label| setting(word, label.as_str()?));
                    asked.map(|asked| Tried { got: works.then(|| asked.clone()), asked, works: Some(works), why: String::new(), when: self.when }).collect()
                };
                match control["offered"].as_bool() {
                    // The phone itself may still have it.
                    Some(false) => rows.push(Ability { known: Known { name: "This browser does not offer it".into(), ..self.known(Source::Nobody, "") }, ..self.row(What::Word(word), Answer::Unknown, None, Source::Nobody) }),
                    Some(true) => rows.extend(self.tried(word, [tries(&control["worked"], true), tries(&control["refused"], false)].concat(), Source::Browser)),
                    None => {}
                }
            }
            let storage = &page["storage"];
            let row = |answer, value, more: &str| Ability { part: String::new(), known: self.known(Source::Browser, more), ..self.row(What::Word(Word::Storage), answer, value, Source::Browser) };
            match (storage["works"].as_bool(), number(&storage["quota"])) {
                (Some(true), Some(most)) => rows.push(row(Answer::Yes, Some(Shape::Fact { value: Setting::Number(most) }), ". What the browser allows this page, not free space")),
                (Some(false), _) => rows.push(row(Answer::No, None, &format!(". {}", text(&storage["reason"])))),
                _ => {}
            }
            rows
        }
    }

    /// The controls in the words of the page (`web/probe.js`).
    fn setting(word: Word, label: &str) -> Option<Setting> {
        Some(match (word, label) {
            (Word::Zoom, _) => Setting::Number(label.rsplit(' ').next()?.parse().ok()?),
            (Word::Torch, "on" | "off") => Setting::On(label == "on"),
            (_, "continuous") => Setting::Text("auto".into()),
            (_, "single-shot") => Setting::Text("once".into()),
            (_, "none") => Setting::Text("locked".into()),
            (_, "manual") => Setting::Text("manual".into()),
            _ => return None,
        })
    }

    fn picture(v: &Json) -> Option<Picture> {
        let side = |key: &str| v[key].as_u64().and_then(|n| u32::try_from(n).ok()).filter(|n| *n > 0);
        Some(Picture { width: side("width")?, height: side("height")?, fps: number(&v["fps"]) })
    }

    fn codec(v: &Json) -> String {
        match text(v).as_str() {
            "h264" => "H.264".into(),
            short @ ("hevc" | "vp8" | "vp9" | "av1" | "aac" | "alac") => short.to_uppercase(),
            other => other.into(),
        }
    }
}

/// The lists that `obs-bridge` already makes.
pub mod obs {
    use super::{text, Json};
    use crate::{Connection, DeviceKind, End, KeyIs, Live, Look, Ms, Says, Seen, Use};

    pub const CAMERAS: &str = "windows-camera";
    pub const SOUND: &str = "windows-sound";
    pub const DROIDCAM: &str = "droidcam";
    pub const SCREENS: &str = "screen";
    pub const APP_SOUND: &str = "app-sound";

    /// Choices in the lists of OBS that are no device.
    const NO_DEVICE: [&str; 3] = ["default", "dev_id_wifi", "DUMMY"];

    fn device(kind: DeviceKind, key_is: KeyIs, key: String, name: String, connection: Connection) -> Seen {
        let place = if key_is == KeyIs::Address { key.clone() } else { String::new() };
        // Windows names a camera by its model.
        let model = if (kind, key_is) == (DeviceKind::Camera, KeyIs::Port) { name.clone() } else { String::new() };
        Seen { key: Some(key), key_is, place, kind, says: Says { name, model, role: String::new() }, live: Live { connection, ..Live::default() } }
    }

    fn listed(all: &Json, kind: DeviceKind, key_is: KeyIs, connection: Connection, key: impl Fn(&str) -> String) -> Vec<Seen> {
        let of = |r: &Json| Some((r["device_id"].as_str().filter(|id| !id.is_empty() && !NO_DEVICE.contains(id))?.to_owned(), text(&r["name"])));
        all.as_array().into_iter().flatten().filter_map(of).map(|(id, name)| device(kind, key_is, key(&id), name, connection)).collect()
    }

    fn look(provider: &str, when: Ms, end: End, seen: Vec<Seen>) -> Look {
        Look { provider: provider.into(), when, end, seen }
    }

    fn failed(provider: &str, when: Ms, why: &str) -> Look {
        look(provider, when, End::Failed(why.into()), vec![])
    }

    /// `phase4_list_cameras`: Windows cameras, screens and the USB phones of DroidCam.
    pub fn cameras(list: &Json, when: Ms) -> Vec<Look> {
        let live = list["obs_live"] == true;
        let of_kind = |kind: &str| Json::Array(list["connected_cameras"].as_array().into_iter().flatten().filter(|r| r["kind"] == kind).cloned().collect());
        let windows = if live && list["dshow_loaded"] == true && list["connected_cameras"].is_array() {
            look(CAMERAS, when, End::Complete, listed(&of_kind("dshow_input"), DeviceKind::Camera, KeyIs::Port, Connection::Connected, str::to_owned))
        } else {
            failed(CAMERAS, when, "The part of OBS that lists cameras is not running.")
        };
        // The list of screens is also empty when that part of OBS did not load. This row says that it did.
        let screens = if live && of_kind("monitor_capture") != Json::Array(vec![]) {
            look(SCREENS, when, End::Complete, listed(&list["display_monitors"], DeviceKind::Screen, KeyIs::Port, Connection::Connected, str::to_owned))
        } else {
            failed(SCREENS, when, "The part of OBS that lists screens is not running.")
        };
        // This list is as old as the last search for phones, so it does not say who is here.
        let mut phones = phones(list, when);
        phones.seen.iter_mut().for_each(|s| s.live = Live { why: "Search for USB phones to see whether it is here.".into(), ..Live::default() });
        vec![windows, screens, phones]
    }

    /// The answer of `phone_discovery`, right after the person searched for USB phones. DroidCam never lists the phones
    /// it reaches by address, so this is never a complete look.
    pub fn phones(answer: &Json, when: Ms) -> Look {
        look(DROIDCAM, when, End::Partial, listed(&answer["droidcam_devices"], DeviceKind::Camera, KeyIs::Serial, Connection::Connected, |id| format!("usb:{id}")))
    }

    /// `phase4_list_microphones`, as `device_inventory` hands it over.
    pub fn microphones(list: &Json, when: Ms) -> Look {
        if list["obs_live"] != true || !list["microphones"].is_array() {
            return failed(SOUND, when, "The part of OBS that lists microphones is not running.");
        }
        look(SOUND, when, End::Complete, listed(&list["microphones"], DeviceKind::Microphone, KeyIs::Port, Connection::Connected, str::to_owned))
    }

    /// The sources of all scenes, as rows of `kind`, `name` and `settings`: which device each one uses. It is also the
    /// only place that knows the phones DroidCam reaches by address.
    pub fn sources(sources: &Json) -> Vec<Use> {
        sources.as_array().into_iter().flatten().filter_map(|s| used(s, &s["settings"])).collect()
    }

    /// The same keys as `identity` in `camera_hold.rs`.
    fn used(source: &Json, settings: &Json) -> Option<Use> {
        let id = |key: &str| settings[key].as_str().filter(|id| !id.is_empty() && !NO_DEVICE.contains(id)).map(str::to_owned);
        let port = |kind, key, name: &str| device(kind, KeyIs::Port, key, name.into(), Connection::Unknown);
        let phone = |key_is, key| device(DeviceKind::Camera, key_is, key, "Phone through DroidCam".into(), Connection::Unknown);
        let (provider, device) = match source["kind"].as_str()? {
            "dshow_input" => {
                let key = id("video_device_id")?;
                let name = part(key.split(':').next()?);
                (CAMERAS, port(DeviceKind::Camera, key, &name))
            }
            "droidcam_obs" if matches!(settings["cur_dev_type"].as_u64(), Some(2 | 3)) => (DROIDCAM, phone(KeyIs::Serial, format!("usb:{}", id("cur_dev_id")?))),
            "droidcam_obs" => (DROIDCAM, phone(KeyIs::Address, format!("{}:{}", id("wifi_ip")?, settings["app_port"].as_u64()?))),
            "monitor_capture" => (SCREENS, port(DeviceKind::Screen, id("monitor_id")?, "Screen")),
            "wasapi_input_capture" => (SOUND, port(DeviceKind::Microphone, id("device_id")?, "Microphone")),
            "wasapi_process_output_capture" => {
                let program = part(id("window")?.rsplit(':').next()?.trim());
                (APP_SOUND, device(DeviceKind::Sound, KeyIs::Name, program.to_lowercase(), program, Connection::Unknown))
            }
            _ => return None,
        };
        Some(Use { provider: provider.into(), source: text(&source["name"]), device })
    }

    /// OBS writes ":" and "#" in this way inside its ids.
    fn part(id: &str) -> String {
        id.replace("#3A", ":").replace("#22", "#")
    }
}
