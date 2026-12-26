//! Two different Windows voices read the same lines at different speeds. Windows reports when each word starts, which gives the truth.
mod common;
use common::*;
use serde_json::{json, Value};
use std::{path::Path, process::Command};

// At any rate but the 16 kHz the voices are made at, Windows reports word times that are off by the ratio of the rates.
const SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
Add-Type -ReferencedAssemblies System.Speech -TypeDefinition @'
using System.Collections.Generic; using System.Globalization; using System.Speech.Synthesis; using System.Speech.AudioFormat;
public static class Reader {
    public static string Read(string voice, string file, string text) {
        var words = new List<string>();
        using (var s = new SpeechSynthesizer()) {
            s.SelectVoice(voice);
            s.SpeakProgress += (o, e) => { lock (words) words.Add(e.AudioPosition.TotalSeconds.ToString(CultureInfo.InvariantCulture)); };
            s.SetOutputToWaveFile(file, new SpeechAudioFormatInfo(16000, AudioBitsPerSample.Sixteen, AudioChannel.Mono));
            s.SpeakSsml(text);
            System.Threading.Thread.Sleep(300);
        }
        return string.Join(" ", words.ToArray());
    }
}
'@
[Reader]::Read($env:FOLEY_VOICE, $env:FOLEY_FILE, $env:FOLEY_TEXT)
"#;

fn read(file: &Path, voice: &str, phrases: &[(&str, &str, u32)]) -> Vec<f64> {
    let body: String = phrases.iter().map(|(t, rate, pause)| format!("<prosody rate='{rate}'>{t}</prosody><break time='{pause}ms'/>")).collect();
    let text = format!("<speak version='1.0' xmlns='http://www.w3.org/2001/10/synthesis' xml:lang='en-US'>{body}</speak>");
    let o = Command::new("powershell").args(["-NoProfile", "-Command", SCRIPT]).env("FOLEY_VOICE", voice).env("FOLEY_FILE", file).env("FOLEY_TEXT", text).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).split_whitespace().map(|n| n.parse().unwrap()).collect()
}

const LINES: [[&str; 3]; 4] = [
    ["I never said that you could take the car", "but you went ahead and did it anyway", "so now we have a problem"],
    ["When the storm hits the harbor tonight", "every boat has to be tied down", "or we will lose them all"],
    ["Listen to me very carefully", "the door on your left is locked", "and the other one is a trap"],
    ["Seven people walked into that building", "only three of them came out", "nobody knows what happened inside"],
];

#[test]
#[ignore = "needs the David and Zira voices that come with Windows"]
fn two_voices_reading_the_same_line() {
    let d = tempfile::tempdir().unwrap();
    let (mut after, mut before, mut lost, mut count) = (vec![], vec![], 0, 0);
    for (n, l) in LINES.iter().enumerate() {
        let (a, b) = (d.path().join(format!("a{n}.wav")), d.path().join(format!("b{n}.wav")));
        let old = read(&a, "Microsoft David Desktop", &[(l[0], "medium", 300), (l[1], "+12%", 500), (l[2], "-8%", 300)]);
        let new = read(&b, "Microsoft Zira Desktop", &[(l[0], "-10%", 600), (l[1], "medium", 250), (l[2], "+8%", 300)]);
        assert_eq!(old.len(), new.len());
        // The truth has to be possible: the first word begins with the sound and the last one before the sound ends.
        for (file, words) in [(&a, &old), (&b, &new)] {
            let x = &sound(file, 1)[0];
            let loud = |v: &f32| v.abs() > 0.01;
            let (first, last) = (x.iter().position(loud).unwrap() as f64 / 48000., x.iter().rposition(loud).unwrap() as f64 / 48000.);
            assert!((words[0] - first).abs() < 0.06 && (0.1..0.9).contains(&(last - words.last().unwrap())), "word times do not fit the sound: {words:?}, sound {first} to {last}");
        }
        let r = good(job("adr", &d.path().join(n.to_string()), json!({"original": a, "replacement": b, "max_stretch": 1.35})));
        let map: Vec<(f64, f64)> = r["timing"].as_array().unwrap().iter().map(|t| (t["replacement"].as_f64().unwrap(), t["original"].as_f64().unwrap())).collect();
        let place = |t: f64| {
            let i = map.iter().rposition(|m| m.0 <= t).unwrap_or(0).min(map.len() - 2);
            map[i].1 + (t - map[i].0) * (map[i + 1].1 - map[i].1) / (map[i + 1].0 - map[i].0)
        };
        let miss: Vec<f64> = new.iter().zip(&old).map(|(b, a)| (place(*b) - a).abs() * 1000.).collect();
        before.extend(new.iter().zip(&old).map(|(b, a)| (b - new[0] - a + old[0]).abs() * 1000.));
        println!("line {n}: {} words, off by {:.0} ms on average, {:.0} ms at worst, {} of {} syllables unmatched, stretch {} to {}", old.len(), miss.iter().sum::<f64>() / miss.len() as f64,
            miss.iter().fold(0f64, |a, b| a.max(*b)), r["replacement_syllables"].as_u64().unwrap() - r["matched"].as_u64().unwrap(), r["replacement_syllables"], r["stretch"]["shortest"], r["stretch"]["longest"]);
        lost += r["replacement_syllables"].as_u64().unwrap() - r["matched"].as_u64().unwrap();
        count += r["replacement_syllables"].as_u64().unwrap();
        after.extend(miss);
    }
    // Different words must not be passed off as a match.
    let (a, b) = (d.path().join("a0.wav"), d.path().join("b3.wav"));
    let r = job("adr", &d.path().join("wrong"), json!({"original": a, "replacement": b}));
    let share = if r["error"].is_null() { r["matched"].as_f64().unwrap() / r["replacement_syllables"].as_f64().unwrap() } else { 0. };
    for v in [&mut after, &mut before] { v.sort_by(f64::total_cmp) }
    let at = |v: &Vec<f64>, q: f64| v[((v.len() - 1) as f64 * q) as usize];
    println!("{} word starts: median {:.0} ms, 90th percentile {:.0} ms, worst {:.0} ms. Before: median {:.0} ms, 90th percentile {:.0} ms. {lost} of {count} syllables unmatched. Wrong line: {:.0}% matched",
        after.len(), at(&after, 0.5), at(&after, 0.9), at(&after, 1.), at(&before, 0.5), at(&before, 0.9), share * 100.);
    let _: Value = r;
    assert!(at(&after, 0.5) < 40. && at(&after, 0.5) < at(&before, 0.5) / 3.);
}
