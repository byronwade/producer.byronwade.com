//! Slow camera moves over a still. Positions fall between pixels, so a gentle move does not jitter.

/// The part of the picture in view, from 0 to 1.
#[derive(Clone, Copy)]
pub struct View {
    pub x: f64,
    pub y: f64,
    pub size: f64,
}

/// Catmull-Rom weights at 14 bits, with the first of four source pixels for each output pixel.
fn weights(count: usize, from: f64, size: f64) -> Vec<(isize, [i32; 4])> {
    (0..count)
        .map(|i| {
            let at = (i as f64 + 0.5) * size + from * count as f64 - 0.5;
            let base = at.floor();
            let t = at - base;
            let w = [
                ((-0.5 * t + 1.) * t - 0.5) * t,
                (1.5 * t - 2.5) * t * t + 1.,
                ((-1.5 * t + 2.) * t + 0.5) * t,
                (0.5 * t - 0.5) * t * t,
            ];
            let mut fixed = w.map(|w| (w * 16384.).round() as i32);
            fixed[1] += 16384 - fixed.iter().sum::<i32>();
            (base as isize - 1, fixed)
        })
        .collect()
}

fn plane(source: &[u8], width: usize, height: usize, view: View, out: &mut Vec<u8>) {
    let across = weights(width, view.x, view.size);
    let down = weights(height, view.y, view.size);
    let mut row = vec![0u8; width + 8];
    // Each source row is resized once and used by up to four output rows.
    let mut kept: Vec<(usize, Vec<i16>)> = (0..4).map(|_| (usize::MAX, vec![0; width])).collect();
    for (first, w) in down {
        let rows: [usize; 4] = std::array::from_fn(|k| (first + k as isize).clamp(0, height as isize - 1) as usize);
        for y in rows {
            if kept[y % 4].0 != y {
                let line = &source[y * width..][..width];
                row[..4].fill(line[0]);
                row[4..width + 4].copy_from_slice(line);
                row[width + 4..].fill(line[width - 1]);
                kept[y % 4].0 = y;
                for (o, (x, w)) in kept[y % 4].1.iter_mut().zip(&across) {
                    let at = (x + 4).clamp(0, width as isize + 4) as usize;
                    let p: &[u8; 4] = row[at..at + 4].try_into().unwrap();
                    *o = ((p[0] as i32 * w[0] + p[1] as i32 * w[1] + p[2] as i32 * w[2] + p[3] as i32 * w[3] + 128) >> 8) as i16;
                }
            }
        }
        let [a, b, c, d] = rows.map(|y| &kept[y % 4].1[..width]);
        out.extend((0..width).map(|i| {
            ((a[i] as i32 * w[0] + b[i] as i32 * w[1] + c[i] as i32 * w[2] + d[i] as i32 * w[3] + (1 << 19)) >> 20).clamp(0, 255) as u8
        }));
    }
}

/// One frame of 4:2:0 video, seen through `view`.
pub fn frame(source: &[u8], width: usize, height: usize, view: View, out: &mut Vec<u8>) {
    out.clear();
    let (luma, chroma) = source.split_at(width * height);
    let (blue, red) = chroma.split_at(width * height / 4);
    plane(luma, width, height, view, out);
    plane(blue, width / 2, height / 2, view, out);
    plane(red, width / 2, height / 2, view, out);
}
