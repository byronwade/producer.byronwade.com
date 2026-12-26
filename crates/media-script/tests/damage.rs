//! Damaged and strange scripts must give a result or a plain error, never a crash or a wrong position.
mod common;
use common::*;
use media_script::{breakdown, matching, model, parse_bytes, shots};
use std::fs;

const BITS: &[&str] = &[
    "é", "—", "“", "😀", "\u{2019}s", "İ", "ß", "**", "*", "_", "[[", "]]", "/*", "*/", "#", "^", "@", ">", "<", "~", "!", "(", ")", ":", ".", "...", "\n", "\n\n", "\r\n", "\t", "  ", "   *",
    "INT. ", "EXT. É - ", "12A ", "OMITTED", "A ", "THE ", "MR. ", "](", "[", "&amp;", "&#x41;", "&", "<Text>", "</Text>", "</Paragraph>", "<!--", "-->", "\u{c}", "Mc", "a", " no ", "\u{301}",
];

#[test]
fn damaged_scripts_never_crash() {
    let mut sources: Vec<(String, &str)> = Vec::new();
    for page in ["tuning", "blind", "lines"].iter().flat_map(|f| fs::read_dir(pages(f)).unwrap()).map(|e| e.unwrap().path()) {
        let format = match page.extension().unwrap().to_str().unwrap() { "fountain" => "fountain", "md" => "markdown", "txt" => "text", _ => continue };
        sources.push((fs::read_to_string(page).unwrap(), format));
    }
    let xml: String = sources[0].0.lines().map(|l| format!("<Paragraph Type=\"{}\"><Text>{}</Text></Paragraph>\n", if l.starts_with("INT") { "Scene Heading" } else { "Action" }, l.replace('<', "&lt;").replace('&', "&amp;"))).collect();
    sources.push((format!("<?xml version=\"1.0\"?><FinalDraft><Content>{xml}</Content></FinalDraft>"), "fdx"));
    let mut seed = 5u64;
    let mut next = |n: usize| { seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17; (seed % n as u64) as usize };
    let (mut read, mut refused, mut spans, mut revived) = (0, 0, 0, 0);
    let mut last: Option<model::Script> = None;
    for round in 0..4000 {
        let (text, format) = &sources[round % sources.len()];
        let mut c: Vec<char> = text.chars().collect();
        for _ in 0..1 + next(12) {
            let at = next(c.len());
            match next(4) {
                0 => { let end = (at + next(60)).min(c.len()); c.drain(at..end); }
                1 if at < 5 => c.truncate(at + 200),
                _ => { c.splice(at..at, BITS[next(BITS.len())].chars()); }
            }
            if c.is_empty() { break; }
        }
        let source: String = c.into_iter().collect();
        let Ok(script) = parse_bytes(source.as_bytes(), format) else { refused += 1; continue };
        read += 1;
        let rows: Vec<&str> = source.split('\n').collect();
        for e in script.scenes.iter().flat_map(|s| &s.elements) {
            for (i, x) in e.spans.iter().enumerate() {
                let end = e.spans.get(i + 1).map_or(e.text.len(), |y| y.at);
                let words = e.text[x.at..end].trim_end_matches('\n');
                if *format == "fdx" && (words == "&" || words == "<" || words == "A" || words == "\u{fffd}") { continue; }
                let here: String = rows[x.line - 1].chars().skip(x.column - 1).collect();
                assert!(here.starts_with(words), "{format} line {} column {}: {words:?} is not at {here:?}", x.line, x.column);
                spans += 1;
            }
        }
        let found = breakdown::build(&script, &[]);
        for (s, items) in script.scenes.iter().zip(&found.scenes) {
            let ids: Vec<String> = shots::beats(s, items).into_iter().map(|b| b.id).collect();
            assert_eq!(ids.len(), ids.iter().collect::<std::collections::HashSet<_>>().len());
        }
        // A chain of fifty versions, so that scenes go and return.
        let old = last.take().filter(|_| round % 50 != 0);
        let mut new = script;
        if let Some(old) = old {
            let m = matching::inherit(&old, &mut new);
            revived += m.revived.len();
            let ids: Vec<&String> = new.scenes.iter().flat_map(|s| std::iter::once(&s.id).chain(s.elements.iter().map(|e| &e.id))).collect();
            assert_eq!(ids.len(), ids.iter().collect::<std::collections::HashSet<_>>().len(), "repeated ID");
            let shown = new.scenes.iter().filter(|s| !s.omitted).chain(&new.retired).map(|s| &s.id);
            assert_eq!(shown.clone().count(), shown.collect::<std::collections::HashSet<_>>().len(), "a scene is both here and gone");
        }
        last = Some(new);
    }
    println!("{read} read, {refused} refused, {spans} positions right, {revived} scenes came back");
    assert!(read > 3000 && revived > 100);
}

/// Long runs of the marks that need a partner must not take quadratic time.
#[test]
fn hostile_repetition_stays_fast() {
    for (name, text, format) in [
        ("open notes", "[[".repeat(300_000), "fountain"), ("open cuts", "/* ".repeat(300_000), "fountain"), ("stars", " *a".repeat(300_000), "fountain"),
        ("links", "[a](".repeat(200_000), "markdown"), ("one line", "word ".repeat(300_000), "text"), ("capitals", "BANG ".repeat(200_000), "text"),
        ("cues", "BOB\nHi.\n\n".repeat(60_000), "fountain"), ("articles", "a an the ".repeat(100_000), "text"),
        ("one-line xml", format!("<FinalDraft><Content>{}</Content></FinalDraft>", "<Paragraph Type=\"Action\"><Text>He &amp; she.</Text></Paragraph>".repeat(40_000)), "fdx"),
    ] {
        let t = std::time::Instant::now();
        let r = parse_bytes(text.as_bytes(), format);
        let parsed = t.elapsed().as_secs_f64();
        if let Ok(s) = &r {
            let found = breakdown::build(s, &[]);
            s.scenes.iter().zip(&found.scenes).for_each(|(s, i)| drop(shots::beats(s, i)));
        }
        let all = t.elapsed().as_secs_f64();
        println!("{name}: {} KB, read in {parsed:.2} s, everything in {all:.2} s", text.len() >> 10);
        assert!(all < 20., "{name} took {all}");
    }
}
