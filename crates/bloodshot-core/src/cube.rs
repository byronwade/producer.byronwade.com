//! Bounded Adobe `.cube` 1D/3D LUT parser and trilinear/tetrahedral sampler
//! ported from `anomalyco/bloodshot` (`src/core/color/cube.blood`, MIT).

use std::fmt;

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum Interpolation {
    Trilinear,
    Tetrahedral,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum CubeIssue {
    MissingSize,
    InvalidSize,
    DuplicateHeader,
    LateHeader,
    UnknownHeader,
    InvalidTitle,
    ColumnCount,
    InvalidNumber,
    InvalidDomain,
    TooFewRows,
    TooManyRows,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub struct CubeError {
    pub line: usize,
    pub kind: CubeIssue,
}

impl fmt::Display for CubeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {:?}", self.line, self.kind)
    }
}

impl std::error::Error for CubeError {}

#[derive(Clone, Debug)]
pub struct CubeLut {
    title: String,
    size: usize,
    plane: usize,
    is_3d: bool,
    domain_min: [f32; 3],
    domain_max: [f32; 3],
    scale: [f64; 3],
    data: Vec<[f32; 3]>,
}

impl CubeLut {
    pub fn title(&self) -> &str {
        &self.title
    }
    pub fn size(&self) -> usize {
        self.size
    }
    pub fn is_3d(&self) -> bool {
        self.is_3d
    }
    pub fn rows(&self) -> &[[f32; 3]] {
        &self.data
    }

    pub fn parse(source: &str) -> Result<Self, CubeError> {
        let source = source.strip_prefix('\u{feff}').unwrap_or(source);
        let mut title = String::new();
        let mut has_title = false;
        let mut has_min = false;
        let mut has_max = false;
        let mut size = 0usize;
        let mut expected_rows = 0usize;
        let mut is_3d = false;
        let mut domain_min = [0.0f32; 3];
        let mut domain_max = [1.0f32; 3];
        let mut domain_line = 1usize;
        let mut data: Vec<[f32; 3]> = Vec::new();
        let mut last_line = 1usize;

        for (idx, raw) in source.split(['\n', '\r']).enumerate() {
            // Handle CRLF cleanly by tracking logical line numbers.
            let _ = idx;
            let s = raw.trim();
            if s.is_empty() || s.starts_with('#') {
                if !raw.is_empty() {
                    last_line += 1;
                }
                continue;
            }
            let line = last_line;
            last_line += 1;
            let b0 = s.as_bytes()[0];
            if b0.is_ascii_digit() || matches!(b0, b'-' | b'+' | b'.') {
                parse_data_row(s, line, size, expected_rows, &mut data)?;
                continue;
            }
            let mut parts = s.splitn(2, char::is_whitespace);
            let key = parts.next().unwrap_or("");
            let rest = parts.next().unwrap_or("").trim();
            let is_size = key == "LUT_1D_SIZE" || key == "LUT_3D_SIZE";
            let is_domain = key == "DOMAIN_MIN" || key == "DOMAIN_MAX";
            if key == "TITLE" || is_size || is_domain {
                if !data.is_empty() {
                    return Err(CubeError {
                        line,
                        kind: CubeIssue::LateHeader,
                    });
                }
                let dup = CubeError {
                    line,
                    kind: CubeIssue::DuplicateHeader,
                };
                if key == "TITLE" {
                    if has_title {
                        return Err(dup);
                    }
                    title = parse_title(rest, line)?;
                    has_title = true;
                } else if is_size {
                    if size != 0 {
                        return Err(dup);
                    }
                    let val = rest.split('#').next().unwrap_or("").trim();
                    is_3d = key == "LUT_3D_SIZE";
                    let n = parse_size(val, is_3d, line)?;
                    size = n;
                    expected_rows = if is_3d { n * n * n } else { n };
                    data.reserve(expected_rows.min(source.len() / 6));
                } else {
                    domain_line = line;
                    let val = rest.split('#').next().unwrap_or("").trim();
                    if key == "DOMAIN_MIN" {
                        if has_min {
                            return Err(dup);
                        }
                        domain_min = parse_triple(val, line)?;
                        has_min = true;
                    } else {
                        if has_max {
                            return Err(dup);
                        }
                        domain_max = parse_triple(val, line)?;
                        has_max = true;
                    }
                }
                continue;
            }
            let is_special = key.eq_ignore_ascii_case("nan")
                || key.eq_ignore_ascii_case("inf")
                || key.eq_ignore_ascii_case("infinity");
            if b0.is_ascii_alphabetic() && !is_special {
                return Err(CubeError {
                    line,
                    kind: CubeIssue::UnknownHeader,
                });
            }
            parse_data_row(s, line, size, expected_rows, &mut data)?;
        }

        if size == 0 {
            return Err(CubeError {
                line: last_line.saturating_sub(1).max(1),
                kind: CubeIssue::MissingSize,
            });
        }
        if (0..3).any(|c| domain_min[c] >= domain_max[c]) {
            return Err(CubeError {
                line: domain_line,
                kind: CubeIssue::InvalidDomain,
            });
        }
        if data.len() != expected_rows {
            return Err(CubeError {
                line: last_line,
                kind: CubeIssue::TooFewRows,
            });
        }
        let span = (size - 1) as f64;
        Ok(Self {
            title,
            size,
            plane: size * size,
            is_3d,
            domain_min,
            domain_max,
            scale: [
                span / (domain_max[0] as f64 - domain_min[0] as f64),
                span / (domain_max[1] as f64 - domain_min[1] as f64),
                span / (domain_max[2] as f64 - domain_min[2] as f64),
            ],
            data,
        })
    }

    pub fn sample(&self, c: [f32; 3], mode: Interpolation) -> [f32; 3] {
        let n = self.size;
        let n_m2 = n - 2;
        let r = axis(c[0], self.domain_min[0], self.domain_max[0], self.scale[0], n_m2);
        let g = axis(c[1], self.domain_min[1], self.domain_max[1], self.scale[1], n_m2);
        let b = axis(c[2], self.domain_min[2], self.domain_max[2], self.scale[2], n_m2);
        if !self.is_3d {
            return [
                blend(self.data[r.0][0], self.data[r.0 + 1][0], r.1),
                blend(self.data[g.0][1], self.data[g.0 + 1][1], g.1),
                blend(self.data[b.0][2], self.data[b.0 + 1][2], b.1),
            ];
        }
        let plane = self.plane;
        let i = r.0 + n * g.0 + plane * b.0;
        let last = i + plane + n + 1;
        if mode == Interpolation::Trilinear {
            let rg0 = blend_rgb(
                blend_rgb(self.data[i], self.data[i + 1], r.1),
                blend_rgb(self.data[i + n], self.data[i + n + 1], r.1),
                g.1,
            );
            let rg1 = blend_rgb(
                blend_rgb(self.data[i + plane], self.data[i + plane + 1], r.1),
                blend_rgb(self.data[last - 1], self.data[last], r.1),
                g.1,
            );
            return blend_rgb(rg0, rg1, b.1);
        }
        if r.1 >= g.1 {
            if g.1 >= b.1 {
                tetra(&self.data, i, 1, 1 + n, last, r.1, g.1, b.1)
            } else if r.1 >= b.1 {
                tetra(&self.data, i, 1, 1 + plane, last, r.1, b.1, g.1)
            } else {
                tetra(&self.data, i, plane, plane + 1, last, b.1, r.1, g.1)
            }
        } else if r.1 >= b.1 {
            tetra(&self.data, i, n, n + 1, last, g.1, r.1, b.1)
        } else if g.1 >= b.1 {
            tetra(&self.data, i, n, n + plane, last, g.1, b.1, r.1)
        } else {
            tetra(&self.data, i, plane, plane + n, last, b.1, g.1, r.1)
        }
    }
}

fn parse_size(token: &str, is_3d: bool, line: usize) -> Result<usize, CubeError> {
    let err = CubeError {
        line,
        kind: CubeIssue::InvalidSize,
    };
    let n: usize = token.parse().map_err(|_| err)?;
    if n < 2 || n > 65536 || (is_3d && n > 256) {
        return Err(err);
    }
    Ok(n)
}

fn parse_num(token: &str, line: usize) -> Result<f32, CubeError> {
    let n: f64 = token.parse().map_err(|_| CubeError {
        line,
        kind: CubeIssue::InvalidNumber,
    })?;
    let x = n as f32;
    if !x.is_finite() {
        return Err(CubeError {
            line,
            kind: CubeIssue::InvalidNumber,
        });
    }
    Ok(x)
}

fn parse_triple(s: &str, line: usize) -> Result<[f32; 3], CubeError> {
    let mut parts = s.split_whitespace();
    let (Some(a), Some(b), Some(c), None) = (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(CubeError {
            line,
            kind: CubeIssue::ColumnCount,
        });
    };
    Ok([parse_num(a, line)?, parse_num(b, line)?, parse_num(c, line)?])
}

fn parse_title(s: &str, line: usize) -> Result<String, CubeError> {
    let err = CubeError {
        line,
        kind: CubeIssue::InvalidTitle,
    };
    let rest = s.strip_prefix('"').ok_or(err)?;
    let end = rest.find('"').ok_or(err)?;
    let title = &rest[..end];
    if title.contains('\0') {
        return Err(err);
    }
    let after = rest[end + 1..].trim();
    if !after.is_empty() && !after.starts_with('#') {
        return Err(err);
    }
    Ok(title.to_owned())
}

fn parse_data_row(
    s: &str,
    line: usize,
    size: usize,
    expected_rows: usize,
    data: &mut Vec<[f32; 3]>,
) -> Result<(), CubeError> {
    if size == 0 {
        return Err(CubeError {
            line,
            kind: CubeIssue::MissingSize,
        });
    }
    if data.len() >= expected_rows {
        return Err(CubeError {
            line,
            kind: CubeIssue::TooManyRows,
        });
    }
    let clean = s.split('#').next().unwrap_or("").trim();
    data.push(parse_triple(clean, line)?);
    Ok(())
}

#[inline]
fn axis(x: f32, lo: f32, hi: f32, scale: f64, n_m2: usize) -> (usize, f64) {
    if !(x > lo) {
        return (0, 0.0);
    }
    if x >= hi {
        return (n_m2, 1.0);
    }
    let p = (x as f64 - lo as f64) * scale;
    let i = (p as usize).min(n_m2);
    let t = (p - i as f64).clamp(0.0, 1.0);
    (i, t)
}

#[inline]
fn blend(a: f32, b: f32, t: f64) -> f32 {
    ((1.0 - t) * a as f64 + t * b as f64) as f32
}

#[inline]
fn blend_rgb(a: [f32; 3], b: [f32; 3], t: f64) -> [f32; 3] {
    [blend(a[0], b[0], t), blend(a[1], b[1], t), blend(a[2], b[2], t)]
}

#[inline]
fn tetra(
    data: &[[f32; 3]],
    i: usize,
    j: usize,
    k: usize,
    last: usize,
    hi: f64,
    mid: f64,
    lo: f64,
) -> [f32; 3] {
    let a = data[i];
    let b = data[i + j];
    let c = data[i + k];
    let d = data[last];
    let u = 1.0 - hi;
    let v = hi - mid;
    let w = mid - lo;
    [
        (u * a[0] as f64 + v * b[0] as f64 + w * c[0] as f64 + lo * d[0] as f64) as f32,
        (u * a[1] as f64 + v * b[1] as f64 + w * c[1] as f64 + lo * d[1] as f64) as f32,
        (u * a[2] as f64 + v * b[2] as f64 + w * c[2] as f64 + lo * d[2] as f64) as f32,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_1d_and_3d_cubes_and_rejects_malformed_inputs() {
        let one = CubeLut::parse(
            "# comment\nTITLE \"Film #2\" # note\nDOMAIN_MIN -1 0 -2\nLUT_1D_SIZE 3\nDOMAIN_MAX 1 4 2\n-1 0 2\n0 2 0\n1 4 -2",
        )
        .unwrap();
        assert_eq!(one.title(), "Film #2");
        assert!(!one.is_3d());
        assert_eq!(one.sample([-0.5, 3.0, 1.5], Interpolation::Trilinear), [-0.5, 3.0, -1.5]);

        let tri = CubeLut::parse(
            "LUT_3D_SIZE 2\n0 0 0\n0 0 0\n0 0 0\n1 0 0\n0 0 0\n0 0 1\n0 1 0\n1 1 1",
        )
        .unwrap();
        let tri_lin = tri.sample([0.2, 0.5, 0.8], Interpolation::Trilinear);
        let tri_expected = [0.1f32, 0.4, 0.16];
        for c in 0..3 {
            assert!(
                (tri_lin[c] - tri_expected[c]).abs() < 1e-6,
                "tri_lin={tri_lin:?} expected={tri_expected:?}"
            );
        }
        let tri_tet = tri.sample([0.2, 0.5, 0.8], Interpolation::Tetrahedral);
        let tet_expected = [0.2f32, 0.5, 0.2];
        for c in 0..3 {
            assert!(
                (tri_tet[c] - tet_expected[c]).abs() < 1e-6,
                "tri_tet={tri_tet:?} expected={tet_expected:?}"
            );
        }

        for bad in [
            "",
            "LUT_3D_SIZE 257",
            "LUT_1D_SIZE 1",
            "LUT_1D_SIZE 2\n0 0 0",
            "LUT_1D_SIZE 2\nNaN 0 0\n1 1 1",
            "LUT_3D_SIZE 2\nDOMAIN_MIN 1 0 0\nDOMAIN_MAX 0 1 1",
            "TITLE \"open\nLUT_1D_SIZE 2\n0 0 0\n1 1 1",
        ] {
            assert!(CubeLut::parse(bad).is_err(), "expected error for: {bad}");
        }
    }
}
