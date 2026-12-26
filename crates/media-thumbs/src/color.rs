//! Colors as people see them: contrast, difference, and which one makes a subject stand out.
use crate::{picture::Picture, Result};
use serde_json::Value;

pub type Rgb = [u8; 3];
pub const BLACK: Rgb = [12, 13, 16];
pub const WHITE: Rgb = [255, 255, 255];
/// Strong flat colors that hold up when a picture is tiny.
const PANELS: [Rgb; 8] = [[255, 212, 0], [204, 22, 26], [18, 72, 208], [34, 190, 120], [255, 120, 24], [22, 200, 214], [16, 19, 26], [246, 243, 236]];

pub fn read(v: &Value) -> Result<Rgb> {
    let bad = || format!("{v} is not a color. Use six digits, such as #FFD400");
    let t = v.as_str().and_then(|t| t.strip_prefix('#')).filter(|t| t.len() == 6 && t.bytes().all(|b| b.is_ascii_hexdigit())).ok_or_else(bad)?;
    let n = u32::from_str_radix(t, 16).map_err(|_| bad())?;
    Ok([(n >> 16) as u8, (n >> 8) as u8, n as u8])
}
pub fn write(c: Rgb) -> String {
    format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2])
}

fn linear(v: u8) -> f64 {
    let v = v as f64 / 255.;
    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}
/// Light given off, 0 to 1.
pub fn luma(c: Rgb) -> f64 {
    linear(c[0]) * 0.2126 + linear(c[1]) * 0.7152 + linear(c[2]) * 0.0722
}
/// The web's contrast ratio, 1 to 21.
pub fn contrast(a: f64, b: f64) -> f64 {
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}
/// Letters thin out when a picture shrinks, so white is used only where it has plenty to spare.
pub fn ink_on(c: Rgb) -> Rgb {
    if contrast(luma(c), luma(WHITE)) >= 5.5 { WHITE } else { BLACK }
}

fn lab(c: Rgb) -> [f64; 3] {
    let [r, g, b] = c.map(linear);
    let f = |t: f64| if t > 0.008856 { t.cbrt() } else { 7.787 * t + 16. / 116. };
    let (x, y, z) = (f((0.4124 * r + 0.3576 * g + 0.1805 * b) / 0.95047), f(0.2126 * r + 0.7152 * g + 0.0722 * b), f((0.0193 * r + 0.1192 * g + 0.9505 * b) / 1.08883));
    [116. * y - 16., 500. * (x - y), 200. * (y - z)]
}
/// How different two colors look. Above 25 is plain to anyone.
pub fn apart(a: Rgb, b: Rgb) -> f64 {
    let (a, b) = (lab(a), lab(b));
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f64>().sqrt()
}

/// The main colors of the pixels `keep` lets through, largest first, with their shares.
pub fn main(p: &Picture, keep: impl Fn(usize) -> bool) -> Vec<(Rgb, f64)> {
    let mut bins = std::collections::BTreeMap::<[u8; 3], ([u64; 3], u64)>::new();
    let step = (p.w * p.h / 40_000).max(1);
    let mut n = 0;
    for i in (0..p.w * p.h).step_by(step).filter(|i| keep(*i)) {
        let c = [p.rgb[i * 3], p.rgb[i * 3 + 1], p.rgb[i * 3 + 2]];
        let b = bins.entry(c.map(|v| v / 48)).or_default();
        (0..3).for_each(|k| b.0[k] += c[k] as u64);
        b.1 += 1;
        n += 1;
    }
    let mut all: Vec<(Rgb, f64)> = bins.values().map(|b| (b.0.map(|v| (v / b.1) as u8), b.1 as f64 / n as f64)).collect();
    all.sort_by(|a, b| b.1.total_cmp(&a.1));
    all.truncate(8);
    all
}

/// Panel colors from best to worst behind a subject of these colors.
pub fn panels(subject: &[(Rgb, f64)], own: &[Rgb]) -> Vec<Rgb> {
    let mut all: Vec<Rgb> = if own.is_empty() { PANELS.to_vec() } else { own.to_vec() };
    let worst = |c: Rgb| subject.iter().filter(|s| s.1 > 0.08).map(|s| apart(c, s.0)).fold(120., f64::min);
    // Among colors that all stand out well, keep the strong ones first.
    all.sort_by(|a, b| worst(*b).min(48.).total_cmp(&worst(*a).min(48.)));
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn known_contrasts() {
        assert!((contrast(luma([0; 3]), luma([255; 3])) - 21.).abs() < 0.01);
        assert!((contrast(luma([118; 3]), luma([255; 3])) - 4.54).abs() < 0.02);
        assert_eq!(ink_on([255, 212, 0]), BLACK);
        assert_eq!(ink_on([18, 72, 208]), WHITE);
        assert_eq!(read(&serde_json::json!("#0a62F0")).unwrap(), [10, 98, 240]);
        assert!(read(&serde_json::json!("#0a62F")).is_err() && read(&serde_json::json!("red")).is_err());
    }
}
