//! A tiny program that follows the engine contract, for tests. It is copied under each engine's name and answers
//! with small made-up results. `behave.json` beside it can make one preset fail, crash, hang or answer badly,
//! and `calls.jsonl` lists every start, so a test can see what really ran.
use serde_json::{json, Value};
use std::{fs, io::Write, path::Path, time::Duration};

fn main() {
    if std::env::args().nth(1).as_deref() == Some("helper") {
        return std::thread::sleep(Duration::from_secs(600));
    }
    media_core::cli(&PRESETS.map(|p| (p, job as media_core::Job)));
}

const PRESETS: [&str; 32] = [
    "transcribe", "search", "selects", "social", "multicam", "project-render", "deliver", "silence", "fillers", "edit", "preview", "captions-attach", "captions-fit",
    "captions-burn", "sync", "cleanup", "diarize", "loudness", "qc", "reframe", "library-scan", "library-query", "library-duplicates", "library-edit", "slate", "animatic",
    "script-parse", "script-breakdown", "script-shots", "credentials-sign", "schedule", "call-sheet",
];

#[allow(clippy::zombie_processes)] // The helper is meant to outlive its parent.
fn job(out: &Path, c: &Value) -> media_core::Result<Value> {
    let preset = std::env::args().nth(1).unwrap();
    let exe = std::env::current_exe().unwrap();
    let home = exe.parent().unwrap();
    let mut log = fs::File::options().create(true).append(true).open(home.join("calls.jsonl")).unwrap();
    log.write_all(format!("{}\n", json!({"engine": exe.file_stem().unwrap().to_string_lossy(), "preset": preset, "settings": c})).as_bytes()).unwrap();

    let behave: Value = fs::read(home.join("behave.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let act = &behave[&preset];
    // Any file named in the settings must be there. What the step makes depends on what is in them.
    let mut text = String::new();
    contents(c, &mut text);
    let made = |name: &str| {
        let p = out.join(name);
        fs::write(&p, format!("{preset}\n{text}{}", c)).unwrap();
        json!(p)
    };
    match act["do"].as_str().unwrap_or_default() {
        "fail" => return Err(act["say"].as_str().unwrap().into()),
        "crash" => {
            made("half.bin");
            eprintln!("out of memory in the decoder");
            std::process::abort();
        }
        "garbage" => {
            println!("done!");
            std::process::exit(0);
        }
        "no-receipt" => {
            println!("{{\"output\": \"x\"}}");
            std::process::exit(0);
        }
        "torn-receipt" => {
            fs::write(out.join("receipt.json"), "{\"output\": ").unwrap();
            println!("{{\"output\": \"x\"}}");
            std::process::exit(0);
        }
        "slow" => std::thread::sleep(Duration::from_millis(act["ms"].as_u64().unwrap())),
        "hang" => {
            // A helper that would outlive its parent and keep the output open.
            std::process::Command::new(&exe).arg("helper").stdin(std::process::Stdio::null()).spawn().unwrap();
            fs::write(home.join("hanging"), "").unwrap();
            std::thread::sleep(Duration::from_secs(600));
        }
        "edit-source" => fs::write(c["source"].as_str().unwrap(), "damaged").unwrap(),
        _ => {}
    }
    if !act["give"].is_null() {
        return Ok(act["give"].clone());
    }
    let clip = |track: &str, source: &Value, from: f64, to: f64, at: f64| json!({"track": track, "source": source, "in": from, "out": to, "at": at, "duration": to - from, "at_frame": (at * 25.) as u64, "frames": ((to - from) * 25.) as u64, "reason": "It names the topic"});
    let timeline = |source: &Value| json!({"fps": [25, 1], "frames": 50, "duration": 2.0, "clips": [clip("V1", source, 0., 2., 0.), clip("A1", source, 0., 2., 0.)]});
    let words = json!([{"text": "Welcome", "start": 0.1, "end": 0.5}, {"text": "um", "start": 0.6, "end": 0.8}, {"text": "everyone.", "start": 0.9, "end": 1.6}]);
    Ok(match preset.as_str() {
        "transcribe" => {
            let p = out.join("transcript.json");
            fs::write(&p, json!({"source": c["source"], "language": "en", "duration": 2, "words": words}).to_string()).unwrap();
            json!({"transcript": p, "words": 3, "segments": 1, "language": "en", "duration": 2, "warnings": []})
        }
        "search" => json!({"query": c["query"], "total": 1, "hits": [{"text": "Welcome", "start": 0.1}]}),
        "selects" => json!({"timeline": timeline(&c["takes"][0]["file"]), "rejected": [{"text": "Never mind", "reason": "Too short"}], "warnings": []}),
        "social" => json!({"versions": c["targets"].as_array().unwrap().iter().map(|t| json!({"target": t, "title": format!("{t} seconds"), "timeline": timeline(&c["file"]), "captions": {"words": words}})).collect::<Vec<_>>(), "lengths": [], "unmet": []}),
        "multicam" => {
            let mut t = timeline(&c["cameras"][0]["file"]);
            t["starts_at"] = json!(0);
            t["clips"][1]["source"] = c["audio"].clone();
            json!({"timeline": t, "screen_time": [], "warnings": [], "counts": {}})
        }
        "project-render" => json!({"output": made("program.nut"), "duration": 2}),
        "deliver" => {
            let to = Path::new(c["destination"].as_str().unwrap());
            fs::create_dir_all(to).unwrap();
            let mut files = Vec::new();
            for t in c["targets"].as_array().unwrap() {
                let stem = format!("{}_{}", c["title"].as_str().unwrap(), t.as_str().or(t["preset"].as_str()).unwrap());
                let p = (1..).map(|n| to.join(format!("{stem}_v{n}.mp4"))).find(|p| !p.exists()).unwrap();
                fs::write(&p, format!("{text}{t}")).unwrap();
                files.push(json!({"file": p.file_name().unwrap().to_string_lossy(), "path": p, "bytes": fs::metadata(&p).unwrap().len(), "loudness_on_target": true,
                    "checked": {"video_codec": "h264", "color_primaries": "bt709", "color_transfer": "bt709", "color_matrix": "bt709"}}));
            }
            let list = out.join("manifest.json");
            fs::write(&list, json!(files).to_string()).unwrap();
            json!({"complete": true, "files": files, "manifest": list, "failed": []})
        }
        // Like the engine, it lists nothing while a large cut is not confirmed.
        "silence" if act["large"] == true && c["confirm_large_cut"] != true => json!({"file": c["file"], "op": {"op": "trim", "times": []}, "seconds_saved": 0, "levels": made("levels.json"), "silences": [],
            "needs_confirmation": {"reason": "large_cut", "seconds": 1.8, "share": 0.9, "listen": []}, "warnings": [{"code": "most_would_go", "message": "Cutting every silence would remove 1.8 of 2.0 seconds."}], "background_sound": [{"start": 0.0, "end": 1.0, "kind": "music"}]}),
        // Like the engine, the cuts to listen to are in the list with the safe ones. The second has a guest on another track.
        "silence" if act["listen"] == true => {
            let row = |a: f64, tracks: &[u32], safe: bool| json!({"start": a, "end": a + 0.4, "cut": [a + 0.1, a + 0.3], "safe": safe, "listen": !safe, "sound_on_tracks": tracks});
            let rows = [row(0.4, &[], true), row(1., &[1], false), row(1.6, &[], false)];
            let cuts = |rows: &[Value]| rows.iter().map(|r| r["cut"].clone()).collect::<Vec<_>>();
            json!({"file": c["file"], "op": {"op": "trim", "times": cuts(&rows)}, "seconds_saved": 0.6, "levels": made("levels.json"), "silences": rows, "background_sound": [],
                "needs_confirmation": {"reason": "listen", "seconds": 0.4, "share": 0.2, "listen": cuts(&rows[1..])}, "warnings": [{"code": "listen_first", "message": "Listen first: 2 of 3 cuts may hold more than an empty room."}]})
        }
        "silence" => json!({"needs_confirmation": null, "warnings": [], "background_sound": [], "file": c["file"], "op": {"op": "trim", "times": [[1.7, 1.9]]}, "seconds_saved": 0.2, "levels": made("levels.json"), "silences": [{"start": 1.6, "end": 2.0, "cut": [1.7, 1.9], "safe": true, "listen": false, "sound_on_tracks": []}]}),
        "fillers" => json!({"suggestions": [{"range": [1, 2], "text": "um", "start": 0.6, "before": "Welcome", "after": "everyone.", "confidence": "high", "reason": "A sound"},
            {"range": [0, 1], "text": "Welcome", "start": 0.1, "before": "", "after": "um", "confidence": "check", "reason": "May matter"}], "language": "en"}),
        "edit" => {
            let p = out.join("edit.json");
            fs::write(&p, json!({"ops": c["ops"], "timeline": {"words": [{"id": 0, "text": "Welcome", "start": 0.1, "end": 0.5}, {"id": 2, "text": "everyone.", "start": 0.6, "end": 1.2}]}}).to_string()).unwrap();
            json!({"edit": p, "duration": 1.6, "duration_before": 2})
        }
        // The next step measures this one, so it has to be a real recording.
        "preview" => {
            let p = out.join("cut.wav");
            media_core::ff::ffmpeg(|f| { f.args(["-f", "lavfi", "-i", "sine=d=2"]).arg(&p); })?;
            json!({"output": p, "duration": 1.6})
        }
        "captions-attach" => json!({"output": made("captioned.mp4"), "sidecar": made("captions.srt"), "verified": true, "flags": []}),
        "captions-fit" => {
            let report = out.join("report.json");
            fs::write(&report, "{\"flags\": []}").unwrap();
            json!({"output": made("captions.srt"), "flags": [], "report": report})
        }
        "captions-burn" => json!({"output": made("burned.mp4"), "flags": []}),
        "sync" => json!({"reference": c["reference"]["file"].as_str().or(c["reference"].as_str()), "cameras": c["cameras"].as_array().unwrap().iter().map(|f| json!({"file": f["file"].as_str().or(f.as_str()), "synced": true, "offset_seconds": 0})).collect::<Vec<_>>(), "synced": 1, "refused": 0}),
        "cleanup" if c["amount"] == 0 => json!({"output": made("cleaned.wav"), "bypassed": true, "verdict": "bypassed", "recommend": "original", "in_use": "original", "comparison": null, "message": "Cleanup is off.", "warnings": []}),
        "cleanup" => {
            let files = json!({"original": made("comparison-original.wav"), "cleaned": made("comparison-cleaned.wav"), "taken_out": made("comparison-taken-out.wav")});
            json!({"output": made("cleaned.wav"), "verdict": "cleaned", "recommend": "listen", "in_use": "original", "message": "Listen to the comparison before you choose.", "warnings": [], "measured": {},
                "comparison": {"files": files, "gain_db": {"original": 0, "cleaned": 0, "taken_out": 0}, "seconds": 2, "places": [{"start": 0, "end": 2, "at": 0, "kind": "all", "reason": "All of it"}]}})
        },
        "diarize" => json!({"speakers": [{"id": "A", "seconds": 1}, {"id": "B", "seconds": 1}], "turns": [{"id": "t1", "speaker": "A", "start": 0, "end": 1}, {"id": "t2", "speaker": "B", "start": 1, "end": 2}]}),
        "loudness" => {
            let p = out.join("even.wav");
            fs::copy(c["file"].as_str().unwrap(), &p).unwrap();
            json!({"output": p, "before": {"lufs": -24}, "after": {"lufs": c["target_lufs"]}})
        }
        "qc" => {
            let files = c["files"].as_array().cloned().unwrap_or_else(|| vec![c["file"].clone()]);
            json!({"passed": true, "flag_count": 0, "files": files.iter().map(|f| json!({"file": f, "flags": []})).collect::<Vec<_>>()})
        }
        "reframe" => json!({"output": made("tall.mp4"), "width": 1080, "height": 1920, "advice": null}),
        "library-scan" => {
            let mut clips = Vec::new();
            for f in fs::read_dir(c["folders"][0].as_str().unwrap()).unwrap().flatten() {
                clips.push(json!({"id": clips.len() + 1, "path": f.path(), "name": f.file_name().to_string_lossy(), "kind": "video", "tags": []}));
            }
            fs::write(c["library"].as_str().unwrap(), json!({"clips": clips, "changes": []}).to_string()).unwrap();
            json!({"library": c["library"], "revision": 1})
        }
        // The real engine marks the file as used even when it only looks, so this one does too.
        "library-query" | "library-duplicates" | "library-edit" => {
            let p = c["library"].as_str().unwrap();
            let mut lib: Value = serde_json::from_slice(&fs::read(p).unwrap()).unwrap();
            lib["opened"] = json!(lib["opened"].as_u64().unwrap_or(0) + 1);
            if preset == "library-edit" { lib["changes"] = c["changes"].clone() }
            fs::write(p, lib.to_string()).unwrap();
            let all = lib["clips"].as_array().unwrap();
            match preset.as_str() {
                "library-query" => json!({"clips": all, "total": all.len(), "library": p}),
                "library-duplicates" => json!({"groups": [{"kind": "exact", "suggested_original": null, "others": [all[0], all[1]]}], "unsure": []}),
                _ => json!({"library": p, "revision": 2, "changes": c["changes"]}),
            }
        }
        "slate" => json!({"clips": c["files"].as_array().unwrap().iter().map(|f| json!({"file": f, "found": "slate", "fields": {"scene": {"value": "12"}, "take": {"value": "3"}, "camera": {"value": "B", "guess": true}}})).collect::<Vec<_>>()}),
        "script-parse" => json!({"scenes": [{"scene": "s1"}], "warnings": []}),
        "script-breakdown" => json!({"scenes": [
            {"scene": "s1", "number": "1", "heading": "INT. KITCHEN - DAY", "place": "KITCHEN", "time": "DAY", "eighths": 12, "omitted": false, "items": [{"category": "cast", "name": "ANA", "status": "suggested"}]},
            {"scene": "s2", "number": "2", "heading": "EXT. YARD - NIGHT", "place": "YARD", "time": "NIGHT", "eighths": 6, "omitted": false, "items": []}], "totals": [], "warnings": []}),
        "script-shots" => json!({"shots": [{"id": "s1-1", "number": "1A", "scene": "s1", "framing": "wide", "movement": "still", "subject": ["Ana"], "description": "Ana walks in and puts the box down.", "covers": [], "lines": [3, 4], "reason": "Opens the scene", "origin": "suggested", "needs_check": false}], "omitted_beats": []}),
        "schedule" => json!({"days": [{"number": 1, "date": c["start"], "scenes": [{"scene": "1", "start_minute": 480}]}], "unscheduled": [], "conflicts": [], "notes": [], "totals": {"days": 1}}),
        "call-sheet" => json!({"shared_copy": {"page": made("call-sheet.html"), "data": made("call-sheet.json")}, "still_needed": [{"what": "missing"}], "ready": false}),
        "credentials-sign" => json!({"file": made("signed.mp4"), "integrity": "intact", "signature": "valid", "trust": "not_checked", "warnings": []}),
        "animatic" => json!({"output": made("storyboard.mp4"), "duration": 4, "problems": []}),
        _ => return Err("The stand-in does not know this preset".into()),
    })
}

fn contents(v: &Value, text: &mut String) {
    match v {
        Value::String(s) if Path::new(s).is_absolute() && Path::new(s).is_file() => text.push_str(&format!("{:?}\n", fs::read(s).unwrap().iter().fold(7u64, |h, b| h.wrapping_mul(31).wrapping_add(*b as u64)))),
        Value::Array(a) => a.iter().for_each(|v| contents(v, text)),
        Value::Object(m) => m.values().for_each(|v| contents(v, text)),
        _ => {}
    }
}
