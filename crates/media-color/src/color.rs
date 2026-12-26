//! Color spaces and color difference. Pictures are treated as sRGB with a D65 white.
pub type Rgb = [f64; 3];

pub fn decode(v: f64) -> f64 {
    let a = v.abs();
    (if a <= 0.04045 { a / 12.92 } else { ((a + 0.055) / 1.055).powf(2.4) }).copysign(v)
}

pub fn encode(v: f64) -> f64 {
    let a = v.abs();
    (if a <= 0.0031308 { a * 12.92 } else { 1.055 * a.powf(1. / 2.4) - 0.055 }).copysign(v)
}

/// Brightness of an encoded color, with the weights the app's grade uses.
pub fn luma(c: Rgb) -> f64 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

pub fn clamp(c: Rgb) -> Rgb {
    c.map(|v| v.clamp(0., 1.))
}

/// Oklab, from encoded sRGB. Even steps here look about even.
pub fn oklab(c: Rgb) -> Rgb {
    let [r, g, b] = c.map(decode);
    let l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).cbrt();
    let m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).cbrt();
    let s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).cbrt();
    [
        0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s,
        1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s,
        0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s,
    ]
}

pub fn from_oklab(c: Rgb) -> Rgb {
    let l = (c[0] + 0.3963377774 * c[1] + 0.2158037573 * c[2]).powi(3);
    let m = (c[0] - 0.1055613458 * c[1] - 0.0638541728 * c[2]).powi(3);
    let s = (c[0] - 0.0894841775 * c[1] - 1.2914855480 * c[2]).powi(3);
    [
        4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
        -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
        -0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s,
    ]
    .map(encode)
}

/// CIE Lab with a D65 white, from encoded sRGB.
pub fn lab(c: Rgb) -> Rgb {
    let [r, g, b] = c.map(decode);
    let f = |v: f64| if v > 216. / 24389. { v.cbrt() } else { (24389. / 27. * v + 16.) / 116. };
    let x = f((0.4124564 * r + 0.3575761 * g + 0.1804375 * b) / 0.95047);
    let y = f(0.2126729 * r + 0.7151522 * g + 0.0721750 * b);
    let z = f((0.0193339 * r + 0.1191920 * g + 0.9503041 * b) / 1.08883);
    [116. * y - 16., 500. * (x - y), 200. * (y - z)]
}

/// CIEDE2000 between two Lab colors.
pub fn delta_e(p: Rgb, q: Rgb) -> f64 {
    use std::f64::consts::PI;
    let deg = PI / 180.;
    let half = |c: f64| (c.powi(7) / (c.powi(7) + 25f64.powi(7))).sqrt();
    let g = 0.5 * (1. - half((p[1].hypot(p[2]) + q[1].hypot(q[2])) / 2.));
    let (a1, a2) = (p[1] * (1. + g), q[1] * (1. + g));
    let (c1, c2) = (a1.hypot(p[2]), a2.hypot(q[2]));
    let hue = |b: f64, a: f64| if a == 0. && b == 0. { 0. } else { b.atan2(a).rem_euclid(2. * PI) };
    let (h1, h2) = (hue(p[2], a1), hue(q[2], a2));
    let gray = c1 * c2 == 0.;
    let mut turn = h2 - h1;
    if gray {
        turn = 0.;
    } else if turn > PI {
        turn -= 2. * PI;
    } else if turn < -PI {
        turn += 2. * PI;
    }
    let (dl, dc, dh) = (q[0] - p[0], c2 - c1, 2. * (c1 * c2).sqrt() * (turn / 2.).sin());
    let (l, c) = ((p[0] + q[0]) / 2., (c1 + c2) / 2.);
    let h = if gray {
        h1 + h2
    } else if (h1 - h2).abs() <= PI {
        (h1 + h2) / 2.
    } else if h1 + h2 < 2. * PI {
        (h1 + h2) / 2. + PI
    } else {
        (h1 + h2) / 2. - PI
    };
    let t = 1. - 0.17 * (h - 30. * deg).cos() + 0.24 * (2. * h).cos() + 0.32 * (3. * h + 6. * deg).cos()
        - 0.20 * (4. * h - 63. * deg).cos();
    let sl = 1. + 0.015 * (l - 50.).powi(2) / (20. + (l - 50.).powi(2)).sqrt();
    let (sc, sh) = (1. + 0.045 * c, 1. + 0.015 * c * t);
    let spin = 30. * deg * (-((h / deg - 275.) / 25.).powi(2)).exp();
    let rt = -(2. * spin).sin() * 2. * half(c);
    let (l, c, h) = (dl / sl, dc / sc, dh / sh);
    (l * l + c * c + h * h + rt * c * h).sqrt()
}

/// Mean difference between two lists of encoded colors.
pub fn mean_delta_e(pairs: impl Iterator<Item = (Rgb, Rgb)>) -> f64 {
    let (sum, n) = pairs.fold((0., 0.), |(s, n), (a, b)| (s + delta_e(lab(clamp(a)), lab(clamp(b))), n + 1.));
    sum / f64::max(n, 1.)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Published test pairs from Sharma, Wu and Dalal (2005), chosen for hue wrap and near grays.
    #[test]
    fn delta_e_agrees_with_published_pairs() {
        for (p, q, want) in [
            ([50., 2.6772, -79.7751], [50., 0., -82.7485], 2.0425),
            ([50., 3.1571, -77.2803], [50., 0., -82.7485], 2.8615),
            ([50., -1.3802, -84.2814], [50., 0., -82.7485], 1.0),
            ([50., 0., 0.], [50., -1., 2.], 2.3669),
            ([50., 2.49, -0.001], [50., -2.49, 0.0009], 7.1792),
            ([50., 2.49, -0.001], [50., -2.49, 0.0011], 7.2195),
            ([50., 2.5, 0.], [73., 25., -18.], 27.1492),
            ([50., 2.5, 0.], [50., 3.2592, 0.3350], 1.0),
            ([60.2574, -34.0099, 36.2677], [60.4626, -34.1751, 39.4387], 1.2644),
            ([22.7233, 20.0904, -46.6940], [23.0331, 14.9730, -42.5619], 2.0373),
            ([90.8027, -2.0831, 1.4410], [91.1528, -1.6435, 0.0447], 1.4441),
            ([2.0776, 0.0795, -1.1350], [0.9033, -0.0636, -0.5514], 0.9082),
        ] {
            assert!((delta_e(p, q) - want).abs() < 1e-4, "{p:?} {q:?}: {} not {want}", delta_e(p, q));
            assert!((delta_e(q, p) - want).abs() < 1e-4);
        }
    }

    #[test]
    fn spaces_round_trip() {
        for c in [[0.1, 0.5, 0.9], [1., 0., 0.], [0.02, 0.01, 0.03], [1., 1., 1.]] {
            let back = from_oklab(oklab(c));
            assert!(c.iter().zip(back).all(|(a, b)| (a - b).abs() < 1e-5), "{c:?} {back:?}");
        }
        assert!((lab([1., 1., 1.])[0] - 100.).abs() < 0.01 && lab([0.5, 0.5, 0.5])[1].abs() < 0.02);
    }
}
