//! OBJ geometry, vertex tints and split corner normals. The reader deliberately
//! ignores mtllib and image references rather than opening neighboring files.
use super::*;

#[inline]
fn parse_i64_fast(token: &[u8]) -> Result<i64> {
    let (negative, digits) = match token {
        [b'-', rest @ ..] => (true, rest),
        [b'+', rest @ ..] => (false, rest),
        _ => (false, token),
    };
    if digits.is_empty() {
        return Err(BAD.into());
    }
    if digits.len() > 18 {
        return std::str::from_utf8(token)
            .map_err(|_| BAD)?
            .parse()
            .map_err(|_| BAD.into());
    }
    let mut value = 0i64;
    for &byte in digits {
        let digit = byte.wrapping_sub(b'0');
        if digit > 9 {
            return Err(BAD.into());
        }
        value = value * 10 + digit as i64;
    }
    Ok(if negative { -value } else { value })
}

#[inline]
fn index(value: &[u8], len: usize) -> Result<usize> {
    let number = parse_i64_fast(value)?;
    let idx = if number < 0 {
        len as i64 + number
    } else {
        number - 1
    };
    if idx < 0 || idx >= len as i64 {
        return Err(BAD.into());
    }
    Ok(idx as usize)
}
#[inline]
fn parse_f32_fast(token: &[u8]) -> Result<f32> {
    if let Some(value) = decimal(token) {
        return Ok(value as f32);
    }
    std::str::from_utf8(token)
        .map_err(|_| BAD)?
        .parse::<f32>()
        .ok()
        .filter(|n| n.is_finite())
        .ok_or_else(|| BAD.into())
}

// Read the common three-field records in one pass, without scanning each
// byte separately for newlines, comments, whitespace and then digits. Only
// consume a complete, short, newline-terminated record. All other syntax
// goes through the general reader, including colors and split normals.
#[inline]
fn plain_vertex(input: &[u8]) -> Option<(Point, &[u8])> {
    let (x, rest) = decimal_prefix(input)?;
    let (y, rest) = decimal_prefix(rest.strip_prefix(b" ")?)?;
    let (z, rest) = decimal_prefix(rest.strip_prefix(b" ")?)?;
    Some(([x as f32, y as f32, z as f32], rest.strip_prefix(b"\n")?))
}

#[inline]
fn plain_triangle<'a>(mut input: &'a [u8], original: &[u32]) -> Option<([u32; 3], &'a [u8])> {
    let mut face = [0; 3];
    for (id, separator) in face.iter_mut().zip(*b"  \n") {
        let mut number = 0usize;
        let mut len = 0;
        // VERTICES fits in seven digits.
        for &byte in input.iter().take(7) {
            let digit = byte.wrapping_sub(b'0');
            if digit > 9 {
                break;
            }
            number = number * 10 + digit as usize;
            len += 1;
        }
        if input.get(len) != Some(&separator) {
            return None;
        }
        *id = *original.get(number.checked_sub(1)?)?;
        input = &input[len + 1..];
    }
    Some((face, input))
}

pub(super) fn parse(mut bytes: &[u8]) -> Result<Mesh> {
    if !bytes.is_ascii() {
        std::str::from_utf8(bytes).map_err(|_| BAD)?;
        while let Some(rest) = bytes.strip_prefix(b"\xef\xbb\xbf") {
            bytes = rest;
        }
    }
    let est_v = (bytes.len() / 32).min(VERTICES);
    let est_f = (bytes.len() / 32).min(FACES);
    let est_n = (bytes.len() / 64).min(VERTICES);
    let mut model = Mesh {
        surface: Default::default(),
        p: Vec::with_capacity(est_v),
        n: Vec::with_capacity(est_v),
        c: Vec::with_capacity(est_v),
        t: Vec::with_capacity(est_f),
    };
    let mut normals = Vec::with_capacity(est_n);
    let mut ids = Vec::with_capacity(16);
    let mut original = Vec::with_capacity(est_v);
    let mut corners = HashMap::<u64, u32, BuildFxHasher>::default();
    while !bytes.is_empty() {
        if let Some(input) = bytes.strip_prefix(b"v ") {
            if let Some((point, rest)) = plain_vertex(input) {
                original.push(model.point(point, EMPTY, WHITE)?);
                bytes = rest;
                continue;
            }
        } else if let Some(input) = bytes.strip_prefix(b"f ") {
            if let Some(([a, b, c], rest)) = plain_triangle(input, &original) {
                model.tri(a, b, c)?;
                bytes = rest;
                continue;
            }
        }
        let line = if let Some(end) = bytes.iter().position(|&b| b == b'\n') {
            let line = &bytes[..end];
            bytes = &bytes[end + 1..];
            line.strip_suffix(b"\r").unwrap_or(line)
        } else {
            std::mem::take(&mut bytes)
        };
        if line.len() > 1024 * 1024 {
            return Err(BAD.into());
        }
        let line = line.split(|&b| b == b'#').next().unwrap();
        let mut words = line
            .split(u8::is_ascii_whitespace)
            .filter(|s| !s.is_empty());
        match words.next() {
            Some(b"v") => {
                let mut rest = [0f32; 8];
                let mut count = 0;
                for word in words.take(8) {
                    rest[count] = parse_f32_fast(word)?;
                    count += 1;
                }
                if count < 3 {
                    return Err(BAD.into());
                }
                let color = if count >= 6 {
                    let c = [rest[3], rest[4], rest[5]];
                    let mul = if c.iter().any(|n| *n > 1.) {
                        1. / 255.
                    } else {
                        1.
                    };
                    c.map(|s| srgb(s * mul))
                } else {
                    WHITE
                };
                original.push(model.point([rest[0], rest[1], rest[2]], EMPTY, color)?);
            }
            Some(b"vn") => {
                let mut value = || parse_f32_fast(words.next().ok_or(BAD)?);
                if normals.len() >= VERTICES {
                    return Err(LARGE.into());
                }
                normals.push([value()?, value()?, value()?]);
            }
            Some(b"f") => {
                ids.clear();
                for corner in words {
                    if ids.len() >= 4096 {
                        return Err(BAD.into());
                    }
                    let mut pair = corner.split(|&b| b == b'/');
                    let raw = index(pair.next().ok_or(BAD)?, original.len())?;
                    let id = original[raw] as usize;
                    let _uv = pair.next();
                    let n = pair.next().filter(|s| !s.is_empty());
                    if pair.next().is_some() {
                        return Err(BAD.into());
                    }
                    let pt = if let Some(n) = n {
                        let normal = index(n, normals.len())?;
                        let key = ((id as u64) << 32) | normal as u64;
                        if let Some(&cached) = corners.get(&key) {
                            cached
                        } else {
                            if corners.len() >= VERTICES {
                                return Err(LARGE.into());
                            }
                            let value = normals[normal];
                            let mapped = if model.n[id] == EMPTY || model.n[id] == value {
                                model.n[id] = value;
                                id as u32
                            } else {
                                model.point(model.p[id], value, model.c[id])?
                            };
                            corners.insert(key, mapped);
                            mapped
                        }
                    } else {
                        id as u32
                    };
                    ids.push(pt);
                }
                model.polygon(&ids)?;
            }
            _ => (),
        }
    }
    Ok(model)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_match_standard_parser() {
        for text in [
            "+2",
            "-0.000",
            "0.123456789",
            "123456789",
            "1.1234567890",
            ".5",
            "1.",
            "-4e-3",
        ] {
            assert_eq!(
                parse_f32_fast(text.as_bytes()).unwrap().to_bits(),
                text.parse::<f32>().unwrap().to_bits()
            );
        }
        for text in ["", "+", "-", "1.2.3", "1e999", "NaN", "-inf"] {
            assert!(parse_f32_fast(text.as_bytes()).is_err());
        }
        for text in [
            "",
            "+",
            "-0",
            "-42",
            "+123",
            "12a",
            "9223372036854775807",
            "-9223372036854775808",
            "9223372036854775808",
            "-9223372036854775809",
        ] {
            assert_eq!(
                parse_i64_fast(text.as_bytes()).ok(),
                text.parse::<i64>().ok()
            );
        }
    }

    #[test]
    fn plain_records_match_general_reader_and_fall_back_for_extra_fields() {
        let input = "v -0.5 0 0\nv +1.0 0 0\nv 0 1 0\nv 1 1 1 1 0 0\nf 1 2 3\nf 1 2 3 4\n";
        let general = input.replace(' ', "\t");
        let mesh = parse(input.as_bytes()).unwrap();
        assert_eq!(mesh.pack(), parse(general.as_bytes()).unwrap().pack());
        assert_eq!(mesh.t.len(), 3);
        assert_eq!(mesh.c[3], [1., 0., 0.]);
        assert!(parse(b"v 0 0 0\nf 1 1 2\n").is_err());
        assert!(parse(b"v 100000001 0 0\nv 200000000 0 0\n").is_err());
    }

    #[test]
    fn checks_full_line_and_utf8_even_in_comments() {
        assert!(parse(b"#\xff").is_err());
        let mut comment = vec![b'#'; 1024 * 1024];
        assert!(parse(&comment).is_ok());
        comment.push(b' ');
        assert!(parse(&comment).is_err());
        let mesh = parse(b"\xef\xbb\xbfv\t0 0 0#ok\r\nv 1 0 0\nv 0 1 0\nf -3 +2 3").unwrap();
        assert_eq!(mesh.t, [[0, 1, 2]]);
    }
}
