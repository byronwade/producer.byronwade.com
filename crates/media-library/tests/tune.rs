//! Prints how far copies and separate takes are apart. Run by hand:
//! cargo test --test tune -- --ignored --nocapture
mod common;
use common::*;
use media_library::print::{self, compare, picture, sound};

fn make(path: &std::path::Path, sound: bool) -> print::Print {
    print::make(&[print::Part { path, picture: true, sound }], path.parent().unwrap()).pop().unwrap().unwrap()
}

#[test]
#[ignore]
fn distances() {
    let dir = tempfile::tempdir().unwrap();
    let base: u64 = std::env::var("SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(1);
    for (style, drift) in [(Style::Walk, 0.25), (Style::Talk, 0.25), (Style::Talk, 0.1), (Style::Walk, 0.1), (Style::Empty, 0.)] {
        println!("--- {style:?} drift {drift}");
        let take = |n| Take { scene: base, take: n, style, seconds: 12., song: false, drift };
        let file = |n: &str| dir.path().join(format!("{style:?}{drift}{n}"));
        record(&file("a.mp4"), &take(1));
        record(&file("b.mp4"), &take(2));
        let a = make(&file("a.mp4"), true);
        let mut list = vec![("TAKE", make(&file("b.mp4"), true))];
        for (name, options) in COPIES {
            convert(&file("a.mp4"), &file(name), options);
            list.push((name, make(&file(name), *name != "silent.mp4")));
        }
        let ta = print::tokens(picture(&a.picture), 1);
        for (name, p) in &list {
            let guess = if *name == "trim.mp4" { -0.5 } else { 0. };
            let f = compare(picture(&a.picture), picture(&p.picture), guess);
            let s = compare(sound(&a.sound), sound(&p.sound), f.offset);
            let shared = print::tokens(picture(&p.picture), 1).iter().filter(|t| ta.iter().any(|u| u.table == t.table && u.bits == t.bits)).count();
            println!("{name:11} picture {:.3} low {:.3} {:?} | sound {:.3} low {:.3} {:?} | codes {shared}/{}", f.score, f.lowest, f.verdict(), s.score, s.lowest, s.verdict(), ta.len());
        }
    }
}

/// How far apart real pictures are, in copies and in clips that only move alike. Copies must stay below 1.
#[test]
#[ignore]
fn closer_look() {
    use media_library::look;
    let dir = tempfile::tempdir().unwrap();
    let show = |title: &str, a: &std::path::Path, b: &std::path::Path, offset: f64, seconds: f64| {
        let at = |path| look::Clip { path, width: size(path).0, height: size(path).1 };
        let clock = std::time::Instant::now();
        let seen = look::compare(&look::Pair { a: at(a), b: at(b), offset, seconds }).unwrap();
        let (g, all) = (&seen.moments, seen.fixed);
        let worst = |f: fn(&look::Gap) -> f32| g.iter().map(|x| f(&x.1)).fold(0f32, f32::max);
        println!("{title:28} detail {:.2} light {:4.1} color {:4.1} | {} | fixed detail {:.2} light {:.1} color {:.1} | {:.1} s", 1. - worst(|x| 1. - x.detail), worst(|x| x.light), worst(|x| x.color),
            if seen.difference().is_some() { "DIFFERS" } else { "alike" }, all.detail, all.light, all.color, clock.elapsed().as_secs_f64());
    };
    for (kind, one, two) in ALIKE {
        let (a, b) = (dir.path().join(format!("{kind}1.mp4")), dir.path().join(format!("{kind}2.mp4")));
        graphic(&a, one);
        graphic(&b, two);
        show(&format!("DIFFERENT {kind}"), &a, &b, 0., 8.);
        for (name, options) in [COPIES[1], COPIES[2], COPIES[6], COPIES[7]] {
            let copy = dir.path().join(format!("{kind}{name}"));
            convert(&a, &copy, options);
            show(&format!("{kind} {name}"), &a, &copy, 0., 8.);
            show(&format!("DIFFERENT {kind} {name}"), &b, &copy, 0., 8.);
        }
    }
    for style in [Style::Walk, Style::Talk] {
        let master = dir.path().join(format!("{style:?}.mp4"));
        record(&master, &Take { scene: 401, take: 1, style, seconds: 12., song: false, drift: 0.2 });
        for (name, options) in COPIES.iter().chain(MORE_COPIES) {
            let copy = dir.path().join(format!("{style:?}{name}"));
            convert(&master, &copy, options);
            let (offset, long) = match *name { "trim.mp4" => (-0.63, 10.2), "tail.mp4" => (-1.21, 9.4), _ => (0., 12.) };
            show(&format!("{style:?} {name}"), &master, &copy, offset, long);
        }
    }
}
