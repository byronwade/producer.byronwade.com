//! Names that a person could take for one another.

/// What a letter looks like, as a plain small letter. Everything thin and upright becomes `l`.
fn looks(c: char) -> &'static str {
    // Full-width and mathematical letters are the plain ones in another style.
    let c = match c as u32 {
        n @ 0xff01..=0xff5e => char::from_u32(n - 0xfee0).unwrap_or(c),
        n @ 0x1d400..=0x1d6a3 => b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz"[(n - 0x1d400) as usize % 52] as char,
        _ => c,
    };
    match c.to_lowercase().next().unwrap_or(c) {
        'a' | 'à'..='å' | 'ā' | 'ă' | 'ą' | 'ɑ' | 'а' | 'α' | 'ά' => "a",
        'b' | 'в' | 'ь' | 'β' => "b",
        'c' | 'ç' | 'ć' | 'č' | 'с' | 'ϲ' => "c",
        'd' | 'ď' | 'đ' | 'ԁ' => "d",
        'e' | 'è'..='ë' | 'ē' | 'ė' | 'ę' | 'ě' | 'е' | 'ё' | 'є' | 'ε' | 'έ' => "e",
        'f' | 'ƒ' => "f",
        'g' | 'ğ' | 'ģ' | 'ɡ' => "g",
        'h' | 'һ' | 'н' | 'η' => "h",
        'i' | 'l' | '1' | '|' | 'ì'..='ï' | 'ī' | 'į' | 'ı' | 'ɩ' | 'ɪ' | 'ł' | 'ĺ' | 'ļ' | 'ľ' | 'і' | 'ї' | 'ӏ' | 'ι' | 'ί' | 'ǀ' => "l",
        'j' | 'ј' => "j",
        'k' | 'ķ' | 'к' | 'қ' | 'κ' => "k",
        'm' | 'м' | 'μ' => "m",
        'n' | 'ñ' | 'ń' | 'ņ' | 'ň' | 'ŋ' | 'п' | 'ո' => "n",
        'o' | '0' | 'ò'..='ö' | 'ø' | 'ō' | 'ő' | 'о' | 'ο' | 'ό' | 'օ' => "o",
        'p' | 'р' | 'ρ' => "p",
        'q' | 'ԛ' => "q",
        'r' | 'ř' | 'ŕ' | 'г' => "r",
        's' | 'ś' | 'š' | 'ş' | 'ѕ' => "s",
        't' | 'ť' | 'ţ' | 'т' | 'τ' => "t",
        'u' | 'ù'..='ü' | 'ū' | 'ů' | 'ű' | 'υ' | 'ս' => "u",
        'v' | 'ν' | 'ѵ' => "v",
        'w' | 'ŵ' | 'ԝ' | 'ω' => "w",
        'x' | 'х' | 'χ' => "x",
        'y' | 'ý' | 'ÿ' | 'у' | 'γ' => "y",
        'z' | 'ź' | 'ż' | 'ž' | 'ζ' => "z",
        '2' => "2", '3' => "3", '4' => "4", '5' => "5", '6' => "6", '7' => "7", '8' => "8", '9' => "9",
        _ => "",
    }
}

fn shape(name: &str) -> String {
    name.chars().map(looks).collect::<String>().replace("rn", "m").replace("vv", "w")
}

/// Whether two names look the same: spaces, signs, capitals and borrowed letters do not count.
pub fn same(a: &str, b: &str) -> bool {
    let (a, b) = (shape(a), shape(b));
    !a.is_empty() && a == b
}

/// Whether `name` uses the known name with something around it, as in "Kling AI" or "Kling Official".
pub fn near(known: &str, name: &str) -> bool {
    let known = shape(known);
    known.len() >= 4 && shape(name).contains(&known)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn look_alikes() {
        for twin in ["Kling", "KLING", " k-l.ing ", "\u{41a}ling", "K\u{131}ing", "KIing", "K1ing", "Kl\u{456}ng", "\u{ff2b}ling", "\u{1d40a}ling", "K\u{200b}ling", "Klíng"] {
            assert!(same("Kling", twin), "{twin}");
        }
        assert!(same("Runway", "Runvvay") && same("Luma", "Lurna") && same("MiniMax", "Mini Max"));
        for close in ["Kling AI", "KlingAI", "The Kling Studio", "\u{41a}ling AI"] {
            assert!(!same("Kling", close) && near("Kling", close), "{close}");
        }
        for other in ["Lumen", "Runner", "Clip Maker", "映画", "Seed", "King"] {
            for known in ["Kling", "Runway", "MiniMax", "Seedance", "Luma", "Replicate"] {
                assert!(!same(known, other) && !near(known, other), "{known} {other}");
            }
        }
    }
}
