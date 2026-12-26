//! Split text the way CLIP was taught to: lowercase words, then the learned pairs.
use crate::Result;
use serde_json::Value;
use std::{collections::HashMap, path::Path};

const START: i64 = 49406;
const END: i64 = 49407;
/// The most the model reads, with the start and end marks.
const LIMIT: usize = 77;

pub struct Tokens {
    ids: HashMap<String, i64>,
    ranks: HashMap<(String, String), usize>,
    letters: Vec<char>,
}

impl Tokens {
    pub fn load(file: &Path) -> Result<Self> {
        let bad = || "The picture model's word list cannot be read".to_string();
        let mut v: Value = serde_json::from_slice(&std::fs::read(file).map_err(|_| bad())?).map_err(|_| bad())?;
        let Value::Object(vocab) = v["model"]["vocab"].take() else { return Err(bad()) };
        let ids = vocab.into_iter().filter_map(|(k, v)| Some((k, v.as_i64()?))).collect();
        let pair = |m: &Value| match m {
            Value::String(s) => s.split_once(' ').map(|(a, b)| (a.to_string(), b.to_string())),
            m => Some((m[0].as_str()?.to_string(), m[1].as_str()?.to_string())),
        };
        let ranks = v["model"]["merges"].as_array().ok_or_else(bad)?.iter().enumerate().filter_map(|(i, m)| Some((pair(m)?, i))).collect();
        // Bytes that print stand for themselves. The rest use letters from 256 up.
        let mut next = 255;
        let letters = (0..=255u32).map(|b| {
            let plain = matches!(b, 33..=126 | 161..=172 | 174..=255);
            next += !plain as u32;
            char::from_u32(if plain { b } else { next }).unwrap()
        }).collect();
        Ok(Self { ids, ranks, letters })
    }

    pub fn encode(&self, text: &str) -> Vec<i64> {
        let mut out = vec![START];
        for word in words(&text.to_lowercase()) {
            let mut parts: Vec<String> = word.bytes().map(|b| self.letters[b as usize].to_string()).collect();
            parts.last_mut().unwrap().push_str("</w>");
            while let Some((_, i)) = parts.windows(2).enumerate()
                .filter_map(|(i, w)| Some((*self.ranks.get(&(w[0].clone(), w[1].clone()))?, i))).min()
            {
                let tail = parts.remove(i + 1);
                parts[i].push_str(&tail);
            }
            out.extend(parts.iter().filter_map(|p| self.ids.get(p)));
        }
        out.truncate(LIMIT - 1);
        out.push(END);
        out
    }
}

/// Runs of letters, single digits, runs of anything else, and endings such as 's.
fn words(text: &str) -> Vec<&str> {
    let kind = |c: char| if c.is_alphabetic() { 1 } else if c.is_numeric() { 2 } else { 3 };
    let mut found = Vec::new();
    let mut rest = text.trim_start();
    while let Some(first) = rest.chars().next() {
        let ending = ["'s", "'t", "'re", "'ve", "'m", "'ll", "'d"].into_iter().find(|e| rest.starts_with(e));
        let length = match (ending, kind(first)) {
            (Some(e), _) => e.len(),
            (None, 2) => first.len_utf8(),
            (None, k) => rest.find(|c: char| c.is_whitespace() || kind(c) != k).unwrap_or(rest.len()),
        };
        found.push(&rest[..length]);
        rest = rest[length..].trim_start();
    }
    found
}
