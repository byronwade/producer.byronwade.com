//! Bounded Stanford PLY reader, including the image-to-depth grid written by
//! Studio. Extra attributes are consumed according to the header.
use super::*;

const SRGB_U8_LUT: [f32; 256] = [
    f32::from_bits(0x00000000), f32::from_bits(0x399f22b4), f32::from_bits(0x3a1f22b4), f32::from_bits(0x3a6eb40e),
    f32::from_bits(0x3a9f22b4), f32::from_bits(0x3ac6eb61), f32::from_bits(0x3aeeb40e), f32::from_bits(0x3b0b3e5d),
    f32::from_bits(0x3b1f22b4), f32::from_bits(0x3b33070b), f32::from_bits(0x3b46eb61), f32::from_bits(0x3b5b518e),
    f32::from_bits(0x3b70f18f), f32::from_bits(0x3b83e1c6), f32::from_bits(0x3b8fe616), f32::from_bits(0x3b9c87fd),
    f32::from_bits(0x3ba9c9b6), f32::from_bits(0x3bb7ad6f), f32::from_bits(0x3bc6354a), f32::from_bits(0x3bd56360),
    f32::from_bits(0x3be539c0), f32::from_bits(0x3bf5ba70), f32::from_bits(0x3c0373b6), f32::from_bits(0x3c0c6152),
    f32::from_bits(0x3c15a704), f32::from_bits(0x3c1f45bd), f32::from_bits(0x3c293e6b), f32::from_bits(0x3c3391f7),
    f32::from_bits(0x3c3e4149), f32::from_bits(0x3c494d44), f32::from_bits(0x3c54b6c8), f32::from_bits(0x3c607eb3),
    f32::from_bits(0x3c6ca5de), f32::from_bits(0x3c792d21), f32::from_bits(0x3c830aa8), f32::from_bits(0x3c89af9f),
    f32::from_bits(0x3c9085dc), f32::from_bits(0x3c978dc5), f32::from_bits(0x3c9ec7c1), f32::from_bits(0x3ca63433),
    f32::from_bits(0x3cadd37d), f32::from_bits(0x3cb5a601), f32::from_bits(0x3cbdac20), f32::from_bits(0x3cc5e639),
    f32::from_bits(0x3cce54ab), f32::from_bits(0x3cd6f7d4), f32::from_bits(0x3cdfd00f), f32::from_bits(0x3ce8ddb9),
    f32::from_bits(0x3cf2212c), f32::from_bits(0x3cfb9ac2), f32::from_bits(0x3d02a56a), f32::from_bits(0x3d0798dd),
    f32::from_bits(0x3d0ca7e5), f32::from_bits(0x3d11d2af), f32::from_bits(0x3d171964), f32::from_bits(0x3d1c7c2f),
    f32::from_bits(0x3d21fb3b), f32::from_bits(0x3d2796b1), f32::from_bits(0x3d2d4eba), f32::from_bits(0x3d332380),
    f32::from_bits(0x3d39152b), f32::from_bits(0x3d3f23e3), f32::from_bits(0x3d454fd1), f32::from_bits(0x3d4b991c),
    f32::from_bits(0x3d51ffef), f32::from_bits(0x3d58846a), f32::from_bits(0x3d5f26b8), f32::from_bits(0x3d65e6ff),
    f32::from_bits(0x3d6cc566), f32::from_bits(0x3d73c211), f32::from_bits(0x3d7add27), f32::from_bits(0x3d810b67),
    f32::from_bits(0x3d84b795), f32::from_bits(0x3d88732f), f32::from_bits(0x3d8c3e4a), f32::from_bits(0x3d9018f6),
    f32::from_bits(0x3d940345), f32::from_bits(0x3d97fd4a), f32::from_bits(0x3d9c0716), f32::from_bits(0x3da020bc),
    f32::from_bits(0x3da44a4c), f32::from_bits(0x3da883d8), f32::from_bits(0x3daccd71), f32::from_bits(0x3db12729),
    f32::from_bits(0x3db59111), f32::from_bits(0x3dba0b3a), f32::from_bits(0x3dbe95b4), f32::from_bits(0x3dc33091),
    f32::from_bits(0x3dc7dbe2), f32::from_bits(0x3dcc97b6), f32::from_bits(0x3dd1641f), f32::from_bits(0x3dd6412d),
    f32::from_bits(0x3ddb2eef), f32::from_bits(0x3de02d78), f32::from_bits(0x3de53cd6), f32::from_bits(0x3dea5d1a),
    f32::from_bits(0x3def8e53), f32::from_bits(0x3df4d092), f32::from_bits(0x3dfa23e6), f32::from_bits(0x3dff8860),
    f32::from_bits(0x3e027f07), f32::from_bits(0x3e054280), f32::from_bits(0x3e080ea3), f32::from_bits(0x3e0ae378),
    f32::from_bits(0x3e0dc105), f32::from_bits(0x3e10a754), f32::from_bits(0x3e13966b), f32::from_bits(0x3e168e52),
    f32::from_bits(0x3e198f10), f32::from_bits(0x3e1c98ad), f32::from_bits(0x3e1fab31), f32::from_bits(0x3e22c6a2),
    f32::from_bits(0x3e25eb08), f32::from_bits(0x3e29186b), f32::from_bits(0x3e2c4ed0), f32::from_bits(0x3e2f8e41),
    f32::from_bits(0x3e32d6c4), f32::from_bits(0x3e362861), f32::from_bits(0x3e39831e), f32::from_bits(0x3e3ce703),
    f32::from_bits(0x3e405416), f32::from_bits(0x3e43ca5f), f32::from_bits(0x3e4749e5), f32::from_bits(0x3e4ad2ae),
    f32::from_bits(0x3e4e64c3), f32::from_bits(0x3e520028), f32::from_bits(0x3e55a4e7), f32::from_bits(0x3e595304),
    f32::from_bits(0x3e5d0a8c), f32::from_bits(0x3e60cb7d), f32::from_bits(0x3e6495e2), f32::from_bits(0x3e6869c1),
    f32::from_bits(0x3e6c4722), f32::from_bits(0x3e702e0a), f32::from_bits(0x3e741e82), f32::from_bits(0x3e78188e),
    f32::from_bits(0x3e7c1c37), f32::from_bits(0x3e8014c1), f32::from_bits(0x3e82203b), f32::from_bits(0x3e84308d),
    f32::from_bits(0x3e8645ba), f32::from_bits(0x3e885fc5), f32::from_bits(0x3e8a7eb2), f32::from_bits(0x3e8ca283),
    f32::from_bits(0x3e8ecb3c), f32::from_bits(0x3e90f8e1), f32::from_bits(0x3e932b74), f32::from_bits(0x3e9562f8),
    f32::from_bits(0x3e979f71), f32::from_bits(0x3e99e0e2), f32::from_bits(0x3e9c274e), f32::from_bits(0x3e9e72b8),
    f32::from_bits(0x3ea0c323), f32::from_bits(0x3ea31892), f32::from_bits(0x3ea57309), f32::from_bits(0x3ea7d28a),
    f32::from_bits(0x3eaa3719), f32::from_bits(0x3eaca0b8), f32::from_bits(0x3eaf0f6a), f32::from_bits(0x3eb18334),
    f32::from_bits(0x3eb3fc17), f32::from_bits(0x3eb67a17), f32::from_bits(0x3eb8fd36), f32::from_bits(0x3ebb8578),
    f32::from_bits(0x3ebe12e0), f32::from_bits(0x3ec0a570), f32::from_bits(0x3ec33d2c), f32::from_bits(0x3ec5da16),
    f32::from_bits(0x3ec87c32), f32::from_bits(0x3ecb2383), f32::from_bits(0x3ecdd00a), f32::from_bits(0x3ed081cc),
    f32::from_bits(0x3ed338cb), f32::from_bits(0x3ed5f50b), f32::from_bits(0x3ed8b68d), f32::from_bits(0x3edb7d55),
    f32::from_bits(0x3ede4965), f32::from_bits(0x3ee11ac1), f32::from_bits(0x3ee3f16c), f32::from_bits(0x3ee6cd67),
    f32::from_bits(0x3ee9aeb7), f32::from_bits(0x3eec955e), f32::from_bits(0x3eef815e), f32::from_bits(0x3ef272bb),
    f32::from_bits(0x3ef56977), f32::from_bits(0x3ef86595), f32::from_bits(0x3efb6718), f32::from_bits(0x3efe6e03),
    f32::from_bits(0x3f00bd2c), f32::from_bits(0x3f02460d), f32::from_bits(0x3f03d1a6), f32::from_bits(0x3f055ff9),
    f32::from_bits(0x3f06f106), f32::from_bits(0x3f0884cf), f32::from_bits(0x3f0a1b55), f32::from_bits(0x3f0bb49b),
    f32::from_bits(0x3f0d50a0), f32::from_bits(0x3f0eef67), f32::from_bits(0x3f1090f0), f32::from_bits(0x3f12353e),
    f32::from_bits(0x3f13dc51), f32::from_bits(0x3f15862b), f32::from_bits(0x3f1732cd), f32::from_bits(0x3f18e239),
    f32::from_bits(0x3f1a946f), f32::from_bits(0x3f1c4972), f32::from_bits(0x3f1e0141), f32::from_bits(0x3f1fbbe0),
    f32::from_bits(0x3f21794e), f32::from_bits(0x3f23398e), f32::from_bits(0x3f24fca0), f32::from_bits(0x3f26c287),
    f32::from_bits(0x3f288b42), f32::from_bits(0x3f2a56d4), f32::from_bits(0x3f2c253e), f32::from_bits(0x3f2df680),
    f32::from_bits(0x3f2fca9e), f32::from_bits(0x3f31a196), f32::from_bits(0x3f337b6c), f32::from_bits(0x3f35581f),
    f32::from_bits(0x3f3737b2), f32::from_bits(0x3f391a26), f32::from_bits(0x3f3aff7b), f32::from_bits(0x3f3ce7b4),
    f32::from_bits(0x3f3ed2d1), f32::from_bits(0x3f40c0d4), f32::from_bits(0x3f42b1be), f32::from_bits(0x3f44a590),
    f32::from_bits(0x3f469c4b), f32::from_bits(0x3f4895f1), f32::from_bits(0x3f4a9282), f32::from_bits(0x3f4c9201),
    f32::from_bits(0x3f4e946e), f32::from_bits(0x3f5099cb), f32::from_bits(0x3f52a218), f32::from_bits(0x3f54ad58),
    f32::from_bits(0x3f56bb8a), f32::from_bits(0x3f58ccb1), f32::from_bits(0x3f5ae0ce), f32::from_bits(0x3f5cf7e1),
    f32::from_bits(0x3f5f11ec), f32::from_bits(0x3f612eef), f32::from_bits(0x3f634ef0), f32::from_bits(0x3f6571e8),
    f32::from_bits(0x3f6797e2), f32::from_bits(0x3f69c0d5), f32::from_bits(0x3f6beccc), f32::from_bits(0x3f6e1bbf),
    f32::from_bits(0x3f704db7), f32::from_bits(0x3f7282ae), f32::from_bits(0x3f74baae), f32::from_bits(0x3f76f5ae),
    f32::from_bits(0x3f7933b8), f32::from_bits(0x3f7b74c6), f32::from_bits(0x3f7db8e0), f32::from_bits(0x3f800000),
];

enum Body<'a> {
    Text(std::str::SplitWhitespace<'a>),
    Bytes(&'a [u8], bool),
}
#[derive(Clone, Copy)]
enum Scalar {
    U8,
    I8,
    U16,
    I16,
    U32,
    I32,
    F32,
    F64,
}
use Scalar::*;
impl Scalar {
    fn parse(s: &str) -> Result<Self> {
        Ok(match s {
            "uchar" | "uint8" => U8,
            "char" | "int8" => I8,
            "ushort" | "uint16" => U16,
            "short" | "int16" => I16,
            "uint" | "uint32" => U32,
            "int" | "int32" => I32,
            "float" | "float32" => F32,
            "double" | "float64" => F64,
            _ => return Err(BAD.into()),
        })
    }
    fn color(self, f: f64) -> f32 {
        if matches!(self, U8) && (0.0..=255.0).contains(&f) {
            let idx = f as usize;
            if idx as f64 == f {
                return SRGB_U8_LUT[idx];
            }
        }
        let scale = match self {
            U8 => 255.,
            U16 => 65535.,
            _ if f > 1. => 255.,
            _ => 1.,
        };
        srgb((f / scale) as f32)
    }
}
fn next<const N: usize>(buf: &mut &[u8], be: bool) -> Result<[u8; N]> {
    let mut chunk: [u8; N] = buf.get(..N).ok_or(BAD)?.try_into().map_err(|_| BAD)?;
    *buf = &buf[N..];
    if be {
        chunk.reverse();
    }
    Ok(chunk)
}
impl Body<'_> {
    fn color(&mut self, s: Scalar) -> Result<f32> {
        if let (Self::Bytes(bytes, _), U8) = (&mut *self, s) {
            let b = *bytes.first().ok_or(BAD)?;
            *bytes = &bytes[1..];
            return Ok(SRGB_U8_LUT[b as usize]);
        }
        Ok(s.color(self.number(s)?))
    }
    fn number(&mut self, s: Scalar) -> Result<f64> {
        let n: f64 = match self {
            Self::Text(tokens) => {
                let token = tokens.next().ok_or(BAD)?;
                match decimal(token.as_bytes()) {
                    Some(n) => n,
                    None => token.parse().map_err(|_| BAD)?,
                }
            }
            Self::Bytes(bytes, big) => match s {
                U8 => u8::from_le_bytes(next(bytes, *big)?) as f64,
                I8 => i8::from_le_bytes(next(bytes, *big)?) as f64,
                U16 => u16::from_le_bytes(next(bytes, *big)?) as f64,
                I16 => i16::from_le_bytes(next(bytes, *big)?) as f64,
                U32 => u32::from_le_bytes(next(bytes, *big)?) as f64,
                I32 => i32::from_le_bytes(next(bytes, *big)?) as f64,
                F32 => f32::from_le_bytes(next(bytes, *big)?) as f64,
                F64 => f64::from_le_bytes(next(bytes, *big)?),
            },
        };
        if !n.is_finite() {
            return Err(BAD.into());
        }
        Ok(n)
    }
    fn count(&mut self, s: Scalar, max: u32) -> Result<u32> {
        match self {
            Self::Text(tokens) => {
                let tok = tokens.next().ok_or(BAD)?;
                if tok.len() <= 9 && !tok.is_empty() {
                    let value = tok.bytes().try_fold(0u32, |v, b| {
                        let digit = b.wrapping_sub(b'0');
                        (digit <= 9).then_some(v * 10 + digit as u32)
                    });
                    if let Some(v) = value {
                        return (v <= max).then_some(v).ok_or_else(|| BAD.into());
                    }
                }
                let f: f64 = tok.parse().map_err(|_| BAD)?;
                if !f.is_finite() || f < 0. || f > max as f64 {
                    return Err(BAD.into());
                }
                let v = f as u32;
                (v as f64 == f).then_some(v).ok_or(BAD.into())
            }
            Self::Bytes(bytes, big) => {
                let v = match s {
                    U8 => u8::from_le_bytes(next(bytes, *big)?) as u32,
                    I8 => u32::try_from(i8::from_le_bytes(next(bytes, *big)?)).map_err(|_| BAD)?,
                    U16 => u16::from_le_bytes(next(bytes, *big)?) as u32,
                    I16 => u32::try_from(i16::from_le_bytes(next(bytes, *big)?)).map_err(|_| BAD)?,
                    U32 => u32::from_le_bytes(next(bytes, *big)?),
                    I32 => u32::try_from(i32::from_le_bytes(next(bytes, *big)?)).map_err(|_| BAD)?,
                    F32 => {
                        let f = f32::from_le_bytes(next(bytes, *big)?) as f64;
                        if !f.is_finite() || f < 0. || f > max as f64 {
                            return Err(BAD.into());
                        }
                        let u = f as u32;
                        if u as f64 != f {
                            return Err(BAD.into());
                        }
                        u
                    }
                    F64 => {
                        let f = f64::from_le_bytes(next(bytes, *big)?);
                        if !f.is_finite() || f < 0. || f > max as f64 {
                            return Err(BAD.into());
                        }
                        let u = f as u32;
                        if u as f64 != f {
                            return Err(BAD.into());
                        }
                        u
                    }
                };
                if v > max {
                    return Err(BAD.into());
                }
                Ok(v)
            }
        }
    }
}

#[derive(Clone, Copy)]
enum Prop {
    Pos(usize, Scalar),
    Normal(usize, Scalar),
    Color(usize, Scalar),
    Skip(Scalar),
    FaceIndices(Scalar, Scalar),
    SkipList(Scalar, Scalar),
}

struct Element<'a> {
    kind: &'a str,
    n: usize,
    attrs: Vec<(&'a str, Scalar, Option<Scalar>)>,
}
pub(super) fn parse(bytes: &[u8]) -> Result<Mesh> {
    let mut header = Vec::new();
    let mut start = 0;
    for line in bytes[..bytes.len().min(64 * 1024)].split_inclusive(|&b| b == 10) {
        let s = std::str::from_utf8(line).map_err(|_| BAD)?.trim();
        start += line.len();
        if s == "end_header" {
            break;
        }
        header.push(s);
    }
    let Some(prefix) = bytes.get(..start) else {
        return Err(BAD.into());
    };
    if header.first() != Some(&"ply")
        || !(prefix.ends_with(b"end_header\n") || prefix.ends_with(b"end_header\r\n"))
    {
        return Err(BAD.into());
    }
    let mut elements: Vec<Element<'_>> = Vec::new();
    let mut format = None;
    let mut vertex = false;
    for line in header.iter().skip(1) {
        let tokens: Vec<_> = line.split_whitespace().collect();
        match tokens.as_slice() {
            [] | ["comment", ..] | ["obj_info", ..] => (),
            ["format", value, "1.0"] if format.is_none() => format = Some(*value),
            ["element", kind, count] => {
                let n = count.parse::<usize>().map_err(|_| BAD)?;
                if elements.len() >= 32 || n > FACES {
                    return Err(LARGE.into());
                }
                if *kind == "vertex" {
                    if n > VERTICES {
                        return Err(LARGE.into());
                    }
                    if vertex {
                        return Err(BAD.into());
                    }
                    vertex = true;
                }
                elements.push(Element {
                    kind,
                    n,
                    attrs: Vec::new(),
                });
            }
            ["property", ..] => {
                let props = &mut elements.last_mut().ok_or(BAD)?.attrs;
                if props.len() >= 128 {
                    return Err(BAD.into());
                }
                props.push(match tokens.as_slice() {
                    ["property", "list", len, s, name] => {
                        (*name, Scalar::parse(s)?, Some(Scalar::parse(len)?))
                    }
                    ["property", s, name] => (*name, Scalar::parse(s)?, None),
                    _ => return Err(BAD.into()),
                });
            }
            _ => return Err(BAD.into()),
        }
    }
    let data = &bytes[start..];
    let mut src = match format {
        Some("ascii") => Body::Text(
            std::str::from_utf8(data)
                .map_err(|_| BAD)?
                .split_whitespace(),
        ),
        Some("binary_little_endian") => Body::Bytes(data, false),
        Some("binary_big_endian") => Body::Bytes(data, true),
        _ => return Err(BAD.into()),
    };
    let mut result = Mesh::default();
    let mut ids = Vec::with_capacity(16);
    for block in elements {
        if block.attrs.is_empty() {
            return Err(BAD.into());
        }
        let is_vertex = block.kind == "vertex";
        let is_face = block.kind == "face";
        if is_vertex {
            let cap = block.n.min(data.len());
            result.p = Vec::with_capacity(cap);
            result.n = Vec::with_capacity(cap);
            result.c = Vec::with_capacity(cap);
        } else if is_face {
            let cap = block.n.min(data.len());
            if result.t.is_empty() {
                result.t = Vec::with_capacity(cap);
            } else {
                result.t.reserve(cap);
            }
        }
        let mut props = Vec::with_capacity(block.attrs.len());
        for &(name, t, len) in &block.attrs {
            props.push(if let Some(kind) = len {
                if is_face && matches!(name, "vertex_indices" | "vertex_index") {
                    Prop::FaceIndices(kind, t)
                } else {
                    Prop::SkipList(kind, t)
                }
            } else if is_vertex {
                match name {
                    "x" => Prop::Pos(0, t),
                    "y" => Prop::Pos(1, t),
                    "z" => Prop::Pos(2, t),
                    "nx" => Prop::Normal(0, t),
                    "ny" => Prop::Normal(1, t),
                    "nz" => Prop::Normal(2, t),
                    "r" | "red" | "diffuse_red" => Prop::Color(0, t),
                    "g" | "green" | "diffuse_green" => Prop::Color(1, t),
                    "b" | "blue" | "diffuse_blue" => Prop::Color(2, t),
                    _ => Prop::Skip(t),
                }
            } else {
                Prop::Skip(t)
            });
        }
        for _ in 0..block.n {
            let (mut p, mut normal, mut color) = ([f32::NAN; 3], EMPTY, WHITE);
            ids.clear();
            for &prop in &props {
                match prop {
                    Prop::Pos(axis, t) => p[axis] = src.number(t)? as f32,
                    Prop::Normal(axis, t) => normal[axis] = src.number(t)? as f32,
                    Prop::Color(axis, t) => color[axis] = src.color(t)?,
                    Prop::Skip(t) => {
                        src.number(t)?;
                    }
                    Prop::FaceIndices(kind, t) => {
                        let count = src.count(kind, 4096)? as usize;
                        ids.reserve(count);
                        for _ in 0..count {
                            ids.push(src.count(t, VERTICES as u32)?);
                        }
                    }
                    Prop::SkipList(kind, t) => {
                        let count = src.count(kind, 4096)?;
                        for _ in 0..count {
                            src.number(t)?;
                        }
                    }
                }
            }
            if is_vertex {
                result.point(p, normal, color)?;
            } else if is_face {
                result.polygon(&ids)?;
            }
        }
    }
    Ok(result)
}
