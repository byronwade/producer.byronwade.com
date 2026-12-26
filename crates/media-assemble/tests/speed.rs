mod common;
use common::*;
use serde_json::json;
use std::time::Instant;

/// More than six hours of talk. This is only a cap: starting the programs takes most of the time
/// and varies by seconds on a busy computer, so growth with length cannot be measured here.
#[test]
fn long_recordings_stay_quick() {
    let d = tempfile::tempdir().unwrap();
    let one = [include_str!("data/podcast.txt"), include_str!("data/unseen.txt")].concat();
    let (words, lines, length) = dialogue(&one.repeat(40), 1);
    let file = stub(d.path(), "long.mp4");
    let turns: Vec<_> = lines.iter().map(|l| json!({"speaker": l.speaker, "start": l.start, "end": l.end})).collect();
    let cams: Vec<_> = ["Mara", "Theo", "Ines", "Marek"].iter().map(|p| json!({"id": p, "file": stub(d.path(), &format!("{p}.mp4")), "speakers": [p], "duration": length})).collect();
    let beats: Vec<_> = lines.iter().step_by(36).map(|l| json!({"text": l.text})).collect();
    println!("{:.0} minutes, {} words, {} beats", length / 60., words.len(), beats.len());
    for (preset, config) in [
        ("script-assembly", json!({"beats": beats, "takes": [{"file": file, "duration": length, "words": words}]})),
        ("selects", json!({"brief": "boat wood fox camera", "file": file, "duration": length, "words": words})),
        ("multicam", json!({"turns": turns, "words": words, "cameras": cams})),
        ("highlights", json!({"file": file, "duration": length, "words": words})),
        ("social", json!({"file": file, "duration": length, "words": words, "count": 3})),
    ] {
        let start = Instant::now();
        ok(preset, &d.path().join(preset), &config);
        let s = start.elapsed().as_secs_f64();
        println!("  {preset}: {s:.2} s");
        assert!(s < 30., "{preset} took {s:.1} s");
    }
}

/// A speech pasted as one beat without punctuation. Four times the words may take eight times as long, not sixteen.
#[test]
fn one_long_beat_is_not_quadratic() {
    let d = tempfile::tempdir().unwrap();
    let time = |count: usize| {
        let mut r = Random(3);
        let said = (0..count).map(|_| (0..3).map(|_| ["ba", "do", "ki", "mu", "re", "so", "ti", "la", "ne", "po"][(r.next() * 10.) as usize]).collect::<String>()).collect::<Vec<_>>().join(" ");
        let (words, end) = spoken(&said);
        let start = Instant::now();
        ok("script-assembly", &d.path().join(count.to_string()), &json!({"beats": [said], "file": stub(d.path(), "a.mp4"), "duration": end + 2., "words": words}));
        start.elapsed().as_secs_f64()
    };
    let (short, long) = (time(750), time(3000));
    assert!(long < 8. * short, "750 words {short:.1} s, 3000 words {long:.1} s");
}
