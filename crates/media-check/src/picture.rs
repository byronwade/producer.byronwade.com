//! Pictures in memory: read them through FFmpeg, compare two of them, and save what was found.
use crate::{ff, Result};
use std::{
    io::{BufReader, Read, Write},
    path::Path,
    process::Stdio,
};

#[derive(Clone)]
pub struct Picture {
    pub w: usize,
    pub h: usize,
    pub rgb: Vec<u8>,
}

/// Left, top, width and height as shares of the picture.
pub type Area = [f64; 4];

/// Read frames from a file as FFmpeg shows them, one at a time. `before` goes ahead of the input.
/// The callback returns false to stop. Returns how many frames were read.
pub fn frames(file: &Path, before: &[String], filter: &str, channels: usize, mut each: impl FnMut(usize, usize, Vec<u8>) -> Result<bool>) -> Result<usize> {
    let mut c = ff::command("ffmpeg");
    c.args(["-hide_banner", "-nostdin", "-v", "error", "-threads", "2"]).args(before);
    ff::input(&mut c, file);
    let (codec, format) = if channels == 4 { ("pam", "rgba") } else { ("ppm", "rgb24") };
    c.args(["-map", "0:V:0", "-an", "-sn", "-dn", "-vf", filter, "-fps_mode", "passthrough", "-c:v", codec, "-pix_fmt", format, "-f", "image2pipe", "pipe:1"]);
    let mut child = c.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(ff::missing)?;
    let mut errors = child.stderr.take().unwrap();
    let log = std::thread::spawn(move || {
        let mut text = Vec::new();
        let _ = (&mut errors).take(1 << 16).read_to_end(&mut text);
        let _ = std::io::copy(&mut errors, &mut std::io::sink());
        String::from_utf8_lossy(&text).into_owned()
    });
    let mut from = BufReader::with_capacity(1 << 20, child.stdout.take().unwrap());
    let (mut count, mut stopped) = (0, false);
    let outcome = loop {
        let Some((w, h)) = header(&mut from, channels)? else { break Ok(()) };
        let mut bytes = vec![0; w * h * channels];
        if from.read_exact(&mut bytes).is_err() {
            break Ok(());
        }
        count += 1;
        match each(w, h, bytes) {
            Ok(true) => {}
            Ok(false) => { stopped = true; break Ok(()) }
            Err(e) => break Err(e),
        }
    };
    if stopped || outcome.is_err() {
        let _ = child.kill();
    }
    drop(from);
    let status = child.wait().ok();
    let good = status.is_some_and(|s| s.success());
    let log = log.join().unwrap_or_default();
    outcome?;
    if count == 0 && !good {
        return Err(format!("Cannot read a picture from {}. {}", name(file), log.lines().next_back().map_or_else(|| format!("FFmpeg stopped with {}.", status.map_or("no answer".into(), |s| s.to_string())), Into::into)));
    }
    Ok(count)
}

pub fn name(file: &Path) -> String {
    file.file_name().unwrap_or(file.as_os_str()).to_string_lossy().into_owned()
}

/// The size that a PPM or PAM picture starts with, or nothing at the end.
fn header(from: &mut impl Read, channels: usize) -> Result<Option<(usize, usize)>> {
    let line = |from: &mut dyn Read| -> Option<String> {
        let (mut text, mut b) = (String::new(), [0]);
        while from.read_exact(&mut b).is_ok() {
            if b[0] == b'\n' {
                return Some(text);
            }
            if text.len() > 200 { return None }
            text.push(b[0] as char);
        }
        None
    };
    if line(from).is_none() {
        return Ok(None);
    }
    let wrong = "FFmpeg sent a picture this check cannot read";
    let size = if channels == 4 {
        let (mut w, mut h) = (0, 0);
        loop {
            let row = line(from).ok_or(wrong)?;
            if row == "ENDHDR" { break }
            let (key, value) = row.split_once(' ').unwrap_or((&row, ""));
            match key {
                "WIDTH" => w = value.parse().unwrap_or(0),
                "HEIGHT" => h = value.parse().unwrap_or(0),
                _ => {}
            }
        }
        (w, h)
    } else {
        let row = line(from).ok_or(wrong)?;
        let (w, h) = row.split_once(' ').ok_or(wrong)?;
        line(from).ok_or(wrong)?;
        (w.parse().unwrap_or(0), h.parse().unwrap_or(0))
    };
    if size.0 == 0 || size.1 == 0 || size.0 * size.1 > 1 << 27 { Err(wrong.into()) } else { Ok(Some(size)) }
}

/// The first frame at or after a moment, or the first of all. Transparent parts show `behind`.
pub fn read(file: &Path, at: Option<f64>, filter: &str, behind: [u8; 3]) -> Result<Picture> {
    let before = at.filter(|t| *t > 0.).map(|t| vec!["-ss".to_string(), format!("{t:.6}")]).unwrap_or_default();
    let mut found = None;
    frames(file, &before, filter, 4, |w, h, rgba| {
        let rgb = rgba.chunks_exact(4).flat_map(|p| {
            let a = p[3] as u32;
            [0, 1, 2].map(|i| ((p[i] as u32 * a + behind[i] as u32 * (255 - a) + 127) / 255) as u8)
        });
        found = Some(Picture { w, h, rgb: rgb.collect() });
        Ok(false)
    })?;
    found.ok_or_else(|| format!("{} has no picture there.", name(file)))
}

impl Picture {
    /// Average down, or stretch up, to an exact size.
    pub fn sized(&self, w: usize, h: usize) -> Picture {
        if (w, h) == (self.w, self.h) {
            return self.clone();
        }
        // Shares of each source line or column in each new one.
        let spans = |from: usize, to: usize| -> Vec<Vec<(usize, f32)>> {
            let step = from as f64 / to as f64;
            (0..to).map(|i| {
                if step <= 1. {
                    let c = ((i as f64 + 0.5) * step - 0.5).clamp(0., from as f64 - 1.);
                    let (a, f) = (c.floor() as usize, c.fract() as f32);
                    return vec![(a, 1. - f), ((a + 1).min(from - 1), f)];
                }
                let (a, b) = (i as f64 * step, (i + 1) as f64 * step);
                (a as usize..(b.ceil() as usize).min(from)).map(|k| (k, (((k + 1) as f64).min(b) - (k as f64).max(a)) as f32 / step as f32)).collect()
            }).collect()
        };
        let (columns, rows) = (spans(self.w, w), spans(self.h, h));
        let mut across = vec![0f32; w * self.h * 3];
        for (row, out) in self.rgb.chunks_exact(self.w * 3).zip(across.chunks_exact_mut(w * 3)) {
            for (span, out) in columns.iter().zip(out.chunks_exact_mut(3)) {
                for (k, share) in span {
                    for i in 0..3 { out[i] += row[k * 3 + i] as f32 * share }
                }
            }
        }
        let mut rgb = Vec::with_capacity(w * h * 3);
        let mut sum = vec![0f32; w * 3];
        for span in &rows {
            sum.fill(0.);
            for (k, share) in span {
                for (s, v) in sum.iter_mut().zip(&across[k * w * 3..]) { *s += v * share }
            }
            rgb.extend(sum.iter().map(|v| (v + 0.5) as u8));
        }
        Picture { w, h, rgb }
    }

    /// Draw a box around a place, never over it.
    pub fn frame(&mut self, area: Area, color: [u8; 3]) {
        let thick = (self.h / 180).max(2) as i64;
        // Room between the line and the place, and more around something tiny.
        let side = |at: f64, long: f64, n: usize| {
            let (a, b) = ((at * n as f64).floor() as i64, ((at + long) * n as f64).ceil() as i64);
            let room = (thick * 2).max((n as i64 / 20 - (b - a)) / 2);
            (a - room - thick, b + room + thick)
        };
        let ((l, r), (t, b)) = (side(area[0], area[2], self.w), side(area[1], area[3], self.h));
        for j in t.max(0)..b.min(self.h as i64) {
            for i in l.max(0)..r.min(self.w as i64) {
                if j < t + thick || j >= b - thick || i < l + thick || i >= r - thick {
                    let at = (j as usize * self.w + i as usize) * 3;
                    self.rgb[at..at + 3].copy_from_slice(&color);
                }
            }
        }
    }

    /// One place alone.
    pub fn cut(&self, area: Area) -> Picture {
        let at = |v: f64, n: usize| ((v * n as f64).round() as usize).min(n - 1);
        let (l, t) = (at(area[0], self.w), at(area[1], self.h));
        let (w, h) = ((at(area[2], self.w)).clamp(1, self.w - l), at(area[3], self.h).clamp(1, self.h - t));
        Picture { w, h, rgb: (t..t + h).flat_map(|y| self.rgb[(y * self.w + l) * 3..][..w * 3].iter().copied()).collect() }
    }

    /// Two pictures of one height side by side.
    pub fn beside(&self, other: &Picture) -> Picture {
        let gap = 8;
        let (w, h) = (self.w + gap + other.w, self.h.min(other.h));
        let mut rgb = Vec::with_capacity(w * h * 3);
        for y in 0..h {
            rgb.extend_from_slice(&self.rgb[y * self.w * 3..][..self.w * 3]);
            rgb.extend(std::iter::repeat_n(24u8, gap * 3));
            rgb.extend_from_slice(&other.rgb[y * other.w * 3..][..other.w * 3]);
        }
        Picture { w, h, rgb }
    }

    /// Save as a new PNG. An existing file is never replaced.
    pub fn save(&self, file: &Path) -> Result<()> {
        let mut c = ff::command("ffmpeg");
        c.args(["-hide_banner", "-v", "error", "-n", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s"]).arg(format!("{}x{}", self.w, self.h));
        c.args(["-i", "pipe:0", "-frames:v", "1", "-update", "1", "-compression_level", "3"]).arg(file);
        let mut child = c.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(ff::missing)?;
        let sent = child.stdin.take().unwrap().write_all(&self.rgb);
        let status = child.wait().ok();
    let good = status.is_some_and(|s| s.success());
        if sent.is_ok() && good && file.is_file() { Ok(()) } else { Err(format!("Cannot save the picture {}", name(file))) }
    }

    /// Brightness and two color differences.
    fn planes(&self) -> [Vec<f32>; 3] {
        let mut out = [(); 3].map(|_| Vec::with_capacity(self.w * self.h));
        for p in self.rgb.chunks_exact(3) {
            let [r, g, b] = [p[0] as f32, p[1] as f32, p[2] as f32];
            let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            out[0].push(y);
            out[1].push((b - y) / 1.8556);
            out[2].push((r - y) / 1.5748);
        }
        out
    }
}

/// A 3 by 3 average.
pub fn soften(v: &mut [f32], w: usize, h: usize) {
    let mut across = vec![0f32; v.len()];
    for (row, out) in v.chunks_exact(w).zip(across.chunks_exact_mut(w)) {
        for x in 0..w {
            out[x] = (row[x.saturating_sub(1)] + row[x] + row[(x + 1).min(w - 1)]) / 3.;
        }
    }
    for y in 0..h {
        let (a, b, c) = (y.saturating_sub(1) * w, y * w, (y + 1).min(h - 1) * w);
        for x in 0..w {
            v[b + x] = (across[a + x] + across[b + x] + across[c + x]) / 3.;
        }
    }
}

pub struct Region {
    pub area: Area,
    /// Share of the picture that differs inside this region.
    pub share: f64,
    /// Average difference there, on the 0 to 255 scale.
    pub by: f64,
    /// Above 0 when the first picture has more detail there, below when the second has.
    pub detail: f64,
}

pub struct Difference {
    /// Average difference of the compared points, softened and before any correction, 0 to 255.
    pub raw: f64,
    /// A change of brightness or color over the whole picture: size, brightness, blue, red.
    pub shift: Option<[f64; 4]>,
    pub regions: Vec<Region>,
    /// The correction behind `shift`.
    fit: Option<Fit>,
}

impl Difference {
    pub fn same(&self) -> bool {
        self.shift.is_none() && self.regions.is_empty()
    }
}

/// Differences smaller than this in one place are what scaling and compression leave behind.
const LOCAL: f32 = 20.;
/// A shift of the whole picture below this cannot be seen side by side.
const SHIFT: f64 = 2.5;
const TILE: usize = 8;
/// What the points of 2 by 2 tiles have to add up to, each as the square of its difference beyond `LOCAL`.
/// Squares tell the few strong points of a wrong digit from the many weak ones along a softened edge. The root of the
/// sum, measured on 1080p captions: web and HEVC exports and strong JPEG 16, an enlarged preview 27, a wrong white digit of 24 points on middle gray 45.
const ENOUGH: f64 = 35. * 35.;

/// What two pictures are of. In two takes a person never stands on the same point twice, so small strong differences say nothing there.
#[derive(Clone, Copy, PartialEq)]
pub enum Of { OneMoment, TwoTakes }

/// Where two pictures of one size differ. Scaling, compression and a pixel of movement at an edge do not count.
/// A shift over the whole picture is reported once, not in every region.
pub fn compare(a: &Picture, b: &Picture) -> Difference {
    compare_where(a, b, Of::OneMoment, &|_| true)
}

/// What scaling cannot change: brightness and two softened color differences.
fn prepare(p: &Picture) -> [Vec<f32>; 3] {
    let mut planes = p.planes();
    planes.iter_mut().for_each(|v| soften(v, p.w, p.h));
    // Most formats keep color at half size.
    planes[1..].iter_mut().for_each(|v| { soften(v, p.w, p.h); soften(v, p.w, p.h) });
    planes
}

/// Two pictures of one size, first as a whole at up to `wide` points across, then every point of them.
/// The small size shows faint changes over a large place, and the full size shows one wrong letter.
pub fn compare_full(a: &Picture, b: &Picture, wide: usize) -> Difference {
    let (w, h) = (a.w, a.h);
    if w <= wide { return compare(a, b) }
    let small = (wide, (wide * h / w).max(16));
    let mut d = compare(&a.sized(small.0, small.1), &b.sized(small.0, small.1));
    // Strips keep memory low. Each one also sees the lines around it, so the seams change nothing.
    const TALL: usize = TILE * 32;
    let strips = std::sync::Mutex::new((0..h).step_by(TALL));
    let found = std::sync::Mutex::new(vec![(0, 0., 0., 0.); w.div_ceil(TILE) * h.div_ceil(TILE)]);
    std::thread::scope(|s| {
        for _ in 0..2 {
            s.spawn(|| loop {
                let Some(top) = strips.lock().unwrap().next() else { break };
                let (from, end) = (top.saturating_sub(TILE), (top + TALL).min(h));
                let to = (end + TILE).min(h);
                let part = |p: &Picture| Picture { w, h: to - from, rgb: p.rgb[from * w * 3..to * w * 3].to_vec() };
                let (p, q) = (part(a), part(b));
                if p.rgb == q.rgb && d.fit.is_none() { continue }
                let (mut pa, pb) = (prepare(&p), prepare(&q));
                if let Some(fit) = &d.fit { fit.correct(&mut pa) }
                let rows = tiles(&pa, &pb, w, to - from, &|i| (top - from..end - from).contains(&(i / w)));
                let tw = w.div_ceil(TILE);
                let (skip, n) = ((top - from) / TILE, (end - top).div_ceil(TILE));
                found.lock().unwrap()[top / TILE * tw..][..n * tw].copy_from_slice(&rows[skip * tw..][..n * tw]);
            });
        }
    });
    let mut regions = regions(&found.into_inner().unwrap(), w, h, Of::OneMoment);
    let apart = |r: &Region| !regions.iter().any(|f| crate::layer::touch(&f.area, &r.area));
    let faint: Vec<Region> = std::mem::take(&mut d.regions).into_iter().filter(apart).collect();
    regions.extend(faint);
    regions.sort_by(|a, b| (b.share * b.by).total_cmp(&(a.share * a.by)));
    d.regions = regions;
    d
}

/// The same as `compare`, only at the points that `counts` allows.
pub fn compare_where(a: &Picture, b: &Picture, of: Of, counts: &dyn Fn(usize) -> bool) -> Difference {
    let (w, h) = (a.w, a.h);
    let (mut pa, pb) = (prepare(a), prepare(b));
    let (sum, n) = (0..w * h).filter(|i| counts(*i)).fold((0f64, 0usize), |s, i| (s.0 + far(at(&pa, i), at(&pb, i)) as f64, s.1 + 1));
    let raw = sum / n.max(1) as f64;
    let shifted = overall(&pa, &pb, w, h).and_then(|fit| {
        let mut sums = [0f64; 4];
        for i in 0..w * h {
            let was = at(&pa, i);
            let m = fit.apply(was);
            sums[0] += far(was, m) as f64;
            for k in 0..3 { sums[k + 1] += (was[k] - m[k]) as f64 }
        }
        sums.iter_mut().for_each(|s| *s /= (w * h) as f64);
        (sums[0] > SHIFT).then(|| { fit.correct(&mut pa); (sums, fit) })
    });
    let regions = regions(&tiles(&pa, &pb, w, h, counts), w, h, of);
    let (shift, fit) = shifted.unzip();
    Difference { raw, shift, regions, fit }
}

fn far(p: [f32; 3], q: [f32; 3]) -> f32 {
    (p[0] - q[0]).abs() + 0.6 * ((p[1] - q[1]).abs() + (p[2] - q[2]).abs())
}

fn at(p: &[Vec<f32>; 3], i: usize) -> [f32; 3] {
    [p[0][i], p[1][i], p[2][i]]
}

/// How many points differ in each tile, by how much, which picture has more detail there, and how strong it all is.
type Tile = (usize, f64, f64, f64);

fn tiles(pa: &[Vec<f32>; 3], pb: &[Vec<f32>; 3], w: usize, h: usize, counts: &dyn Fn(usize) -> bool) -> Vec<Tile> {
    let detail = |p: &[Vec<f32>; 3], x: usize, y: usize| (p[0][y * w + x] - p[0][y * w + (x + 1).min(w - 1)]).abs() + (p[0][y * w + x] - p[0][(y + 1).min(h - 1) * w + x]).abs();
    // Color at an edge is blurred by nearly every format. A value between its neighbors' values is such an edge.
    let spread = |p: &[Vec<f32>; 3]| [1, 2].map(|k| range(&p[k], w, h, 2));
    let (ra, rb) = (spread(pa), spread(pb));
    let outside = |p: [f32; 3], r: &[(Vec<f32>, Vec<f32>); 2], i: usize| (0..2).map(|k| (r[k].0[i] - p[k + 1]).max(p[k + 1] - r[k].1[i]).max(0.)).sum::<f32>();
    // Each point against the nearest match one step around it, both ways.
    let nearest = |p: &[Vec<f32>; 3], q: &[Vec<f32>; 3], r: &[(Vec<f32>, Vec<f32>); 2], x: usize, y: usize| {
        let me = at(p, y * w + x);
        let mut least = far(me, at(q, y * w + x));
        if least > LOCAL {
            let light = (y.saturating_sub(1)..=(y + 1).min(h - 1)).flat_map(|j| (x.saturating_sub(1)..=(x + 1).min(w - 1)).map(move |i| j * w + i))
                .map(|i| (me[0] - q[0][i]).abs()).fold(f32::MAX, f32::min);
            least = least.min(light + 0.6 * outside(me, r, y * w + x));
        }
        least
    };
    let tw = w.div_ceil(TILE);
    let mut tiles = vec![(0usize, 0f64, 0f64, 0f64); tw * h.div_ceil(TILE)];
    for y in 0..h {
        for x in 0..w {
            if !counts(y * w + x) { continue }
            let d = nearest(pa, pb, &rb, x, y).max(nearest(pb, pa, &ra, x, y));
            if d > LOCAL {
                let t = &mut tiles[y / TILE * tw + x / TILE];
                t.0 += 1;
                t.1 += d as f64;
                t.2 += (detail(pa, x, y) - detail(pb, x, y)) as f64;
                t.3 += ((d - LOCAL) as f64).powi(2);
            }
        }
    }
    tiles
}

/// Tiles that differ, as places a person can look at.
fn regions(tiles: &[Tile], w: usize, h: usize, of: Of) -> Vec<Region> {
    let (tw, th) = (w.div_ceil(TILE), h.div_ceil(TILE));
    let mut marked: Vec<bool> = tiles.iter().map(|t| of == Of::TwoTakes && t.0 >= 6).collect();
    // Four tiles are counted together, at every step of one tile, so a digit that lies across an edge still counts whole.
    for y in 0..if of == Of::OneMoment { th } else { 0 } {
        for x in 0..tw {
            let block = || (y..(y + 2).min(th)).flat_map(|j| (x..(x + 2).min(tw)).map(move |i| j * tw + i));
            if block().map(|i| tiles[i].3).sum::<f64>() >= ENOUGH { block().for_each(|i| marked[i] |= tiles[i].0 > 0) }
        }
    }
    // Two things in one set stay apart, while the parts of one changed word are one place.
    let reach = if of == Of::TwoTakes { 1 } else { 2 };
    let mut regions: Vec<Region> = islands(&marked, tw, th, reach).into_iter().filter_map(|island| {
        let (n, sum, detail) = island.iter().fold((0, 0., 0.), |s, i| (s.0 + tiles[*i].0, s.1 + tiles[*i].1, s.2 + tiles[*i].2));
        if of == Of::TwoTakes && (n < 12 || (island.len() == 1 && sum / (n as f64) < 40.)) { return None }
        let area = bounds(&island, tw).map(|v| v * TILE);
        let (r, b) = ((area[0] + area[2]).min(w), (area[1] + area[3]).min(h));
        Some(Region {
            area: [area[0] as f64 / w as f64, area[1] as f64 / h as f64, (r - area[0]) as f64 / w as f64, (b - area[1]) as f64 / h as f64],
            share: n as f64 / (w * h) as f64, by: sum / n as f64, detail: detail / n as f64,
        })
    }).collect();
    regions.sort_by(|a, b| (b.share * b.by).total_cmp(&(a.share * a.by)));
    regions
}

/// The lowest and highest value within `reach` steps of each point.
pub fn range(v: &[f32], w: usize, h: usize, reach: usize) -> (Vec<f32>, Vec<f32>) {
    let one = |pick: fn(f32, f32) -> f32| {
        let mut across = vec![0.; w * h];
        for y in 0..h {
            let row = &v[y * w..][..w];
            for x in 0..w { across[y * w + x] = row[x.saturating_sub(reach)..(x + reach + 1).min(w)].iter().copied().reduce(pick).unwrap() }
        }
        let mut out = across.clone();
        for y in 0..h {
            for j in (y.saturating_sub(reach)..(y + reach + 1).min(h)).filter(|j| *j != y) {
                for x in 0..w { out[y * w + x] = pick(out[y * w + x], across[j * w + x]) }
            }
        }
        out
    };
    (one(f32::min), one(f32::max))
}

/// Groups of marked tiles, joined across gaps smaller than `reach` tiles.
pub fn islands(marked: &[bool], w: usize, h: usize, reach: usize) -> Vec<Vec<usize>> {
    let (mut seen, mut all) = (vec![false; marked.len()], Vec::new());
    for start in 0..marked.len() {
        if !marked[start] || seen[start] { continue }
        let (mut island, mut next) = (Vec::new(), vec![start]);
        seen[start] = true;
        while let Some(i) = next.pop() {
            island.push(i);
            let (x, y) = (i % w, i / w);
            for j in y.saturating_sub(reach)..=(y + reach).min(h - 1) {
                for k in x.saturating_sub(reach)..=(x + reach).min(w - 1) {
                    let n = j * w + k;
                    if marked[n] && !seen[n] {
                        seen[n] = true;
                        next.push(n);
                    }
                }
            }
        }
        all.push(island);
    }
    all
}

/// Left, top, width and height in tiles.
pub fn bounds(island: &[usize], w: usize) -> [usize; 4] {
    let x = || island.iter().map(|i| i % w);
    let y = || island.iter().map(|i| i / w);
    let (l, t) = (x().min().unwrap(), y().min().unwrap());
    [l, t, x().max().unwrap() + 1 - l, y().max().unwrap() + 1 - t]
}

/// Each output is a mix of the three inputs plus a constant.
pub struct Fit([[f64; 4]; 3]);

impl Fit {
    fn correct(&self, planes: &mut [Vec<f32>; 3]) {
        for i in 0..planes[0].len() {
            let m = self.apply(at(planes, i));
            for k in 0..3 { planes[k][i] = m[k] }
        }
    }
    pub fn apply(&self, p: [f32; 3]) -> [f32; 3] {
        [0, 1, 2].map(|k| {
            let m = &self.0[k];
            (m[0] * p[0] as f64 + m[1] * p[1] as f64 + m[2] * p[2] as f64 + m[3]) as f32
        })
    }
}

/// The color change that explains most of the picture, or nothing when no single change does.
fn overall(a: &[Vec<f32>; 3], b: &[Vec<f32>; 3], w: usize, h: usize) -> Option<Fit> {
    let step = ((w * h) as f64 / 20000.).sqrt().ceil().max(1.) as usize;
    let mut points = Vec::new();
    for y in (step / 2..h).step_by(step) {
        for x in (step / 2..w).step_by(step) {
            let i = y * w + x;
            points.push(([a[0][i], a[1][i], a[2][i]], [b[0][i], b[1][i], b[2][i]]));
        }
    }
    let mut fit = {
        let middle = |k: usize| {
            let mut d: Vec<f32> = points.iter().map(|(p, q)| q[k] - p[k]).collect();
            let at = d.len() / 2;
            *d.select_nth_unstable_by(at, |x, y| x.total_cmp(y)).1 as f64
        };
        Fit([[1., 0., 0., middle(0)], [0., 1., 0., middle(1)], [0., 0., 1., middle(2)]])
    };
    let mut kept = 0;
    for _ in 0..8 {
        let far: Vec<f32> = points.iter().map(|(p, q)| { let m = fit.apply(*p); (0..3).map(|k| (m[k] - q[k]).abs()).sum() }).collect();
        let mut sorted = far.clone();
        let at = sorted.len() / 2;
        let limit = (*sorted.select_nth_unstable_by(at, |x, y| x.total_cmp(y)).1 * 2.5).clamp(3., 24.);
        let good: Vec<_> = points.iter().zip(&far).filter(|(_, d)| **d <= limit).map(|(p, _)| p).collect();
        kept = good.len();
        if kept * 2 < points.len() { return None }
        fit = solve(&good);
    }
    (kept * 5 >= points.len() * 3).then_some(fit)
}

/// Least squares, held near "no change" where the picture has too few colors to tell.
fn solve(points: &[&([f32; 3], [f32; 3])]) -> Fit {
    let n = points.len() as f64;
    let mut m = [[0f64; 7]; 4];
    for (p, q) in points {
        let row = [p[0] as f64 / 64., p[1] as f64 / 64., p[2] as f64 / 64., 1.];
        for i in 0..4 {
            for j in 0..4 { m[i][j] += row[i] * row[j] }
            for k in 0..3 { m[i][4 + k] += row[i] * (q[k] - p[k]) as f64 }
        }
    }
    for (i, r) in m.iter_mut().enumerate().take(3) { r[i] += n * 0.01 }
    for i in 0..4 {
        let pivot = (i..4).max_by(|x, y| m[*x][i].abs().total_cmp(&m[*y][i].abs())).unwrap();
        m.swap(i, pivot);
        let lead = m[i];
        if lead[i].abs() < 1e-12 { continue }
        for (j, row) in m.iter_mut().enumerate() {
            if j != i {
                let f = row[i] / lead[i];
                for k in 0..7 { row[k] -= f * lead[k] }
            }
        }
    }
    let x = |i: usize, k: usize| if m[i][i].abs() < 1e-12 { 0. } else { m[i][4 + k] / m[i][i] };
    Fit([0, 1, 2].map(|k| {
        let mut r = [x(0, k) / 64., x(1, k) / 64., x(2, k) / 64., x(3, k)];
        r[k] += 1.;
        r
    }))
}
