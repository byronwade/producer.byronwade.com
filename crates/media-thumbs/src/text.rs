//! Letters as shapes of ink. FFmpeg draws them, so joined scripts such as Arabic and Hindi come out right.
use crate::{picture::Area, Result};
use media_core::ff;
use std::{collections::HashMap, io::Read, path::{Path, PathBuf}, process::Stdio};

/// Kinds of type, and the fonts to try for each, best first. The ones after the first few carry other scripts.
const KINDS: [(&str, &[&str]); 4] = [
    ("tall", &["impact.ttf", "Impact.ttf", "Anton-Regular.ttf"]),
    ("solid", &["seguibl.ttf", "Arial Black.ttf", "Inter-Black.ttf"]),
    ("wide", &["ariblk.ttf", "Arial Black.ttf", "Verdana Bold.ttf"]),
    ("serif", &["georgiab.ttf", "Georgia Bold.ttf", "DejaVuSerif-Bold.ttf"]),
];
const OTHERS: [&str; 14] = ["segoeuib.ttf", "arialbd.ttf", "Arial Bold.ttf", "YuGothB.ttc", "msyhbd.ttc", "malgunbd.ttf", "NirmalaB.ttf", "Nirmala.ttc", "LeelaUIb.ttf", "tahomabd.ttf",
    "Arial Unicode.ttf", "NotoSansCJK-Bold.ttc", "NotoSans-Bold.ttf", "DejaVuSans-Bold.ttf"];
pub const NAMES: [&str; 4] = ["tall", "solid", "wide", "serif"];

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Font {
    pub file: PathBuf,
    pub name: String,
    /// Height of a capital in thousandths of the font size.
    pub cap: u32,
}

fn folders() -> Vec<PathBuf> {
    let mut all = Vec::new();
    if let Some(w) = std::env::var_os("SystemRoot") {
        all.push(Path::new(&w).join("Fonts"));
    }
    all.extend(["/System/Library/Fonts/Supplemental", "/System/Library/Fonts", "/Library/Fonts", "/usr/share/fonts/truetype/dejavu", "/usr/share/fonts/opentype/noto", "/usr/share/fonts/truetype/noto"].map(PathBuf::from));
    all.retain(|f| f.is_dir());
    all
}

/// The font, if it can draw every letter of `text`.
fn load(file: &Path, text: &str) -> Option<Font> {
    let data = std::fs::read(file).ok()?;
    let face = ttf_parser::Face::parse(&data, 0).ok()?;
    let unseen = |c: char| c.is_whitespace() || matches!(c as u32, 0x200B..=0x200F | 0xFE00..=0xFE0F | 0x202A..=0x202E | 0x2060..=0x2069);
    if !text.chars().filter(|c| !unseen(*c)).all(|c| face.glyph_index(c).is_some()) {
        return None;
    }
    let em = face.units_per_em() as f64;
    let tall = face.glyph_index('H').and_then(|g| face.glyph_bounding_box(g)).map(|b| b.y_max as f64).filter(|v| *v > 0.).or(face.capital_height().map(|v| v as f64)).unwrap_or(em * 0.7);
    let named = |id: u16| face.names().into_iter().find(|n| n.name_id == id && n.is_unicode()).and_then(|n| n.to_string());
    Some(Font { file: file.into(), name: named(4).or_else(|| named(1)).unwrap_or_else(|| file.file_stem().unwrap_or_default().to_string_lossy().into()), cap: (tall / em * 1000.) as u32 })
}

/// A font of this kind that has every letter. `own` is a font file the person chose.
pub fn find(kind: &str, own: Option<&Path>, text: &str) -> Result<Font> {
    if let Some(f) = own {
        return load(f, text).ok_or_else(|| "The font you chose is missing some of these letters, or cannot be read. Choose another font.".into());
    }
    let first = KINDS.iter().find(|k| k.0 == kind).ok_or_else(|| format!("Type must be one of: {}", NAMES.join(", ")))?.1;
    let folders = folders();
    first.iter().chain(&OTHERS).flat_map(|n| folders.iter().map(move |f| f.join(n))).filter(|f| f.is_file()).find_map(|f| load(&f, text))
        .ok_or_else(|| "No font on this computer has every letter in this title. Choose a font file that does, or change the title.".into())
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Line {
    pub text: String,
    pub font: Font,
    /// In pixels.
    pub size: u32,
}

/// One drawn line. `x` and `y` lead from where the pen starts, on the line the letters stand on.
pub struct Ink {
    pub x: i32,
    pub y: i32,
    pub w: usize,
    pub h: usize,
    pub cover: Vec<u8>,
}

/// Draws lines in batches, and remembers them.
pub struct Pen {
    work: PathBuf,
    fonts: Vec<PathBuf>,
    drawn: HashMap<Line, std::rc::Rc<Ink>>,
    batch: usize,
}

impl Pen {
    /// `work` is an empty folder of our own.
    pub fn new(work: &Path) -> Pen {
        Pen { work: work.into(), fonts: Vec::new(), drawn: HashMap::new(), batch: 0 }
    }

    pub fn get(&self, l: &Line) -> Result<std::rc::Rc<Ink>> {
        self.drawn.get(l).cloned().ok_or_else(|| "A line of the title was not drawn".into())
    }

    pub fn draw(&mut self, lines: &[Line]) -> Result<()> {
        let mut new: Vec<&Line> = lines.iter().filter(|l| !self.drawn.contains_key(l)).collect();
        new.sort_by_key(|l| l.size);
        new.dedup();
        for part in new.chunks(48) {
            self.batch(part)?;
        }
        Ok(())
    }

    fn batch(&mut self, lines: &[&Line]) -> Result<()> {
        self.batch += 1;
        let most = lines.iter().map(|l| l.size).max().unwrap_or(1) as usize;
        let letters = lines.iter().map(|l| l.text.chars().count() * l.size as usize).max().unwrap_or(1);
        let (w, h) = ((letters * 13 / 10 + most * 2).next_multiple_of(2).min(16000), (most * 3).next_multiple_of(2));
        let (left, base) = (most, most * 2);
        let mut filter = String::from("format=rgb24");
        for (i, l) in lines.iter().enumerate() {
            // Short names of our own in our own folder: nothing a person typed ever reaches the filter's own language.
            let font = match self.fonts.iter().position(|f| *f == l.font.file) {
                Some(k) => k,
                None => {
                    std::fs::copy(&l.font.file, self.work.join(format!("f{}", self.fonts.len()))).map_err(|e| format!("Cannot read the font: {e}"))?;
                    self.fonts.push(l.font.file.clone());
                    self.fonts.len() - 1
                }
            };
            let name = format!("t{}-{i}", self.batch);
            crate::files::save(&self.work.join(&name), l.text.as_bytes())?;
            filter += &format!(",drawtext=fontfile=f{font}:textfile={name}:expansion=none:fontcolor=white:fontsize={}:x={left}:y={base}:y_align=baseline:enable='eq(n,{i})'", l.size);
        }
        let mut c = ff::command("ffmpeg");
        c.current_dir(&self.work).args(["-hide_banner", "-loglevel", "error", "-nostdin", "-threads", "2", "-f", "lavfi", "-i", &format!("color=black:s={w}x{h}:r=1"),
            "-vf", &filter, "-frames:v", &lines.len().to_string(), "-f", "rawvideo", "-pix_fmt", "rgb24", "-"]);
        let mut child = c.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(ff::missing)?;
        let mut pipe = child.stdout.take().unwrap();
        let mut frame = vec![0; w * h * 3];
        let mut n = 0;
        while n < lines.len() && pipe.read_exact(&mut frame).is_ok() {
            self.drawn.insert(lines[n].clone(), std::rc::Rc::new(trim(&frame, w, h, left, base)));
            n += 1;
        }
        drop(pipe);
        let out = child.wait_with_output().map_err(|e| e.to_string())?;
        if n < lines.len() {
            return Err(format!("The title could not be drawn: {}", String::from_utf8_lossy(&out.stderr).lines().last().unwrap_or("FFmpeg stopped early")));
        }
        Ok(())
    }
}

fn trim(rgb: &[u8], w: usize, h: usize, left: usize, base: usize) -> Ink {
    let on = |x: usize, y: usize| rgb[(y * w + x) * 3] > 0;
    let rows: Vec<usize> = (0..h).filter(|y| (0..w).any(|x| on(x, *y))).collect();
    let (Some(&y0), Some(&y1)) = (rows.first(), rows.last()) else { return Ink { x: 0, y: 0, w: 0, h: 0, cover: vec![] } };
    let x0 = (0..w).find(|x| rows.iter().any(|y| on(*x, *y))).unwrap_or(0);
    let x1 = (0..w).rfind(|x| rows.iter().any(|y| on(*x, *y))).unwrap_or(0);
    let cover = (y0..=y1).flat_map(|y| (x0..=x1).map(move |x| rgb[(y * w + x) * 3])).collect();
    Ink { x: x0 as i32 - left as i32, y: y0 as i32 - base as i32, w: x1 + 1 - x0, h: y1 + 1 - y0, cover }
}

/// Large letters for the scripts that use them in titles. Others stay as they are.
pub fn capitals(text: &str) -> String {
    // Turkish keeps the dot on its large i.
    let dotted = text.contains(['ı', 'İ', 'ğ', 'Ğ']);
    text.chars().map(|c| match c as u32 {
        _ if c == 'i' && dotted => "İ".to_string(),
        // Latin, Greek and Cyrillic.
        0..=0x52F | 0x1E00..=0x1FFF => c.to_uppercase().collect(),
        _ => c.to_string(),
    }).collect()
}

/// Pieces that may not be broken, and whether a space comes before each.
pub fn pieces(text: &str) -> Vec<(String, bool)> {
    let solo = |c: char| matches!(c as u32, 0x3040..=0x30FF | 0x3400..=0x9FFF | 0xF900..=0xFAFF);
    // These may not begin a line.
    let holds = |c: char| "、。，．！？：；」』）】〉》ーぁぃぅぇぉっゃゅょァィゥェォッャュョ々…".contains(c);
    let mut out: Vec<(String, bool)> = Vec::new();
    for word in text.split_whitespace() {
        let mut fresh = true;
        let mut before = ' ';
        for c in word.chars() {
            if fresh || (!holds(c) && (solo(c) || solo(before)) && !"「『（【〈《".contains(before)) {
                out.push((String::new(), fresh && !out.is_empty()));
            }
            out.last_mut().unwrap().0.push(c);
            (fresh, before) = (false, c);
        }
    }
    out
}

pub fn join(pieces: &[(String, bool)]) -> String {
    pieces.iter().enumerate().map(|(i, p)| if i > 0 && p.1 { format!(" {}", p.0) } else { p.0.clone() }).collect()
}

/// Break pieces into lines that allow large type in a box, without leaving a tiny word alone on a line.
/// `wide` is each piece's width at size 1, `gap` a space's. Returns where each line ends, and the size.
pub fn wrap(wide: &[f64], spaced: &[bool], gap: f64, room: Area, cap: f64, leading: f64, most: f64) -> (Vec<usize>, f64) {
    let n = wide.len();
    let run = |a: usize, b: usize| (a..b).map(|i| wide[i] + if i > a && spaced[i] { gap } else { 0. }).sum::<f64>();
    let mut best = (vec![n], 0f64, 0f64);
    // widest[j]: the narrowest that the first j pieces can be made in this many lines.
    let mut widest: Vec<f64> = (0..=n).map(|j| run(0, j)).collect();
    let mut ends: Vec<Vec<usize>> = (0..=n).map(|j| vec![j]).collect();
    for lines in 1..=n.min(7) {
        if lines > 1 {
            let (was, old) = (widest.clone(), ends.clone());
            for j in lines..=n {
                let (i, w) = (lines - 1..j).map(|i| (i, was[i].max(run(i, j)))).min_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
                widest[j] = w;
                ends[j] = old[i].iter().copied().chain([j]).collect();
            }
        }
        let size = (room.w / widest[n].max(1e-6)).min(room.h / (cap + (lines - 1) as f64 * leading)).min(most);
        let mut a = 0;
        let least = ends[n].iter().map(|b| { let w = run(a, *b); a = *b; w }).fold(f64::MAX, f64::min);
        // Bigger is better, but even lines and fewer of them read faster.
        let score = size * (0.7 + 0.3 * least / widest[n].max(1e-6)) * 0.97f64.powi(lines as i32 - 1);
        if score > best.2 {
            best = (ends[n].clone(), size, score);
        }
    }
    (best.0, best.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn breaks_only_where_a_reader_would() {
        assert_eq!(pieces("I built  a desk"), [("I", false), ("built", true), ("a", true), ("desk", true)].map(|p| (p.0.to_string(), p.1)));
        assert_eq!(join(&pieces("机を作る！ now")), "机を作る！ now");
        assert!(pieces("机を作る！").iter().all(|p| p.0 != "！"));
    }

    #[test]
    fn capitals_reach_accents_and_leave_other_scripts() {
        for (small, large) in [("Crème brûlée café", "CRÈME BRÛLÉE CAFÉ"), ("Straße", "STRASSE"), ("привет", "ПРИВЕТ"), ("ışık ve iş", "IŞIK VE İŞ"), ("机を作る", "机を作る"), ("ქართული", "ქართული"), ("كيف", "كيف")] {
            assert_eq!(capitals(small), large);
        }
    }

    #[test]
    fn no_word_is_left_alone() {
        // I rebuilt my studio for $200
        let (ends, _) = wrap(&[0.3, 1.9, 0.9, 1.7, 1., 1.2], &[false, true, true, true, true, true], 0.3, Area::new(0., 0., 560., 560.), 0.7, 1., 400.);
        assert_eq!(ends, [2, 4, 6]);
    }

    #[test]
    fn wrap_finds_large_type() {
        // Checked against every way of breaking the line.
        let wide = [2.1, 0.6, 3.4, 1.2, 2.2, 0.9];
        let spaced = [false, true, true, true, true, true];
        for (w, h) in [(600., 300.), (300., 600.), (1000., 120.), (200., 900.)] {
            let room = Area::new(0., 0., w, h);
            let (ends, size) = wrap(&wide, &spaced, 0.3, room, 0.7, 1., 400.);
            let of = |ends: &[usize]| {
                let mut a = 0;
                let widest = ends.iter().map(|b| { let v = (a..*b).map(|i| wide[i] + if i > a { 0.3 } else { 0. }).sum::<f64>(); a = *b; v }).fold(0., f64::max);
                (w / widest).min(h / (0.7 + (ends.len() - 1) as f64)).min(400.)
            };
            assert!((of(&ends) - size).abs() < 1e-9);
            let best = (0..32u32).map(|m| of(&(0..5).filter(|i| m >> i & 1 == 1).map(|i| i + 1).chain([6]).collect::<Vec<_>>())).fold(0., f64::max);
            assert!(size > best * 0.72, "{size} {best}");
        }
    }
}
