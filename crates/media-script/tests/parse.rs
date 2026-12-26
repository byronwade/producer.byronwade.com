mod common;
use common::*;
use serde_json::{json, Value};
use std::{collections::BTreeMap, fs};

fn elements(r: &Value) -> Vec<&Value> {
    list(&r["scenes"]).iter().flat_map(|s| list(&s["elements"])).collect()
}

fn code(e: &Value) -> String {
    let letter = match s(&e["kind"]) {
        "heading" => "H", "action" => "A", "character" => "C", "parenthetical" => "P", "dialogue" => "D", "lyric" => "L", "transition" => "T",
        "centered" => "G", "shot" => "O", "section" => "S", "synopsis" => "Y", "note" => "N", "page_break" => "B", k => panic!("{k}"),
    };
    let dual = e["dual"].as_u64().map_or(String::new(), |d| d.to_string());
    let who = e["speaker"].as_str().map_or(String::new(), |w| format!(":{w}"));
    format!("{letter}{dual}{who}")
}

/// Every line of three annotated scripts must come out as the kind and speaker a person gave it.
#[test]
fn each_line_is_what_a_person_says_it_is() {
    let bench = Bench::new();
    let (mut lines, mut wrong) = (0, Vec::new());
    for page in fs::read_dir(pages("lines")).unwrap().map(|e| e.unwrap().path()) {
        let name = page.file_name().unwrap().to_string_lossy().into_owned();
        let marked = fs::read_to_string(&page).unwrap();
        let (codes, source): (Vec<&str>, Vec<&str>) = marked.trim_end_matches('\n').split('\n').map(|l| l.split_once('\t').unwrap()).unzip();
        let r = bench.text(&name, &source.join("\n"));
        let mut got: BTreeMap<usize, String> = BTreeMap::new();
        for e in elements(&r).into_iter().filter(|e| e["kind"] != "note") {
            for l in e["line"].as_u64().unwrap()..=e["end_line"].as_u64().unwrap() {
                // "NAME: words" is a cue and a speech on one line. The cue is what the page marks.
                got.entry(l as usize).or_insert_with(|| code(e));
            }
        }
        list(&r["title_page"]).iter().for_each(|f| { got.insert(f["line"].as_u64().unwrap() as usize, "K".into()); });
        let mut key = false;
        for (i, c) in codes.iter().enumerate() {
            let g = got.get(&(i + 1)).map_or("-", String::as_str);
            // The value under "Author:" belongs to its key.
            let fine = g == *c || *c == "K" && key;
            key = *c == "K";
            lines += 1;
            if !fine {
                wrong.push(format!("{name} line {}: expected {c}, got {g}: {}", i + 1, source[i]));
            }
        }
    }
    println!("{} of {lines} lines right", lines - wrong.len());
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn fountain_details() {
    let bench = Bench::new();
    let marked = fs::read_to_string(pages("lines").join("bus.fountain")).unwrap();
    let source: String = marked.lines().map(|l| l.split_once('\t').unwrap().1.to_string() + "\r\n").collect();
    let r = bench.text("bus.fountain", &source);
    let first = &r["scenes"][0];
    assert_eq!((&first["number"], &first["setting"], &first["place"], &first["time"]), (&json!("12A"), &json!("EXT"), &json!("BUS STOP"), &json!("NIGHT")));
    let last = list(&r["scenes"]).last().unwrap();
    assert_eq!((&last["setting"], &last["place"], &last["time"]), (&json!("INT/EXT"), &json!("bus - moving"), &json!("LATER")));
    let all = elements(&r);
    let text = |t: &str| *all.iter().find(|e| s(&e["text"]).contains(t)).unwrap_or_else(|| panic!("{t}"));
    // Emphasis marks go, the words and their columns stay.
    let rain = text("Rain hammers");
    assert_eq!(rain["text"], "ROSA, 34, waits. Rain hammers the shelter.\nShe checks a dead phone.");
    let at_shelter = list(&rain["spans"]).iter().find(|x| x["at"] == 34).unwrap();
    assert_eq!(at_shelter["column"], 38);
    assert_eq!(text("The bus arrives")["text"], "The bus arrives.  Its doors open.");
    let note = all.iter().find(|e| e["kind"] == "note").unwrap();
    assert!(at(&source, &note["line"], &note["spans"][0]["column"]).starts_with("Real bus?"));
    assert_eq!(text("SNAKE")["text"], "SNAKE_CASE_NAME and 3 * 4 * 5 stay as they are.");
    assert_eq!(all.iter().find(|e| e["kind"] == "character").unwrap()["extension"], "V.O.");
    assert_eq!(r["title_page"][2]["value"], "A. Tester");
    assert!(!r.to_string().contains("NOWHERE"));
}

#[test]
fn plain_text_revisions_and_titles() {
    let bench = Bench::new();
    let marked = fs::read_to_string(pages("lines").join("bus.txt")).unwrap();
    let source: String = marked.lines().map(|l| l.split_once('\t').unwrap().1.to_string() + "\n").collect();
    let r = bench.text("bus.txt", &source);
    let scenes: Vec<_> = list(&r["scenes"]).iter().filter(|s| !s["number"].is_null()).map(|s| (s["number"].clone(), s["omitted"].clone())).collect();
    assert_eq!(scenes, [(json!("12A"), json!(false)), (json!("13"), json!(true)), (json!("14"), json!(false))]);
    let revised: Vec<&str> = elements(&r).into_iter().filter(|e| !e["revision"].is_null()).map(|e| s(&e["text"])).collect();
    assert_eq!(revised, ["ROSA, 34, waits. Rain hammers the shelter.\nShe checks a dead phone.", "Eleven minutes. Always\neleven minutes."]);
    assert_eq!(r["title_page"][0]["value"], "NIGHT BUS");
    // A title needs to look like one. Everything above the first cut is story here.
    for (text, want) in [
        ("Hello everyone.\n\nBOB\nHi there.\n\nCUT TO:\n\nThe desk.\n", vec!["A", "C:BOB", "D:BOB", "T", "A"]),
        ("BOB\nHi there.\n\nFADE IN:\n\nThe desk.\n", vec!["C:BOB", "D:BOB", "T", "A"]),
    ] {
        let r = bench.text("talk.txt", text);
        assert!(list(&r["title_page"]).is_empty());
        assert_eq!(elements(&r).into_iter().map(code).collect::<Vec<_>>(), want);
    }
}

/// Every span of every element, checked against the raw file.
#[test]
fn spans_match_the_file() {
    let bench = Bench::new();
    let mut n = 0;
    let folders = ["tuning", "held", "fresh", "blind"];
    for page in folders.iter().flat_map(|f| fs::read_dir(pages(f)).unwrap()).map(|e| e.unwrap().path()).filter(|p| p.extension().unwrap() != "items") {
        let source = fs::read_to_string(&page).unwrap();
        let r = bench.ok("script-parse", json!({"file": page})).0;
        let mut ids = std::collections::HashSet::new();
        for e in elements(&r) {
            assert!(ids.insert(s(&e["id"]).to_string()), "repeated {}", e["id"]);
            let spans = list(&e["spans"]);
            for (i, x) in spans.iter().enumerate() {
                let end = spans.get(i + 1).map_or(s(&e["text"]).len(), |y| y["at"].as_u64().unwrap() as usize);
                let words = s(&e["text"])[x["at"].as_u64().unwrap() as usize..end].trim_end_matches('\n');
                assert!(at(&source, &x["line"], &x["column"]).starts_with(words), "{page:?} {x} {words}");
                n += 1;
            }
        }
    }
    println!("{n} spans match");
}

const FDX: &str = r##"<?xml version="1.0" encoding="UTF-8" standalone="no" ?>
<FinalDraft DocumentType="Script" Template="No" Version="5">
  <Content>
    <Paragraph Number="7" Type="Scene Heading">
      <SceneProperties Length="2/8" Page="1" Title=""/>
      <Text>INT. TOM &amp; JO&#8217;S DINER - DAY</Text>
    </Paragraph>
    <Paragraph Type="Action">
      <ScriptNote><Paragraph><Text>Private note, not script</Text></Paragraph></ScriptNote>
      <Text>JO, 40, wipes a </Text><Text Style="Bold">cracked</Text><Text RevisionID="2"> mug.</Text>
    </Paragraph>
    <Paragraph Type="Character"><Text>JO (CONT'D)</Text></Paragraph>
    <Paragraph Type="Parenthetical"><Text>(flat)</Text></Paragraph>
    <Paragraph Type="Dialogue"><Text>We're &lt;closed&gt;.</Text></Paragraph>
    <Paragraph>
      <DualDialogue>
        <Paragraph Type="Character"><Text>JO</Text></Paragraph>
        <Paragraph Type="Dialogue"><Text>Out.</Text></Paragraph>
        <Paragraph Type="Character"><Text>TOM</Text></Paragraph>
        <Paragraph Type="Dialogue"><Text>Stay.</Text></Paragraph>
      </DualDialogue>
    </Paragraph>
    <Paragraph Type="Transition"><Text>CUT TO:</Text></Paragraph>
    <Paragraph Number="8" Type="Scene Heading"><Text>OMITTED</Text></Paragraph>
    <Paragraph Number="9" Type="Scene Heading"><Text>EXT. LOT - NIGHT</Text></Paragraph>
    <Paragraph Type="Shot"><Text>CLOSE ON THE SIGN</Text></Paragraph>
    <Paragraph Type="Dance Step"><Text>They waltz.</Text></Paragraph>
  </Content>
  <HeaderAndFooter><Header><Paragraph><Text>HEADER TEXT</Text></Paragraph></Header></HeaderAndFooter>
  <TitlePage><Content><Paragraph Type="Action"><Text>TITLE PAGE TEXT</Text></Paragraph></Content></TitlePage>
  <Revisions ActiveSet="2"><Revision Color="#0000" ID="2" Mark="*" Name="Blue Rev."/></Revisions>
</FinalDraft>
"##;

#[test]
fn final_draft() {
    let bench = Bench::new();
    let r = bench.text("diner.fdx", FDX);
    let got: Vec<String> = elements(&r).iter().map(|e| format!("{} {} {}", e["line"], code(e), s(&e["text"]))).collect();
    let want = [
        "6 H INT. TOM & JO\u{2019}S DINER - DAY", "10 A JO, 40, wipes a cracked mug.", "12 C:JO JO (CONT'D)", "13 P:JO (flat)", "14 D:JO We're <closed>.",
        "17 C1:JO JO", "18 D1:JO Out.", "19 C2:TOM TOM", "20 D2:TOM Stay.", "23 T CUT TO:", "24 H OMITTED", "25 H EXT. LOT - NIGHT", "26 O CLOSE ON THE SIGN", "27 A They waltz.",
    ];
    assert_eq!(got, want);
    let numbers: Vec<_> = list(&r["scenes"]).iter().map(|s| (s["number"].clone(), s["omitted"].clone())).collect();
    assert_eq!(numbers, [(json!("7"), json!(false)), (json!("8"), json!(true)), (json!("9"), json!(false))]);
    assert_eq!(r["revisions"], json!(["Blue Rev."]));
    assert_eq!(elements(&r)[1]["revision"], "Blue Rev.");
    assert!(s(&r["warnings"][0]).contains("Dance Step"));
    let mug = list(&elements(&r)[1]["spans"]).last().unwrap();
    assert!(at(FDX, &mug["line"], &mug["column"]).starts_with(" mug."));
    // Half a file is an error, not half a script.
    let cut = bench.run("script-parse", json!({"file": bench.file("cut.fdx", &FDX[..FDX.len() / 2])})).0;
    assert!(s(&cut["error"]).contains("Final Draft"), "{cut}");
}

#[test]
fn encodings_and_refusals() {
    let bench = Bench::new();
    let script = "INT. CAFÉ - DAY\n\nRené pours.\n\nRENÉ\nVoilà – “oui”.\n";
    let good = bench.text("a.fountain", script);
    let mut wide = vec![0xff, 0xfe];
    script.encode_utf16().for_each(|u| wide.extend(u.to_le_bytes()));
    let old: Vec<u8> = script.chars().map(|c| match c { '–' => 0x96, '“' => 0x93, '”' => 0x94, c => c as u8 }).collect();
    for (name, bytes) in [("bom", [b"\xef\xbb\xbf", script.as_bytes()].concat()), ("wide", wide), ("old", old), ("mac", script.replace('\n', "\r").into_bytes()), ("dos", script.replace('\n', "\r\n").into_bytes())] {
        let r = bench.ok("script-parse", json!({"file": bench.file(&format!("{name}.fountain"), bytes)})).0;
        assert_eq!(r["scenes"], good["scenes"], "{name}");
    }
    for (name, bytes, says) in [
        ("a.pdf", &b"%PDF-1.7 ..."[..], "PDF"), ("a.docx", b"PK\x03\x04....", "word processor"), ("empty.txt", b" \n\n", "empty"),
        ("a.fdx", b"INT. HOUSE - DAY", "not a Final Draft"), ("b.fdx", b"<?xml version=\"1.0\"?><other/>", "not a Final Draft"), ("c.txt", b"abc\0def", "not a text script"),
    ] {
        let r = bench.run("script-parse", json!({"file": bench.file(name, bytes)})).0;
        assert!(s(&r["error"]).contains(says), "{name}: {r}");
    }
    assert!(s(&bench.run("script-parse", json!({"file": bench.dir.path().join("none.txt")})).0["error"]).contains("existing"));
    assert!(s(&bench.run("script-parse", json!({"file": bench.file("d.txt", "x"), "format": "word"})).0["error"]).contains("Unknown format"));
}

#[test]
fn narrator_turns_paragraphs_into_speech() {
    let bench = Bench::new();
    let file = bench.file("v.md", "# Video\n\n## Hook\n\nHello everyone.\n\n[Show the desk]\n");
    let r = bench.ok("script-parse", json!({"file": file, "narrator": "Host"})).0;
    assert_eq!(elements(&r).iter().map(|e| code(e)).collect::<Vec<_>>(), ["H", "D:Host", "A"]);
}

#[test]
fn one_damaged_character_does_not_garble_the_whole_script() {
    let b = Bench::new();
    let mut bytes = "INT. CAF\u{c9} - DAY\n\nJOS\u{c9}\nUn caf\u{e9}.\n\nThe end".as_bytes().to_vec();
    bytes.extend([0xe2, 0x80]); // a dash cut off by an unfinished save
    let r = b.ok("script-parse", json!({"file": b.file("cut.fountain", bytes)})).0;
    assert!(r["characters"][0]["name"] == "JOS\u{c9}" || !list(&r["warnings"]).is_empty(), "{}", r["characters"]);
}

#[test]
fn damaged_characters_are_reported_and_old_files_still_read() {
    let b = Bench::new();
    let read = |name: &str, bytes: &[u8]| b.ok("script-parse", json!({"file": b.file(name, bytes)})).0;
    let warned = |r: &Value| list(&r["warnings"]).iter().any(|w| s(w).contains("damaged"));
    // Plain English cut off inside its last dash.
    let r = read("a.fountain", b"INT. BAR - DAY\n\nThe end\xe2\x80");
    assert!(warned(&r) && s(&r["warnings"][0]).contains("line 3"), "{}", r["warnings"]);
    assert_eq!(r["scenes"][0]["elements"][1]["text"], "The end\u{fffd}");
    // One accent, and half of another at the very end.
    let r = read("a2.fountain", b"INT. CAF\xc3\x89 - DAY\n\nUn caf\xc3");
    assert_eq!((&r["scenes"][0]["place"], warned(&r)), (&json!("CAF\u{c9}"), true));
    // As much for one reading as for the other: the older one, and a warning.
    let r = read("a3.fountain", b"INT. BAR - DAY\n\n\x93CAF\xc9\x94\n");
    assert_eq!(r["scenes"][0]["elements"][1]["text"], "\u{201c}CAF\u{c9}\u{201d}");
    assert!(s(&r["warnings"][0]).contains("two ways"));
    // Windows-1252, also where an accent and a closing quote look like one newer character.
    let r = read("b.fountain", b"INT. CAF\xc9 - DAY\n\nRen\xe9 says \x93CAF\xc9\x94.\n");
    assert_eq!((&r["scenes"][0]["place"], warned(&r)), (&json!("CAF\u{c9}"), false));
    assert_eq!(r["scenes"][0]["elements"][1]["text"], "Ren\u{e9} says \u{201c}CAF\u{c9}\u{201d}.");
    assert!(!warned(&read("c.fountain", "INT. CAF\u{c9} - DAY\n\nHi.\n".as_bytes())));
    // UTF-16 with half a character at the end.
    let mut wide = vec![0xff, 0xfe];
    "INT. BAR - DAY\n\nHi.".encode_utf16().for_each(|u| wide.extend(u.to_le_bytes()));
    wide.push(0x41);
    assert!(warned(&read("d.fountain", &wide)));
    // The comparison passes the warning on.
    let bad = b.file("e.fountain", b"INT. BAR - DAY\n\nThe end\xe2\x80");
    assert!(warned(&b.ok("script-compare", json!({"file": bad, "old": bad})).0));
}

#[test]
fn double_hyphens_separate_place_and_time() {
    let b = Bench::new();
    let r = b.text("h.fountain", "INT. KITCHEN -- DAY\n\nTea.\n\nINT. KITCHEN -- NIGHT\n\nMore tea.\n");
    assert_eq!((&r["scenes"][0]["place"], &r["scenes"][0]["time"]), (&json!("KITCHEN"), &json!("DAY")));
}

#[test]
fn place_and_time_in_common_heading_styles() {
    let b = Bench::new();
    for (heading, setting, place, time) in [
        ("INT. KITCHEN\u{2014}NIGHT", "INT", "KITCHEN", "NIGHT"),
        ("INT. KITCHEN--NIGHT", "INT", "KITCHEN", "NIGHT"),
        ("INT. KITCHEN \u{2013} NIGHT", "INT", "KITCHEN", "NIGHT"),
        ("INT. HOTEL - NEXT ROOM - NIGHT", "INT", "HOTEL - NEXT ROOM", "NIGHT"),
        ("INT. HOUSE - MORNING ROOM - DAY", "INT", "HOUSE - MORNING ROOM", "DAY"),
        ("INT. MALL - NIGHT CLUB", "INT", "MALL - NIGHT CLUB", ""),
        ("INT. / EXT. CAR - DAY", "INT/EXT", "CAR", "DAY"),
        ("EXT / INT CAR - DAY", "INT/EXT", "CAR", "DAY"),
        ("INT./EXT. CAR - DAY", "INT/EXT", "CAR", "DAY"),
        ("INT. BAR - PRE-DAWN", "INT", "BAR", "PRE-DAWN"),
        ("INT. T-JUNCTION BAR - DAY - CONTINUOUS", "INT", "T-JUNCTION BAR", "DAY - CONTINUOUS"),
        ("INT. BAR - NIGHT - FLASHBACK", "INT", "BAR", "NIGHT - FLASHBACK"),
        ("INT. BAR - DAY (1985)", "INT", "BAR", "DAY (1985)"),
        ("INT. BAR - DAY 2", "INT", "BAR", "DAY 2"),
        ("INT. BAR - TEN MINUTES LATER", "INT", "BAR", "TEN MINUTES LATER"),
        ("EXT. LAKE - MAGIC HOUR", "EXT", "LAKE", "MAGIC HOUR"),
        ("INT. BAR - LATER THAT NIGHT", "INT", "BAR", "LATER THAT NIGHT"),
        ("INT. BAR - 3 AM", "INT", "BAR", "3 AM"),
        ("INT. BAR - THE NEXT MORNING", "INT", "BAR", "THE NEXT MORNING"),
        ("INT. BAR - FRIDAY NIGHT", "INT", "BAR", "FRIDAY NIGHT"),
        ("INT. BAR - SAME", "INT", "BAR", "SAME"),
    ] {
        let source = format!("{heading}\n\nTea.\n");
        let file = b.file("h.fountain", &source);
        let r = b.ok("script-breakdown", json!({"file": file})).0;
        let x = &r["scenes"][0];
        assert_eq!((s(&x["setting"]), s(&x["place"]), x["time"].as_str().unwrap_or("")), (setting, place, time), "{heading}");
        // The suggested set points at the place in the file and stops before the time.
        let set = &list(&x["items"]).iter().find(|i| i["category"] == "sets").unwrap()["evidence"][0];
        assert!(at(&source, &set["line"], &set["column"]).starts_with(s(&set["quote"])));
        assert!(s(&set["quote"]).starts_with(place.split(' ').next().unwrap()) && (time.is_empty() || !s(&set["quote"]).contains(time)), "{heading}: {set}");
    }
}

#[test]
fn a_text_script_keeps_its_speakers_below_a_title_or_beside_a_handle() {
    let b = Bench::new();
    let talk = "HOST: Welcome back to the bench.\n\nGUEST: Thanks for having me.\n";
    for text in [format!("Title: Fix a mug\n\n{talk}"), format!("{talk}\n@muglab on every app\n")] {
        let r = b.text("v.txt", &text);
        assert_eq!(list(&r["characters"]).len(), 2, "read as {}", r["format"]);
    }
}

#[test]
fn text_files_with_fountain_marks_are_fountain() {
    let b = Bench::new();
    for (text, want) in [
        ("Title: Long Way\nAuthor: A. Tester\n\nINT. BAR - DAY\n\nANN\nHi.\n", "fountain"),
        ("INT. BAR - DAY #4#\n\nANN\nHi.\n", "fountain"),
        ("The bar.\n\n@McAvoy\nHi.\n", "fountain"),
        ("The bar.\n\n> CUT TO BLACK.\n", "fountain"),
        ("Title: Fix a mug\nHOST: Welcome.\nGUEST: Hello.\n", "text"),
        ("Title:\nHOST: Welcome.\nGUEST: Hello.\n", "text"),
        ("INT. BAR - DAY\n\nANN\nHi.\n", "text"),
    ] {
        let r = b.text("v.txt", text);
        assert_eq!(r["format"], want, "{text}");
        assert_eq!(list(&r["characters"]).len(), if text.contains("HOST") { 2 } else { text.contains("Hi.") as usize }, "{text}");
    }
}

#[test]
fn labels_are_not_speakers() {
    let b = Bench::new();
    let r = b.text("v.txt", "HOST: Hi.\n\nDAY 1: arrival at camp.\n\nTIME: 5pm sharp.\n\nPRO TIP: Use glue.\n\nGUARD 1: Halt.\n\nDORIS DAY: Hello.\n\nSTEP 2: Sand it.\n");
    let who: Vec<&str> = list(&r["characters"]).iter().map(|c| s(&c["name"])).collect();
    assert_eq!(who, ["HOST", "GUARD 1", "DORIS DAY"]);
    // Nothing is lost: the labels are read as what happens.
    assert!(elements(&r).iter().any(|e| e["kind"] == "action" && e["text"] == "PRO TIP: Use glue."));
}

/// No list has every label. This one goes on in small letters and never speaks again.
#[test]
fn an_unlisted_label_is_not_a_speaker() {
    let b = Bench::new();
    let r = b.text("v.txt", "HOST: Hi.\n\nBASECAMP: arrival after dark.\n");
    assert_eq!(list(&r["characters"]).len(), 1);
}

#[test]
fn a_number_alone_is_story_unless_it_is_a_page_number() {
    let b = Bench::new();
    let r = b.text("n.txt", "INT. A - DAY\n\nHe writes on the wall:\n\n1947.\n\nThen he leaves.\n\n3\n\n2\n\n1\n");
    let text: Vec<&str> = elements(&r).iter().map(|e| s(&e["text"])).collect();
    assert_eq!(text, ["INT. A - DAY", "He writes on the wall:", "1947.", "Then he leaves.", "3", "2", "1"]);
    assert!(list(&r["warnings"]).is_empty());
    // Pages 2 to 4 at the left edge, one number to the right, and a year between them.
    let page = "He walks on.\n\n".repeat(25);
    let text = format!("INT. A - DAY\n\n{page}2.\n\n{page}1947.\n\n{page}3.\n\n{page}4.\n\n{page}{}9.\n\nEnd.\n", " ".repeat(60));
    let r = b.text("p.txt", &text);
    let numbers: Vec<&str> = elements(&r).iter().map(|e| s(&e["text"])).filter(|t| t.starts_with(|c: char| c.is_ascii_digit())).collect();
    assert_eq!(numbers, ["1947."]);
    assert_eq!(r["warnings"], json!(["Left out 4 page numbers, the first on line 53."]));
}

#[test]
fn files_too_large_to_be_scripts_are_refused() {
    let b = Bench::new();
    for (name, mb) in [("a.fountain", 4), ("a.fdx", 8)] {
        let r = b.run("script-parse", json!({"file": b.file(name, vec![b'a'; (mb << 20) + 1])})).0;
        assert_eq!(r["error"], format!("This file is too large to be a script. The limit is {mb} MB."));
    }
}

/// Capitals on a line of their own are a name only if the lines around them agree.
#[test]
fn places_in_capitals_are_not_speakers() {
    let b = Bench::new();
    let names = |r: &Value| list(&r["characters"]).iter().map(|c| s(&c["name"]).to_string()).collect::<Vec<_>>();
    let page = "EXT. RIDGE - DAY\n\nWind.\n\nMARA\nI can see the tents.\n\nBASECAMP\nMara drops her pack. Snow hisses on the stove.\n\nMARA\nWe made it.\n";
    for (name, text) in [("a.fountain", page.to_string()), ("a.txt", page.to_string()), ("a.md", page.replace("EXT.", "## EXT."))] {
        // Nothing here tells BASECAMP from a person, so it stays a speaker and the reader is asked.
        let r = b.text(name, &text);
        assert_eq!(names(&r), ["MARA", "BASECAMP"], "{name}");
        assert_eq!(r["warnings"], json!(["Read as people who speak: MARA, BASECAMP. Places and labels in capitals look the same, so check this list."]));
        assert_eq!((&r["unsure"][1]["name"], &r["unsure"][1]["lines"], &r["unsure"][1]["read_as"], list(&r["unsure"]).len()), (&json!("BASECAMP"), &json!([8]), &json!("speaker"), 2));
        let r = b.ok("script-parse", json!({"file": b.file(name, &text), "names": {"places": ["Basecamp"], "speakers": ["Mara"]}})).0;
        assert_eq!((names(&r), &r["warnings"], &r["unsure"]), (vec!["MARA".to_string()], &json!([]), &json!([])), "{name}");
        let e = elements(&r).into_iter().find(|e| s(&e["text"]).starts_with("BASECAMP")).unwrap().clone();
        assert_eq!((&e["kind"], &e["text"], &e["line"], &e["end_line"]), (&json!("action"), &json!("BASECAMP\nMara drops her pack. Snow hisses on the stove."), &json!(8), &json!(9)));
    }
    // A heading names the kitchen, but a control tower or a church can speak too, so this is asked.
    let page = b.file("b.fountain", "INT. FARMHOUSE - KITCHEN - DAY\n\nEmpty.\n\nKITCHEN\nThe kettle whistles on the stove.\n\nMOMENTS LATER\nThe kettle boils dry.\n\nOTTO\nIs anyone home?\n");
    let r = b.ok("script-parse", json!({"file": page})).0;
    let listed: Vec<_> = list(&r["unsure"]).iter().map(|u| (s(&u["name"]), s(&u["read_as"]))).collect();
    assert_eq!((names(&r), listed), (vec!["KITCHEN".to_string(), "OTTO".to_string()], vec![("KITCHEN", "speaker"), ("MOMENTS LATER", "place"), ("OTTO", "speaker")]));
    assert_eq!(list(&r["warnings"]).len(), 1);
    let r = b.ok("script-parse", json!({"file": page, "names": {"places": ["KITCHEN"], "speakers": ["OTTO"]}})).0;
    assert_eq!((names(&r), &r["warnings"]), (vec!["OTTO".to_string()], &json!([])));
}

#[test]
fn people_who_speak_once_stay_people() {
    let b = Bench::new();
    let r = b.text("a.fountain", "INT. DINER - DAY\n\nThe waiter leans over. Ann looks up.\n\nWAITER\nThe kitchen closes at ten.\n\nANN\nI'll have soup.\n\nCOOK\n(from the back)\nSoup ends now.\n\nRADIO (V.O.)\nRain moves in.\n\n@GULL\nAnn feeds the birds.\n");
    assert_eq!((list(&r["characters"]).len(), &r["warnings"]), (5, &json!(["Read as people who speak: WAITER, ANN, COOK. Places and labels in capitals look the same, so check this list."])));
}
