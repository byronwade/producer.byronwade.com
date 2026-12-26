//! OpenEXR and DPX files, written here because FFmpeg leaves color, timecode and part of the DPX header out.
use crate::{color::{self, Color, Convert, Viewing}, frames::{planes, Sum}, timecode::Timecode};
use flate2::{write::ZlibEncoder, Compression};
use std::io::Write;

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Exr,
    Dpx,
}

pub struct Picture {
    pub kind: Kind,
    pub width: usize,
    pub height: usize,
    /// Pixel width over height.
    pub shape: f32,
    pub color: Color,
    pub viewing: Viewing,
}

impl Picture {
    /// Nits at an EXR value of 1. Standard range keeps white at 1. HDR puts 100 nits there.
    pub fn exr_unit(&self) -> f64 {
        if self.color.hdr() { 100. } else { self.viewing.sdr_white }
    }

    pub fn write(&self, convert: &Convert, frame: &[u16], at: Timecode, number: u64, threads: usize) -> (Vec<u8>, Sum) {
        match self.kind {
            Kind::Exr => self.exr(convert, frame, at, threads),
            Kind::Dpx => self.dpx(convert, frame, at, number, threads),
        }
    }

    /// Run `block` over groups of rows on several threads and keep the results in order.
    fn blocks(&self, rows: usize, threads: usize, block: impl Fn(std::ops::Range<usize>) -> (Vec<u8>, Sum) + Sync) -> (Vec<Vec<u8>>, Sum) {
        let starts: Vec<usize> = (0..self.height).step_by(rows).collect();
        let next = std::sync::atomic::AtomicUsize::new(0);
        let mut done: Vec<(usize, Vec<u8>, Sum)> = std::thread::scope(|scope| {
            let jobs: Vec<_> = (0..threads)
                .map(|_| {
                    scope.spawn(|| {
                        let mut mine = Vec::new();
                        while let Some(&y) = starts.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                            let (data, sum) = block(y..(y + rows).min(self.height));
                            mine.push((y, data, sum));
                        }
                        mine
                    })
                })
                .collect();
            jobs.into_iter().flat_map(|j| j.join().unwrap()).collect()
        });
        done.sort_by_key(|d| d.0);
        let mut all = Sum::default();
        for (_, _, sum) in &done {
            all.top = all.top.max(sum.top);
            all.total += sum.total;
        }
        (done.into_iter().map(|d| d.1).collect(), all)
    }

    fn exr(&self, convert: &Convert, frame: &[u16], at: Timecode, threads: usize) -> (Vec<u8>, Sum) {
        let (w, input) = (self.width, planes(frame));
        let unit = 1. / self.exr_unit() as f32;
        let (chunks, sum) = self.blocks(16, threads, |rows| {
            let mut sum = Sum::default();
            let mut raw = vec![0u8; w * 6 * rows.len()];
            for (row, line) in rows.clone().zip(raw.chunks_exact_mut(w * 6)) {
                for x in 0..w {
                    let i = row * w + x;
                    let light = convert.light([input[0][i], input[1][i], input[2][i]]);
                    let top = light[0].max(light[1]).max(light[2]);
                    sum.top = sum.top.max(top);
                    sum.total += top as f64;
                    // Channels are stored in name order: B, G, R.
                    for (channel, value) in [light[2], light[1], light[0]].into_iter().enumerate() {
                        let p = (channel * w + x) * 2;
                        line[p..p + 2].copy_from_slice(&half(value * unit).to_le_bytes());
                    }
                }
            }
            // The ZIP scheme of OpenEXR: even bytes, then odd bytes, then differences.
            let mut split: Vec<u8> = raw.iter().step_by(2).chain(raw.iter().skip(1).step_by(2)).copied().collect();
            for i in (1..split.len()).rev() {
                split[i] = split[i].wrapping_sub(split[i - 1]).wrapping_add(128);
            }
            let mut zip = ZlibEncoder::new(Vec::with_capacity(raw.len() / 2), Compression::new(3));
            zip.write_all(&split).unwrap();
            let packed = zip.finish().unwrap();
            let body = if packed.len() < raw.len() { packed } else { raw };
            let mut chunk = (rows.start as i32).to_le_bytes().to_vec();
            chunk.extend((body.len() as i32).to_le_bytes());
            chunk.extend(body);
            (chunk, sum)
        });

        let mut out = vec![0x76, 0x2f, 0x31, 0x01, 2, 0, 0, 0];
        let mut put = |name: &str, kind: &str, value: &[u8]| {
            for text in [name, kind] {
                out.extend(text.as_bytes());
                out.push(0);
            }
            out.extend((value.len() as i32).to_le_bytes());
            out.extend(value);
        };
        let floats = |v: &[f32]| v.iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<u8>>();
        let ints = |v: &[i32]| v.iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<u8>>();
        let window = ints(&[0, 0, w as i32 - 1, self.height as i32 - 1]);
        let mut channels = Vec::new();
        for name in *b"BGR" {
            channels.extend([name, 0]);
            channels.extend(ints(&[1, 0, 1, 1]));
        }
        channels.push(0);
        let mut points: Vec<f32> = self.color.primaries.iter().flatten().map(|v| *v as f32).collect();
        points.extend(color::D65.map(|v| v as f32));
        let rate = at.rate;
        put("channels", "chlist", &channels);
        put("chromaticities", "chromaticities", &floats(&points));
        put("comments", "string", format!("Linear light, {}. A value of 1 is {} nits.", self.color.name, self.exr_unit()).as_bytes());
        put("compression", "compression", &[3]);
        put("dataWindow", "box2i", &window);
        put("displayWindow", "box2i", &window);
        put("framesPerSecond", "rational", &ints(&[rate.num as i32, rate.den as i32]));
        put("lineOrder", "lineOrder", &[0]);
        put("pixelAspectRatio", "float", &floats(&[self.shape]));
        put("screenWindowCenter", "v2f", &floats(&[0., 0.]));
        put("screenWindowWidth", "float", &floats(&[1.]));
        put("timeCode", "timecode", &ints(&[at.packed() as i32, 0]));
        put("whiteLuminance", "float", &floats(&[self.exr_unit() as f32]));
        out.push(0);
        let mut offset = (out.len() + chunks.len() * 8) as u64;
        for chunk in &chunks {
            out.extend(offset.to_le_bytes());
            offset += chunk.len() as u64;
        }
        for chunk in chunks {
            out.extend(chunk);
        }
        (out, sum)
    }

    /// 10-bit full range RGB, one pixel in each big-endian word, behind a complete 2048-byte header.
    fn dpx(&self, convert: &Convert, frame: &[u16], at: Timecode, number: u64, threads: usize) -> (Vec<u8>, Sum) {
        let (w, [a, b, c]) = (self.width, planes(frame));
        let (parts, sum) = self.blocks(self.height.div_ceil(threads), threads, |rows| {
            let mut sum = Sum::default();
            let mut out = Vec::with_capacity(rows.len() * w * 4);
            for i in rows.start * w..rows.end * w {
                let light = convert.light([a[i], b[i], c[i]]);
                let top = light[0].max(light[1]).max(light[2]);
                sum.top = sum.top.max(top);
                sum.total += top as f64;
                let [r, g, b] = convert.signal(light).map(|v| (v * 1023. + 0.5).clamp(0., 1023.) as u32);
                out.extend((r << 22 | g << 12 | b << 2).to_be_bytes());
            }
            (out, sum)
        });
        let size = 2048 + w * self.height * 4;
        let mut h = vec![0u8; 2048];
        let mut put = |at: usize, value: &[u8]| h[at..at + value.len()].copy_from_slice(value);
        let word = |v: u32| v.to_be_bytes();
        let none = [0xff; 4];
        for (at, value) in [(4, 2048), (16, size as u32), (20, 1), (24, 1664), (28, 384)] {
            put(at, &word(value));
        }
        put(0, b"SDPX");
        put(8, b"V1.0");
        put(160, b"LogicCut Studio");
        put(660, &none);
        put(770, &1u16.to_be_bytes());
        put(772, &word(w as u32));
        put(776, &word(self.height as u32));
        // Black and peak codes. The matching densities do not apply to video.
        put(784, &word(0));
        put(788, &none);
        put(792, &word(1023));
        put(796, &none);
        // 6 is BT.709. DPX has no code for PQ, HLG or P3, so those are marked 4, unspecified video.
        let code = |same: bool| if same { 6 } else { 4 };
        let is = |c: Color| c.primaries == color::P709;
        put(800, &[50, code(is(self.color) && self.color.curve == color::Curve::Bt1886), code(is(self.color)), 10]);
        put(804, &1u16.to_be_bytes());
        put(808, &word(2048));
        put(820, format!("RGB {}", self.color.name).as_bytes());
        for at in (1408..1432).step_by(4) {
            put(at, &none);
        }
        let shape = (self.shape * 10000.).round() as u32;
        put(1628, &word(if shape == 10000 { 1 } else { shape }));
        put(1632, &word(if shape == 10000 { 1 } else { 10000 }));
        let fps = (at.rate.value() as f32).to_be_bytes();
        put(1712, &word(number as u32));
        put(1716, &none);
        put(1720, &word(1));
        put(1724, &fps);
        put(1728, &none);
        put(1920, &word(at.packed()));
        put(1932, &none);
        put(1936, &none);
        put(1940, &fps);
        for at in (1944..1972).step_by(4) {
            put(at, &none);
        }
        h.reserve(size - 2048);
        for part in parts {
            h.extend(part);
        }
        (h, sum)
    }
}

/// Round to a 16-bit float. Light is never negative here.
pub fn half(v: f32) -> u16 {
    let bits = v.clamp(0., 65504.).to_bits();
    let exponent = (bits >> 23) as i32 - 112;
    let round = |value: u32, shift: u32| {
        let (low, middle) = (value & ((1 << shift) - 1), 1 << (shift - 1));
        let up = low > middle || (low == middle && value >> shift & 1 == 1);
        (value >> shift) + up as u32
    };
    if exponent <= 0 {
        let shift = 14 - exponent;
        return if shift > 24 { 0 } else { round(bits & 0x7f_ffff | 0x80_0000, shift as u32) as u16 };
    }
    round(bits - (112 << 23), 13) as u16
}

#[cfg(test)]
mod tests {
    use super::half;
    #[test]
    fn halves() {
        for (v, h) in [(0., 0), (1., 0x3c00), (0.5, 0x3800), (65504., 0x7bff), (1e9, 0x7bff), (2f32.powi(-14), 0x0400),
            (2f32.powi(-24), 1), (2f32.powi(-15), 0x0200), (1. + 1. / 2048., 0x3c00), (1. + 3. / 2048., 0x3c02), (0.1, 0x2e66)] {
            assert_eq!(half(v), h, "{v}");
        }
    }
}
