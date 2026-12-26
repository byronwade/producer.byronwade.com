//! Reads one picture three ways and keeps what the readings agree on. That agreement is
//! the confidence, because the Windows reader does not report one of its own.
use crate::{
    ocr::{Reader, Rect, Word},
    Result,
};

#[derive(Clone, Debug)]
pub struct Found {
    pub text: String,
    /// Left, top, width and height as shares of the picture.
    pub rect: Rect,
    pub confidence: f64,
}
#[derive(Clone, Debug)]
pub struct Row {
    pub words: Vec<Found>,
}

impl Row {
    pub fn text(&self) -> String {
        self.words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ")
    }
    pub fn rect(&self) -> Rect {
        self.words.iter().map(|w| w.rect).reduce(join).unwrap_or_default()
    }
    /// Longer words count for more.
    pub fn confidence(&self) -> f64 {
        let size = |w: &Found| w.text.chars().count() as f64;
        self.words.iter().map(|w| w.confidence * size(w)).sum::<f64>() / self.words.iter().map(size).sum::<f64>().max(1.)
    }
}

pub fn join(a: Rect, b: Rect) -> Rect {
    let (x, y) = (a[0].min(b[0]), a[1].min(b[1]));
    [x, y, (a[0] + a[2]).max(b[0] + b[2]) - x, (a[1] + a[3]).max(b[1] + b[3]) - y]
}

/// Shared area as a share of the smaller box.
pub fn overlap(a: Rect, b: Rect) -> f64 {
    let side = |i: usize| ((a[i] + a[i + 2]).min(b[i] + b[i + 2]) - a[i].max(b[i])).max(0.);
    side(0) * side(1) / (a[2] * a[3]).min(b[2] * b[3]).max(1e-12)
}

/// Letters that must change to turn one text into the other.
pub fn edits(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.chars().enumerate() {
        let mut corner = std::mem::replace(&mut row[0], i + 1);
        for (j, y) in b.iter().enumerate() {
            let next = (corner + (x != *y) as usize).min(row[j] + 1).min(row[j + 1] + 1);
            corner = std::mem::replace(&mut row[j + 1], next);
        }
    }
    row[b.len()]
}

pub fn alike(a: &str, b: &str) -> f64 {
    1. - edits(a, b) as f64 / a.chars().count().max(b.chars().count()).max(1) as f64
}

/// Average down or blend up to a new size.
pub fn resize(from: &[u8], w: usize, h: usize, nw: usize, nh: usize) -> Vec<u8> {
    if (w, h) == (nw, nh) {
        return from.to_vec();
    }
    // Each output sample covers at least one input sample on either side of its center.
    let weights = |n: usize, m: usize| -> Vec<Vec<(usize, f32)>> {
        let step = n as f32 / m as f32;
        let reach = step.max(1.);
        (0..m).map(|i| {
            let center = (i as f32 + 0.5) * step - 0.5;
            let range = (center - reach).ceil().max(0.) as usize..=((center + reach).floor() as usize).min(n - 1);
            let mut list: Vec<_> = range.map(|k| (k, (1. - (k as f32 - center).abs() / reach).max(0.))).collect();
            let sum: f32 = list.iter().map(|x| x.1).sum();
            list.iter_mut().for_each(|x| x.1 /= sum.max(1e-6));
            list
        }).collect()
    };
    let (across, down) = (weights(w, nw), weights(h, nh));
    let mut wide = vec![0f32; nw * h];
    for (line, out) in from.chunks_exact(w).zip(wide.chunks_exact_mut(nw)) {
        for (o, list) in out.iter_mut().zip(&across) {
            *o = list.iter().map(|(k, f)| line[*k] as f32 * f).sum();
        }
    }
    let mut out = Vec::with_capacity(nw * nh);
    let mut sum = vec![0f32; nw];
    for list in &down {
        sum.fill(0.);
        for (k, f) in list {
            sum.iter_mut().zip(&wide[k * nw..]).for_each(|(s, x)| *s += x * f);
        }
        out.extend(sum.iter().map(|x| (x + 0.5) as u8));
    }
    out
}

/// Word sizes that suit the reader, as shares of the working picture.
const SIZES: [f64; 3] = [1., 1.45, 0.7];

pub fn picture(reader: &Reader, rgb: &[u8], width: usize, height: usize) -> Result<Vec<Row>> {
    let gray: Vec<u8> = rgb.chunks_exact(3).map(|p| ((p[0] as u32 * 77 + p[1] as u32 * 150 + p[2] as u32 * 29) >> 8) as u8).collect();
    let red: Vec<u8> = rgb.chunks_exact(3).map(|p| p[0]).collect();
    let read = |source: &[u8], size: f64| -> Result<Vec<Word>> {
        let size = size.min(reader.largest as f64 / width.max(height) as f64);
        let (w, h) = (((width as f64 * size) as usize).max(40), ((height as f64 * size) as usize).max(40));
        let mut words: Vec<Word> = reader.read(&resize(source, width, height, w, h), w, h)?.into_iter().flatten().collect();
        for word in &mut words {
            word.rect.iter_mut().enumerate().for_each(|(k, v)| *v /= if k % 2 == 0 { w } else { h } as f64);
        }
        Ok(words)
    };
    // Red alone tells apart colors that are equally bright, such as red on blue.
    let small = read(&red, SIZES[2])?;
    let mut words = agree(&[read(&gray, SIZES[0])?, read(&gray, SIZES[1])?, small.clone()]);
    if words.iter().any(|w| w.confidence < 0.6) {
        words.extend(agree(&[read(&red, SIZES[0])?, read(&red, SIZES[1])?, small]));
        words = apart(words);
    }
    Ok(rows(words, width as f64 / height as f64))
}

/// Each word with its share of support from the other readings.
fn agree(readings: &[Vec<Word>]) -> Vec<Found> {
    let inside = |w: &Word, r: &[Word]| -> String {
        let hit = |o: &&Word| {
            let (x, y) = (o.rect[0] + o.rect[2] / 2., o.rect[1] + o.rect[3] / 2.);
            x > w.rect[0] - 0.003 && x < w.rect[0] + w.rect[2] + 0.003 && y > w.rect[1] && y < w.rect[1] + w.rect[3]
        };
        r.iter().filter(hit).map(|o| o.text.as_str()).collect()
    };
    let mut all: Vec<Found> = Vec::new();
    for (i, reading) in readings.iter().enumerate() {
        for w in reading {
            let others = readings.iter().enumerate().filter(|(j, _)| *j != i);
            let sum: f64 = others.map(|(_, r)| alike(&w.text, &inside(w, r))).sum();
            all.push(Found { text: w.text.clone(), rect: w.rect, confidence: (sum / (readings.len() - 1) as f64).min(0.99) });
        }
    }
    apart(all)
}

/// Best supported first, then nothing that covers a word already kept.
fn apart(mut all: Vec<Found>) -> Vec<Found> {
    all.sort_by(|a, b| b.confidence.total_cmp(&a.confidence).then(b.text.len().cmp(&a.text.len())));
    let mut kept: Vec<Found> = Vec::new();
    for w in all {
        if kept.iter().all(|k| overlap(k.rect, w.rect) < 0.3) {
            kept.push(w);
        }
    }
    kept
}

/// Put words back into lines. A wide gap, as between boxes on a slate, starts a new one.
fn rows(mut words: Vec<Found>, aspect: f64) -> Vec<Row> {
    words.sort_by(|a, b| a.rect[0].total_cmp(&b.rect[0]));
    let mut rows: Vec<Row> = Vec::new();
    for w in words {
        let fits = |r: &&mut Row| {
            let last = r.words[r.words.len() - 1].rect;
            let (tall, short) = (last[3].max(w.rect[3]), last[3].min(w.rect[3]));
            let gap = (w.rect[0] - last[0] - last[2]) * aspect;
            let level = (last[1] + last[3] / 2. - w.rect[1] - w.rect[3] / 2.).abs();
            gap > -tall * 0.5 && gap < tall * 1.1 && level < tall * 0.5 && short > tall * 0.4
        };
        match rows.iter_mut().find(fits) {
            Some(r) => r.words.push(w),
            None => rows.push(Row { words: vec![w] }),
        }
    }
    rows.sort_by(|a, b| a.rect()[1].total_cmp(&b.rect()[1]));
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_edits() {
        assert_eq!((edits("kitten", "sitting"), edits("", "abc"), edits("abc", "abc")), (3, 3, 0));
    }
    #[test]
    fn resizing_keeps_flat_pictures_flat() {
        for (w, h) in [(7, 9), (40, 20), (13, 50)] {
            assert!(resize(&[100; 600], 30, 20, w, h).iter().all(|x| x.abs_diff(100) <= 1));
        }
    }
}
