//! Finding one patch of picture inside another. Light changes cancel out; color counts.

/// Color differences are small numbers, so they are weighed up against brightness.
const COLOR: f32 = 2.;
/// A patch covers the box plus this much of its surroundings, which fixes its edges.
const AROUND: f64 = 1.2;
const LANES: usize = 4;

/// A frame at full, half, quarter… size.
pub struct Pyramid {
    levels: Vec<(usize, usize, Vec<u8>)>,
}

impl Pyramid {
    pub fn new(data: &[u8], (w, h): (usize, usize)) -> Self {
        let mut levels = vec![(w, h, data.to_vec())];
        loop {
            let (w, h, from) = levels.last().unwrap();
            let (hw, hh) = (w / 2, h / 2);
            if hw < 24 || hh < 24 {
                return Self { levels };
            }
            let mut to = Vec::with_capacity(hw * hh * 3);
            for p in 0..3 {
                let plane = &from[p * w * h..];
                for y in 0..hh {
                    let (a, b) = (&plane[y * 2 * w..][..hw * 2], &plane[(y * 2 + 1) * w..][..hw * 2]);
                    to.extend(a.chunks_exact(2).zip(b.chunks_exact(2)).map(|(a, b)| ((a[0] as u16 + a[1] as u16 + b[0] as u16 + b[1] as u16 + 2) / 4) as u8));
                }
            }
            levels.push((hw, hh, to));
        }
    }

    /// An even grid of samples around a center. Past the edge, the edge repeats.
    fn sample(&self, cx: f64, cy: f64, pitch: f64, nx: usize, ny: usize) -> Grid {
        let level = (pitch.max(1.).log2() + 0.25).floor() as usize;
        let level = level.min(self.levels.len() - 1);
        let (w, h, data) = &self.levels[level];
        let k = 1. / (1 << level) as f64;
        // Pixel centers sit at half steps.
        let spot = |c: f64, i: usize, n: usize, size: usize| {
            let p = ((c + (i as f64 - (n - 1) as f64 / 2.) * pitch) * k - 0.5).clamp(0., (size - 1) as f64);
            let a = (p as usize).min(size - 2);
            (a, (p - a as f64) as f32)
        };
        let xs: Vec<_> = (0..nx).map(|i| spot(cx, i, nx, *w)).collect();
        let ys: Vec<_> = (0..ny).map(|i| spot(cy, i, ny, *h)).collect();
        let plane = |p: usize, gain: f32| -> Vec<f32> {
            let src = &data[p * w * h..];
            let mut out = Vec::with_capacity(nx * ny);
            for (y, fy) in &ys {
                let (a, b) = (&src[y * w..(y + 1) * w], &src[(y + 1) * w..(y + 2) * w]);
                out.extend(xs.iter().map(|(x, fx)| {
                    let top = a[*x] as f32 + (a[x + 1] as f32 - a[*x] as f32) * fx;
                    let low = b[*x] as f32 + (b[x + 1] as f32 - b[*x] as f32) * fx;
                    (top + (low - top) * fy - 128.) * gain
                }));
            }
            out
        };
        Grid { nx, ny, y: plane(0, 1.), u: plane(1, COLOR), v: plane(2, COLOR) }
    }
}

fn pad(p: &[f32], nx: usize, more: usize) -> Vec<f32> {
    p.chunks_exact(nx).flat_map(|row| row.iter().copied().chain(std::iter::repeat_n(0., more))).collect()
}

#[derive(Clone)]
pub struct Grid {
    nx: usize,
    ny: usize,
    y: Vec<f32>,
    u: Vec<f32>,
    v: Vec<f32>,
}

impl Grid {
    pub fn blend(&mut self, o: &Grid, k: f32) {
        for (a, b) in [(&mut self.y, &o.y), (&mut self.u, &o.u), (&mut self.v, &o.v)] {
            a.iter_mut().zip(b).for_each(|(a, b)| *a += (b - *a) * k);
        }
    }

    /// Every k by k cells as one. Cells left over at the end are dropped.
    fn coarse(&self, k: usize) -> Grid {
        let (nx, ny) = (self.nx / k, self.ny / k);
        let f = |p: &[f32]| {
            (0..nx * ny).map(|i| {
                let j = i / nx * k * self.nx + i % nx * k;
                (0..k).map(|r| p[j + r * self.nx..][..k].iter().sum::<f32>()).sum::<f32>() / (k * k) as f32
            }).collect()
        };
        Grid { nx, ny, y: f(&self.y), u: f(&self.u), v: f(&self.v) }
    }

    /// Empty columns at the end of each row.
    fn padded(&self, more: usize) -> Grid {
        Grid { nx: self.nx + more, ny: self.ny, y: pad(&self.y, self.nx, more), u: pad(&self.u, self.nx, more), v: pad(&self.v, self.nx, more) }
    }
}

/// How the box is cut into cells. The width is a multiple of eight so sums run in lanes.
#[derive(Clone)]
pub struct Shape {
    nx: usize,
    ny: usize,
    /// Box size in small-frame pixels at scale 1.
    pub w: f64,
    pub h: f64,
    weight: Vec<f32>,
}

impl Shape {
    pub fn new(w: f64, h: f64) -> Shape {
        let nx = ((20. * (w / h).sqrt() / 8.).round() as usize * 8).clamp(8, 48);
        let ny = ((nx as f64 * h / w).round() as usize).clamp(8, 48) / 2 * 2;
        Shape { nx, ny, w, h, weight: weights(nx, ny) }
    }
    fn pitch(&self, scale: f64) -> f64 {
        // One pitch for both directions keeps the picture's proportions.
        (self.w * AROUND / self.nx as f64).max(self.h * AROUND / self.ny as f64) * scale
    }
    pub fn look(&self, p: &Pyramid, at: Place) -> Grid {
        p.sample(at.x, at.y, self.pitch(at.scale), self.nx, self.ny)
    }
}

/// Cells near the middle count most, because corners of a box are often background.
fn weights(nx: usize, ny: usize) -> Vec<f32> {
    let f = |i: usize, n: usize| ((i as f64 + 0.5) / n as f64 * 2. - 1.) * AROUND;
    (0..nx * ny).map(|i| (-0.8 * (f(i % nx, nx).powi(2) + f(i / nx, ny).powi(2))).exp() as f32).collect()
}

#[derive(Clone, Copy, Debug)]
pub struct Place {
    pub x: f64,
    pub y: f64,
    pub scale: f64,
}

struct Kernel {
    /// Cells across, and empty ones after them so that rows fill the lanes.
    nx: usize,
    spare: usize,
    ny: usize,
    y: Vec<f32>,
    u: Vec<f32>,
    v: Vec<f32>,
    w: Vec<f32>,
    total: f32,
    energy: f32,
}

/// Flat patches match anything, so they need this much contrast to score.
const FLOOR: f32 = 12.;

impl Kernel {
    fn new(g: &Grid, w: &[f32]) -> Kernel {
        let total: f32 = w.iter().sum();
        let mean = g.y.iter().zip(w).map(|(y, w)| y * w).sum::<f32>() / total;
        let by = |p: &[f32], m: f32| p.iter().zip(w).map(|(v, w)| (v - m) * w).collect::<Vec<_>>();
        let square = |p: &[f32], m: f32| p.iter().zip(w).map(|(v, w)| (v - m) * (v - m) * w).sum::<f32>();
        let energy = square(&g.y, mean) + square(&g.u, 0.) + square(&g.v, 0.);
        let spare = g.nx.next_multiple_of(LANES) - g.nx;
        let wide = |p: Vec<f32>| if spare == 0 { p } else { pad(&p, g.nx, spare) };
        Kernel { nx: g.nx, spare, ny: g.ny, y: wide(by(&g.y, mean)), u: wide(by(&g.u, 0.)), v: wide(by(&g.v, 0.)), w: wide(w.to_vec()), total, energy }
    }

    /// Match scores at every offset in a larger grid.
    fn slide(&self, g: &Grid) -> (usize, usize, Vec<f32>) {
        let (ox, oy) = (g.nx - self.nx + 1, g.ny - self.ny + 1);
        let padded = (self.spare > 0).then(|| g.padded(self.spare));
        let (g, wide) = (padded.as_ref().unwrap_or(g), self.nx + self.spare);
        let power: Vec<f32> = (0..g.y.len()).map(|i| g.y[i] * g.y[i] + g.u[i] * g.u[i] + g.v[i] * g.v[i]).collect();
        let mut out = Vec::with_capacity(ox * oy);
        for y in 0..oy {
            for x in 0..ox {
                let (mut dot, mut sum, mut square) = ([0f32; LANES], [0f32; LANES], [0f32; LANES]);
                for row in 0..self.ny {
                    let (a, b) = (row * wide, (y + row) * g.nx + x);
                    let k = |p: &[f32], i: usize| -> [f32; LANES] { p[i..i + LANES].try_into().unwrap() };
                    for i in (0..wide).step_by(LANES) {
                        let (ky, ku, kv, w) = (k(&self.y, a + i), k(&self.u, a + i), k(&self.v, a + i), k(&self.w, a + i));
                        let (iy, iu, iv, e) = (k(&g.y, b + i), k(&g.u, b + i), k(&g.v, b + i), k(&power, b + i));
                        for l in 0..LANES {
                            dot[l] += ky[l] * iy[l] + ku[l] * iu[l] + kv[l] * iv[l];
                            sum[l] += w[l] * iy[l];
                            square[l] += w[l] * e[l];
                        }
                    }
                }
                let sum: f32 = sum.iter().sum();
                let energy = (square.iter().sum::<f32>() - sum * sum / self.total).max(0.);
                let floor = FLOOR * self.total;
                out.push(dot.iter().sum::<f32>() / ((self.energy + floor) * (energy + floor)).sqrt());
            }
        }
        (ox, oy, out)
    }
}

/// How alike two looks are, up to 1.
pub fn alike(a: &Grid, b: &Grid, shape: &Shape) -> f64 {
    Kernel::new(a, &shape.weight).slide(b).2[0] as f64
}

/// How much of the subject is in view: the share of blocks that still look like it.
pub fn in_view(known: &Grid, now: &Grid, shape: &Shape) -> f64 {
    let w = &shape.weight;
    let total: f32 = w.iter().sum();
    let level = |g: &Grid| {
        let m = g.y.iter().zip(w).map(|(y, w)| y * w).sum::<f32>() / total;
        (m, (g.y.iter().zip(w).map(|(y, w)| (y - m).powi(2) * w).sum::<f32>() / total).sqrt())
    };
    let ((ma, da), (mb, db)) = (level(known), level(now));
    let gain = ((da + 2.) / (db + 2.)).clamp(0.6, 1.6);
    let power = known.y.iter().zip(&known.u).zip(&known.v).zip(w).map(|(((y, u), v), w)| ((y - ma).powi(2) + u * u + v * v) * w).sum::<f32>() / total;
    let (mut seen, mut all) = (0., 0.);
    for by in (0..shape.ny).step_by(4) {
        for bx in (0..shape.nx).step_by(4) {
            let (mut off, mut own, mut weight) = (0., 0., 0.);
            for y in by..(by + 4).min(shape.ny) {
                let row = y * shape.nx + bx;
                for (i, w) in w.iter().enumerate().skip(row).take(4) {
                    let (a, b) = (known.y[i] - ma, (now.y[i] - mb) * gain);
                    off += ((a - b).powi(2) + (known.u[i] - now.u[i]).powi(2) + (known.v[i] - now.v[i]).powi(2)) * w;
                    own += (a * a + known.u[i].powi(2) + known.v[i].powi(2)) * w;
                    weight += w;
                }
            }
            all += weight;
            if off < 0.4 * own + 0.4 * power * weight + 20. * weight {
                seen += weight;
            }
        }
    }
    (seen / all) as f64
}

/// The top of a parabola through three even samples, as an offset from the middle one.
fn peak(a: f64, b: f64, c: f64) -> f64 {
    let bend = a - 2. * b + c;
    if bend < -1e-6 { ((a - c) / (2. * bend)).clamp(-0.5, 0.5) } else { 0. }
}

/// The best match near a place. Reach is in cells. Far and resized matches need to be better.
pub fn near(p: &Pyramid, looks: &[Grid], shape: &Shape, at: Place, reach: usize, scales: &[f64], pull: f64) -> (Place, f64) {
    let kernels: Vec<_> = looks.iter().map(|g| Kernel::new(g, &shape.weight)).collect();
    let mut tops: Vec<(f64, f64, Place)> = Vec::new(); // pulled score, score, place
    for s in scales {
        let (pitch, mut top) = (shape.pitch(at.scale * s), (f64::MIN, 0., at));
        let g = p.sample(at.x, at.y, pitch, shape.nx + reach * 2, shape.ny + reach * 2);
        for k in &kernels {
            let (ox, oy, map) = k.slide(&g);
            let (mut best, mut spot) = (f64::MIN, 0);
            for (i, v) in map.iter().enumerate() {
                let (dx, dy) = ((i % ox) as f64 - reach as f64, (i / ox) as f64 - reach as f64);
                let v = *v as f64 - pull * (dx * dx + dy * dy) / (reach * reach).max(1) as f64;
                if v > best {
                    (best, spot) = (v, i);
                }
            }
            if best > top.0 {
                let (x, y) = (spot % ox, spot / ox);
                let v = |i: usize| map[i] as f64;
                let fx = if x > 0 && x + 1 < ox { peak(v(spot - 1), v(spot), v(spot + 1)) } else { 0. };
                let fy = if y > 0 && y + 1 < oy { peak(v(spot - ox), v(spot), v(spot + ox)) } else { 0. };
                let shift = |c: usize, f: f64| (c as f64 - reach as f64 + f) * pitch;
                top = (best, v(spot), Place { x: at.x + shift(x, fx), y: at.y + shift(y, fy), scale: at.scale * s });
            }
        }
        tops.push(top);
    }
    let b = (0..tops.len()).max_by(|a, b| tops[*a].0.total_cmp(&tops[*b].0)).unwrap();
    let (_, score, mut place) = tops[b];
    if b > 0 && b + 1 < tops.len() {
        place.scale *= (scales[b + 1] / scales[b - 1]).sqrt().powf(peak(tops[b - 1].0, tops[b].0, tops[b + 1].0));
    }
    (place, score)
}

/// How well anything beside a place matches the look, up to two and a half widths and one height away.
/// A rough view is enough: it only has to notice that something is there.
pub fn beside(p: &Pyramid, look: &Grid, shape: &Shape, at: Place) -> f64 {
    const K: usize = 2;
    let (small, kx, ky) = (look.coarse(K), shape.nx / K, shape.ny / K);
    let kernel = Kernel::new(&small, &weights(kx, ky));
    let (rx, ry) = (kx * 5 / 2, ky);
    let mut best = 0f32;
    for s in [0.85, 1., 1.18] {
        let pitch = shape.pitch(at.scale * s) * K as f64;
        let (ox, _, map) = kernel.slide(&p.sample(at.x, at.y, pitch, kx + rx * 2, ky + ry * 2));
        for (i, v) in map.into_iter().enumerate() {
            let (dx, dy) = ((i % ox).abs_diff(rx), (i / ox).abs_diff(ry));
            // Closer than this it still overlaps itself.
            if dx * 5 >= kx * 4 || dy * 5 >= ky * 4 {
                best = best.max(v);
            }
        }
    }
    best as f64
}

/// The first look over the whole picture uses cells at least this many pixels wide.
const COARSE: f64 = 2.;

/// The best matches anywhere in the picture, best first, none on top of another.
pub fn anywhere(p: &Pyramid, looks: &[Grid], shape: &Shape, scale: f64, scales: &[f64]) -> Vec<(Place, f64)> {
    let (w, h) = (p.levels[0].0 as f64, p.levels[0].1 as f64);
    // One size of the subject: whether the look was a rough one, and the best places.
    let search = |scale: f64| {
        // Cells near the size of a pixel say little more than larger ones, and there would be very many.
        let k = [2, 4].into_iter().find(|k| shape.pitch(scale) * *k as f64 >= COARSE || shape.nx.min(shape.ny) < k * 4).unwrap_or(8);
        let pitch = shape.pitch(scale) * k as f64;
        let (kx, ky) = (shape.nx / k, shape.ny / k);
        let weight = weights(kx, ky);
        // Rows dropped from the look move its middle up a little.
        let low = (shape.ny - ky * k) as f64 / 2. * shape.pitch(scale);
        let (nx, ny) = ((w / pitch).ceil() as usize + kx, (h / pitch).ceil() as usize + ky);
        let g = p.sample(w / 2., h / 2., pitch, nx, ny);
        let mut found: Vec<(Place, f64)> = Vec::new();
        for look in looks {
            let (ox, oy, mut map) = Kernel::new(&look.coarse(k), &weight).slide(&g);
            for _ in 0..if k > 2 { 8 } else { 4 } {
                let Some((i, v)) = map.iter().copied().enumerate().max_by(|a, b| a.1.total_cmp(&b.1)).filter(|b| b.1 > 0.35) else { break };
                let (x, y) = (i % ox, i / ox);
                let at = |c: usize, n: usize, size: f64| size / 2. + (c as f64 - (n - 1) as f64 / 2.) * pitch;
                found.push((Place { x: at(x, ox, w), y: at(y, oy, h) + low, scale }, v as f64));
                let (rx, ry) = (shape.nx * 2 / 5 / k, shape.ny * 2 / 5 / k);
                for yy in y.saturating_sub(ry)..(y + ry + 1).min(oy) {
                    map[yy * ox + x.saturating_sub(rx)..yy * ox + (x + rx + 1).min(ox)].fill(-1.);
                }
            }
        }
        (k > 2, found)
    };
    let parts: Vec<_> = std::thread::scope(|s| {
        let search = &search;
        let work: Vec<_> = scales.iter().map(|k| s.spawn(move || search(scale * k))).collect();
        work.into_iter().map(|w| w.join().unwrap()).collect()
    });
    // After a rougher first look, check more places closely.
    let most = if parts.iter().any(|p| p.0) { 12 } else { 5 };
    let mut found: Vec<_> = parts.into_iter().flat_map(|p| p.1).collect();
    let apart = |list: Vec<(Place, f64)>, most: usize| {
        let mut kept: Vec<(Place, f64)> = Vec::new();
        for (c, v) in list {
            let same = |o: &(Place, f64)| (o.0.x - c.x).abs() < shape.w * c.scale * 0.5 && (o.0.y - c.y).abs() < shape.h * c.scale * 0.5;
            if kept.len() < most && !kept.iter().any(same) {
                kept.push((c, v));
            }
        }
        kept
    };
    found.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut fine: Vec<_> = apart(found, most).into_iter().map(|(c, _)| {
        let (c, _) = near(p, looks, shape, c, 3, &[0.87, 0.93, 1., 1.07, 1.15], 0.);
        near(p, looks, shape, c, 2, &[0.97, 1., 1.03], 0.)
    }).collect();
    fine.sort_by(|a, b| b.1.total_cmp(&a.1));
    apart(fine, 5)
}

impl Grid {
    pub fn same(&self, o: &Grid) -> bool {
        (self.nx, self.ny) == (o.nx, o.ny)
    }

    /// How far apart two looks are in color alone, in levels, near the middle of the subject.
    pub fn hue(&self, o: &Grid, shape: &Shape) -> f64 {
        let (mut sum, mut all) = (0., 0.);
        for by in (0..self.ny / 4 * 4).step_by(4) {
            for bx in (0..self.nx).step_by(4) {
                let (mut u, mut v, mut w) = (0., 0., 0.);
                for i in (by..by + 4).flat_map(|y| y * self.nx + bx..y * self.nx + bx + 4) {
                    let k = shape.weight[i] * shape.weight[i];
                    u += (self.u[i] - o.u[i]) * k;
                    v += (self.v[i] - o.v[i]) * k;
                    w += k;
                }
                sum += (u * u + v * v).sqrt() / COLOR;
                all += w;
            }
        }
        (sum / all) as f64
    }

    /// How the brightness of another look differs in the middle of the subject: by what factor,
    /// and how unevenly, both as logs. Another exposure changes every part by one factor.
    /// Another shirt changes only the shirt.
    pub fn light(&self, o: &Grid) -> (f64, f64) {
        let (across, down) = (self.nx / 4, self.ny / 4);
        let mut parts = Vec::new();
        // Not the lowest part, because legs and stands move.
        for by in down / 10..(down * 6).div_ceil(10) {
            for bx in across / 4..across - across / 4 {
                // Levels above black, with a little added so that dark parts do not swing the result.
                let level = |g: &Grid| {
                    let sum: f32 = (0..4).map(|y| g.y[(by * 4 + y) * self.nx + bx * 4..][..4].iter().sum::<f32>()).sum();
                    (sum / 16. + 112.).max(0.) + 24.
                };
                parts.push((level(o) / level(self)).ln() as f64);
            }
        }
        let n = parts.len() as f64;
        let mean = parts.iter().sum::<f64>() / n;
        (mean, (parts.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / n).sqrt())
    }
}
