//! Pure-Rust RGB24 labeled contact-sheet compositor with a self-contained 5x7 bitmap font.

pub struct ContactTile<'a> {
    pub label: String,
    pub rgb: &'a [u8],
}

#[derive(Debug, Clone, Copy)]
pub struct SheetConfig {
    pub tile_w: usize,
    pub tile_h: usize,
    pub cols: usize,
    pub gap: usize,
    pub label_h: usize,
}

impl SheetConfig {
    pub fn new(tile_w: usize, tile_h: usize, cols: usize, show_labels: bool) -> Self {
        Self {
            tile_w: tile_w.max(16),
            tile_h: tile_h.max(16),
            cols: cols.max(1),
            gap: 4,
            label_h: if show_labels { 16 } else { 0 },
        }
    }
}

fn glyph_5x7(ch: char) -> [u8; 7] {
    match ch.to_ascii_uppercase() {
        '0' => [0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110],
        '1' => [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        '2' => [0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111],
        '3' => [0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110],
        '4' => [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010],
        '5' => [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110],
        '6' => [0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110],
        '7' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000],
        '8' => [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110],
        '9' => [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100],
        'A' => [0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'B' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110],
        'C' => [0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110],
        'D' => [0b11100, 0b10010, 0b10001, 0b10001, 0b10001, 0b10010, 0b11100],
        'E' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111],
        'F' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000],
        'G' => [0b01110, 0b10001, 0b10000, 0b10111, 0b10001, 0b10001, 0b01110],
        'H' => [0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'I' => [0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        'J' => [0b00111, 0b00010, 0b00010, 0b00010, 0b10010, 0b10010, 0b01100],
        'K' => [0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001],
        'L' => [0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111],
        'M' => [0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001],
        'N' => [0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001, 0b10001],
        'O' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'P' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000],
        'Q' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10101, 0b10010, 0b01101],
        'R' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001],
        'S' => [0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110],
        'T' => [0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100],
        'U' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'V' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100],
        'W' => [0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b11011, 0b10001],
        'X' => [0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001],
        'Y' => [0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100],
        'Z' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111],
        '.' => [0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b01100, 0b01100],
        ':' => [0b00000, 0b01100, 0b01100, 0b00000, 0b01100, 0b01100, 0b00000],
        '-' => [0b00000, 0b00000, 0b00000, 0b11111, 0b00000, 0b00000, 0b00000],
        '/' => [0b00001, 0b00010, 0b00010, 0b00100, 0b01000, 0b01000, 0b10000],
        _ => [0; 7],
    }
}

fn draw_text(
    canvas: &mut [u8],
    cw: usize,
    ch: usize,
    x0: usize,
    y0: usize,
    max_x: usize,
    text: &str,
    rgb: [u8; 3],
) {
    let mut cx = x0;
    for glyph in text.chars() {
        if cx + 5 > max_x || cx + 5 > cw {
            break;
        }
        let rows = glyph_5x7(glyph);
        for (ry, &bits) in rows.iter().enumerate() {
            let py = y0 + ry;
            if py >= ch {
                break;
            }
            for rx in 0..5 {
                if (bits & (1 << (4 - rx))) != 0 {
                    let px = cx + rx;
                    let idx = (py * cw + px) * 3;
                    canvas[idx] = rgb[0];
                    canvas[idx + 1] = rgb[1];
                    canvas[idx + 2] = rgb[2];
                }
            }
        }
        cx += 6;
    }
}

/// Composes RGB24 tiles into a dark-framed grid with crisp bitmap labels.
pub fn compose_contact_sheet(tiles: &[ContactTile<'_>], cfg: &SheetConfig) -> (u32, u32, Vec<u8>) {
    if tiles.is_empty() {
        let w = (cfg.tile_w + cfg.gap * 2).max(16);
        let h = (cfg.tile_h + cfg.label_h + cfg.gap * 2).max(16);
        return (w as u32, h as u32, vec![16u8; w * h * 3]);
    }
    let cols = cfg.cols.min(tiles.len()).max(1);
    let rows = tiles.len().div_ceil(cols);
    let cell_h = cfg.tile_h + cfg.label_h;
    let cw = cols * cfg.tile_w + (cols + 1) * cfg.gap;
    let ch = rows * cell_h + (rows + 1) * cfg.gap;
    let mut canvas = vec![0u8; cw * ch * 3];
    for px in canvas.chunks_exact_mut(3) {
        px[0] = 16;
        px[1] = 17;
        px[2] = 20;
    }

    let tile_bytes = cfg.tile_w * cfg.tile_h * 3;
    for (idx, tile) in tiles.iter().enumerate() {
        let col = idx % cols;
        let row = idx / cols;
        let x0 = cfg.gap + col * (cfg.tile_w + cfg.gap);
        let y0 = cfg.gap + row * (cell_h + cfg.gap);

        if tile.rgb.len() >= tile_bytes {
            let row_bytes = cfg.tile_w * 3;
            for ty in 0..cfg.tile_h {
                let src = &tile.rgb[ty * row_bytes..(ty + 1) * row_bytes];
                let dst_off = ((y0 + ty) * cw + x0) * 3;
                canvas[dst_off..dst_off + row_bytes].copy_from_slice(src);
            }
        }

        if cfg.label_h > 0 {
            let ly0 = y0 + cfg.tile_h;
            for ly in ly0..(ly0 + cfg.label_h).min(ch) {
                for lx in x0..(x0 + cfg.tile_w).min(cw) {
                    let i = (ly * cw + lx) * 3;
                    canvas[i] = 24;
                    canvas[i + 1] = 26;
                    canvas[i + 2] = 32;
                }
            }
            let text_y = ly0 + cfg.label_h.saturating_sub(7) / 2;
            draw_text(
                &mut canvas,
                cw,
                ch,
                x0 + 6,
                text_y,
                (x0 + cfg.tile_w).saturating_sub(4),
                &tile.label,
                [242, 243, 245],
            );
        }
    }

    (cw as u32, ch as u32, canvas)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composes_labeled_multi_row_sheet_with_exact_dimensions() {
        let tw = 80;
        let th = 44;
        let tile_a = vec![120u8; tw * th * 3];
        let tile_b = vec![60u8; tw * th * 3];
        let tile_c = vec![200u8; tw * th * 3];
        let tiles = [
            ContactTile { label: "F0 0.00S".into(), rgb: &tile_a },
            ContactTile { label: "F30 1.00S".into(), rgb: &tile_b },
            ContactTile { label: "F60 2.00S".into(), rgb: &tile_c },
        ];
        let cfg = SheetConfig::new(tw, th, 2, true);
        let (cw, ch, rgb) = compose_contact_sheet(&tiles, &cfg);
        assert_eq!(cw, 2 * 80 + 3 * 4);
        assert_eq!(ch, 2 * (44 + 16) + 3 * 4);
        assert_eq!(rgb.len(), (cw * ch * 3) as usize);

        // Verify bitmap label text pixels were actually drawn inside tile 0's label bar.
        let mut bright_label_px = 0usize;
        for y in (4 + 44)..(4 + 44 + 16) {
            for x in 4..(4 + 80) {
                let i = (y * cw as usize + x) * 3;
                if rgb[i] > 200 && rgb[i + 1] > 200 && rgb[i + 2] > 200 {
                    bright_label_px += 1;
                }
            }
        }
        assert!(bright_label_px > 20, "expected crisp label pixels, got {bright_label_px}");
    }

    #[test]
    fn single_tile_without_labels_has_expected_size() {
        let tile = vec![90u8; 32 * 24 * 3];
        let cfg = SheetConfig::new(32, 24, 4, false);
        let (cw, ch, rgb) = compose_contact_sheet(&[ContactTile { label: String::new(), rgb: &tile }], &cfg);
        assert_eq!(cw, 32 + 8);
        assert_eq!(ch, 24 + 8);
        assert_eq!(rgb.len(), (cw * ch * 3) as usize);
    }
}
