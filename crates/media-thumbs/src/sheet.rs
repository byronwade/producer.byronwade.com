//! Pictures laid side by side, to compare them.
use crate::picture::Picture;

pub fn fill(p: &mut Picture, x: usize, y: usize, w: usize, h: usize, c: [u8; 3]) {
    for row in y..(y + h).min(p.h) {
        for px in p.rgb[(row * p.w + x) * 3..(row * p.w + (x + w).min(p.w)) * 3].chunks_exact_mut(3) {
            px.copy_from_slice(&c);
        }
    }
}

pub fn paste(on: &mut Picture, p: &Picture, x: usize, y: usize) {
    for row in 0..p.h.min(on.h.saturating_sub(y)) {
        let n = p.w.min(on.w.saturating_sub(x)) * 3;
        let to = ((y + row) * on.w + x) * 3;
        on.rgb[to..to + n].copy_from_slice(&p.rgb[row * p.w * 3..][..n]);
    }
}

/// Rows of pictures, each no wider than `wide`, in the order given.
pub fn grid(all: &[Picture], wide: usize, columns: usize) -> Picture {
    const GAP: usize = 12;
    let columns = columns.min(all.len()).max(1);
    let rows: Vec<&[Picture]> = all.chunks(columns).collect();
    let tall: Vec<usize> = rows.iter().map(|r| r.iter().map(|p| p.h).max().unwrap_or(0)).collect();
    let (w, h) = (columns * (wide + GAP) + GAP, tall.iter().map(|t| t + GAP).sum::<usize>() + GAP);
    let mut out = Picture::new(w, h, [24, 24, 26].repeat(w * h));
    let mut y = GAP;
    for (row, t) in rows.iter().zip(&tall) {
        for (i, p) in row.iter().enumerate() {
            paste(&mut out, p, GAP + i * (wide + GAP) + (wide - p.w.min(wide)) / 2, y);
        }
        y += t + GAP;
    }
    out
}
