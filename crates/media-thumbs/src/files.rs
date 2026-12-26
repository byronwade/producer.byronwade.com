//! Saving and opening pictures. Nothing here ever replaces a file.
use crate::{picture::Picture, Result};
use sha2::{Digest, Sha256};
use std::{fs::File, io::{BufReader, BufWriter, ErrorKind, Write}, path::Path};

pub fn save(file: &Path, bytes: &[u8]) -> Result<()> {
    let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let mut f = File::create_new(file).map_err(|e| match e.kind() {
        ErrorKind::AlreadyExists => format!("This job folder already holds {name}. Use a new folder."),
        _ => format!("Cannot save {name}: {e}"),
    })?;
    f.write_all(bytes).map_err(|e| format!("Cannot save {name}: {e}"))
}

pub fn folder(path: &Path) -> Result<()> {
    std::fs::create_dir(path).map_err(|e| match e.kind() {
        ErrorKind::AlreadyExists => format!("This job folder already holds {}. Use a new folder.", path.file_name().unwrap_or_default().to_string_lossy()),
        _ => format!("Cannot make a folder for the pictures: {e}"),
    })
}

/// Refuse a folder that already holds something this job would write, before any work is done.
pub fn claim(output: &Path, names: &[&str]) -> Result<()> {
    match names.iter().find(|n| output.join(n).symlink_metadata().is_ok()) {
        Some(n) => Err(format!("This job folder already holds {n}. Use a new folder.")),
        None => Ok(()),
    }
}

fn png_bytes(w: usize, h: usize, data: &[u8], color: png::ColorType) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut e = png::Encoder::new(BufWriter::new(&mut out), w as u32, h as u32);
    e.set_color(color);
    e.set_depth(png::BitDepth::Eight);
    e.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
    e.set_compression(png::Compression::Balanced);
    let plain = |e: png::EncodingError| format!("Cannot make the PNG: {e}");
    let mut writer = e.write_header().map_err(plain)?;
    writer.write_image_data(data).map_err(plain)?;
    writer.finish().map_err(plain)?;
    Ok(out)
}

pub fn png(p: &Picture) -> Result<Vec<u8>> {
    png_bytes(p.w, p.h, &p.rgb, png::ColorType::Rgb)
}

/// A picture with see-through parts, for other programs.
pub fn png_cut(p: &Picture, alpha: &[u8]) -> Result<Vec<u8>> {
    let mixed: Vec<u8> = p.rgb.chunks_exact(3).zip(alpha).flat_map(|(c, a)| [c[0], c[1], c[2], *a]).collect();
    png_bytes(p.w, p.h, &mixed, png::ColorType::Rgba)
}

/// The best quality that fits in `most` bytes, with the quality used.
pub fn jpeg(p: &Picture, most: usize) -> Result<(Vec<u8>, u8)> {
    for quality in [95, 92, 88, 84, 78, 70, 60, 45, 30] {
        let mut out = Vec::new();
        let mut e = jpeg_encoder::Encoder::new(&mut out, quality);
        // Full color detail keeps the edges of colored letters clean.
        e.set_sampling_factor(if quality > 80 { jpeg_encoder::SamplingFactor::R_4_4_4 } else { jpeg_encoder::SamplingFactor::R_4_2_0 });
        e.set_optimized_huffman_tables(true);
        e.encode(&p.rgb, p.w as u16, p.h as u16, jpeg_encoder::ColorType::Rgb).map_err(|e| format!("Cannot make the JPEG: {e}"))?;
        if out.len() <= most {
            return Ok((out, quality));
        }
    }
    Err("This picture cannot be made small enough for the site".into())
}

/// Colors, and how solid each pixel is when the file says so. Also reads a 16-bit gray matte.
pub fn open_png(file: &Path) -> Result<(Picture, Option<Vec<u8>>)> {
    let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let bad = || format!("{name} cannot be read as a PNG picture");
    let mut d = png::Decoder::new(BufReader::new(File::open(file).map_err(|e| media_core::plain(file, &e))?));
    d.set_transformations(png::Transformations::normalize_to_color8());
    let mut r = d.read_info().map_err(|_| bad())?;
    let (w, h) = (r.info().width as usize, r.info().height as usize);
    if w.max(h) > 16384 || w.min(h) < 16 {
        return Err(format!("{name} must be between 16 and 16384 pixels on each side"));
    }
    let mut data = vec![0; r.output_buffer_size().ok_or_else(bad)?];
    r.next_frame(&mut data).map_err(|_| bad())?;
    let (color, _) = r.output_color_type();
    let n = color.samples();
    let (mut rgb, mut alpha) = (Vec::with_capacity(w * h * 3), Vec::new());
    for c in data.chunks_exact(n) {
        rgb.extend(if n < 3 { [c[0]; 3] } else { [c[0], c[1], c[2]] });
        if n % 2 == 0 {
            alpha.push(c[n - 1]);
        }
    }
    Ok((Picture::new(w, h, rgb), (!alpha.is_empty()).then_some(alpha)))
}

/// Names a picture by what it shows, so an approval cannot slip to another one.
pub fn id(p: &Picture) -> String {
    let mut s = Sha256::new();
    s.update((p.w as u64).to_le_bytes());
    s.update((p.h as u64).to_le_bytes());
    s.update(&p.rgb);
    s.finalize().iter().map(|b| format!("{b:02x}")).collect()
}
