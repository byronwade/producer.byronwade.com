//! A 24-patch color chart whose place in the picture a person marked.
use crate::{
    change::Change,
    color::{lab, mean_delta_e, Rgb},
    sample::{wide, Sample, H, W},
    solve::solve,
    Result,
};

/// Usual sRGB values of the classic 24 patches, left to right from dark skin to black.
const PATCHES: [[u8; 3]; 24] = [
    [115, 82, 68], [194, 150, 130], [98, 122, 157], [87, 108, 67], [133, 128, 177], [103, 189, 170],
    [214, 126, 44], [80, 91, 166], [193, 90, 99], [94, 60, 108], [157, 188, 64], [224, 163, 46],
    [56, 61, 150], [70, 148, 73], [175, 54, 60], [231, 199, 31], [187, 86, 149], [8, 133, 161],
    [243, 243, 242], [200, 200, 200], [160, 160, 160], [122, 122, 121], [85, 85, 85], [52, 52, 52],
];

pub fn known() -> Vec<Rgb> {
    PATCHES.iter().map(|p| p.map(|v| v as f64 / 255.)).collect()
}

/// The middle of each patch, over all frames.
pub fn read(s: &Sample) -> Vec<Rgb> {
    (0..24).map(|i| {
        let mut list: [Vec<f64>; 3] = Default::default();
        for f in &s.frames {
            for y in (0..H).filter(|y| (y * 4 / H == i / 6) && (0.3..0.7).contains(&((y * 4) as f64 / H as f64).fract())) {
                for x in (0..W).filter(|x| (x * 6 / W == i % 6) && (0.3..0.7).contains(&((x * 6) as f64 / W as f64).fract())) {
                    let p = wide(f.px[y * W + x]);
                    (0..3).for_each(|c| list[c].push(p[c]));
                }
            }
        }
        list.map(|mut l| {
            l.sort_by(f64::total_cmp);
            l[l.len() / 2]
        })
    }).collect()
}

/// The change that brings the seen patches closest to the wanted ones, and the difference left.
pub fn fit(seen: &[Rgb], want: &[Rgb]) -> Result<(Change, f64)> {
    let high = [3., 3., 3., 0.7, 0.15, 1., 0.4, 0.4, 0.4, 0.4, 0.4, 0.4];
    let low = high.map(|v: f64| -v);
    let turned: Vec<Rgb> = seen.iter().rev().copied().collect();
    let (change, left) = [seen, &turned].into_iter().map(|s| {
        // A patch with a blown-out or empty channel no longer holds its color.
        let holds = |c: &Rgb| c.iter().all(|v| (0.012..0.985).contains(v));
        let pairs: Vec<(Rgb, Rgb)> = s.iter().zip(want).filter(|p| holds(p.0)).map(|p| (*p.0, lab(*p.1))).collect();
        let (p, _) = solve(&[0.; 12], &low, &high, |p, out| {
            out.clear();
            let c = Change::from(p);
            for (x, l) in &pairs {
                let got = lab(c.apply(*x));
                out.extend((0..3).map(|i| got[i] - l[i]));
            }
            out.extend(p[6..].iter().map(|m| m * 10.));
        });
        let c = Change::from(&p);
        (c, if pairs.len() < 8 { 99. } else { mean_delta_e(s.iter().zip(want).filter(|p| holds(p.0)).map(|(x, y)| (c.apply(*x), *y))) })
    }).min_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
    if left > 7. {
        return Err("The marked area does not look like a 24-patch chart. Mark the patches only, with six across and four down, and check that it is not over- or underexposed.".into());
    }
    Ok((change, left))
}
