//! How well a description fits a picture. A raw likeness means little on its own: some
//! pictures are a little like everything. So each picture is first compared with a fixed
//! list of everyday descriptions, and a new one must beat that picture's own usual answer.
//! Strength counts how far above usual it is, in units of that picture's normal spread.
use crate::{
    model::{Model, Reader, WIDTH},
    store::{self, sql, Wanted},
    Result,
};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;

const EVERYDAY: &str = include_str!("everyday.txt");

/// Chosen on 14 drawn subjects and 46 absent ones. tests/quality.rs reports on others, and
/// tests/photographs.rs shows how much lower real photographs score, above all of people.
pub const GOOD: f32 = 3.7;
pub const STRONG: f32 = 4.5;

#[derive(Default)]
pub struct Everyday(Vec<f32>);

impl Everyday {
    /// Kept in the index, because reading the list takes a few seconds.
    pub fn load(db: &mut Connection, model: &dyn Model) -> Result<Self> {
        let name = name(model);
        let old: Option<Vec<u8>> = db.query_row("SELECT vectors FROM everyday WHERE name=?", [&name], |r| r.get(0)).optional().map_err(sql)?;
        if let Some(bytes) = old {
            return Ok(Self(bytes.chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect()));
        }
        let mut reader = model.reader()?;
        let mut all = Vec::new();
        for text in EVERYDAY.lines() {
            all.extend(reader.read(text)?);
        }
        let bytes: Vec<u8> = all.iter().flat_map(|v| v.to_le_bytes()).collect();
        let t = store::begin(db)?;
        t.execute("INSERT OR REPLACE INTO everyday VALUES(?,?)", params![name, bytes]).map_err(sql)?;
        t.commit().map_err(sql)?;
        Ok(Self(all))
    }

    /// A picture's usual likeness to everyday descriptions, and how much that varies.
    /// The best fifth is left out: those often do describe the picture, and counting them as
    /// usual would hold the very same words against it.
    pub fn answer(&self, picture: &[f32]) -> (f32, f32) {
        let mut all: Vec<f32> = self.0.chunks_exact(WIDTH).map(|e| e.iter().zip(picture).map(|(a, b)| a * b).sum()).collect();
        all.sort_unstable_by(f32::total_cmp);
        all.truncate(all.len() - all.len() / 5);
        let mean = all.iter().sum::<f32>() / all.len() as f32;
        let spread = (all.iter().map(|a| (a - mean).powi(2)).sum::<f32>() / all.len() as f32).sqrt();
        // Without its top fifth a normal spread measures about 1.4 times too small. It is
        // about 0.011 for ordinary pictures, and the lowest allowed stops tiny differences from counting.
        (mean, (spread * 1.4).max(0.005))
    }
}

/// Which model and list a clip's numbers came from.
pub fn name(model: &dyn Model) -> String {
    let sum = EVERYDAY.lines().flat_map(str::bytes).fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
    format!("{}-{:08x}", model.identity(), sum as u32)
}

/// The least strength that counts as found.
pub fn bar(config: &Value) -> Result<f32> {
    match &config["strictness"] {
        Value::Null => Ok(GOOD),
        Value::String(s) if s == "loose" => Ok(3.),
        Value::String(s) if s == "balanced" => Ok(GOOD),
        Value::String(s) if s == "strict" => Ok(STRONG),
        Value::Number(n) => n.as_f64().filter(|n| (0. ..=20.).contains(n)).map(|n| n as f32).ok_or_else(|| "strictness must be between 0 and 20".into()),
        _ => Err("strictness must be loose, balanced, strict or a number".into()),
    }
}

pub fn label(strength: f32) -> &'static str {
    if strength >= STRONG { "strong" } else if strength >= GOOD { "good" } else { "weak" }
}

/// Below the usual limit, and still worth a look, but only apart from what was found. Chosen on 30
/// real pictures and 60 descriptions, as tests/possible.rs explains.
pub const POSSIBLE: f32 = 3.;
/// The same for plain words for people, in pictures that `Somebody` finds people in. There the right
/// pictures had 1.42 and more, and the wrong ones 1.09 at most.
pub const POSSIBLE_PEOPLE: f32 = 1.25;

const PEOPLE: &[&str] = &["person", "people", "human", "humans", "man", "men", "woman", "women", "child", "children", "kid", "kids", "boy", "boys",
    "girl", "girls", "somebody", "someone", "anyone", "anybody"];
const SMALL: &[&str] = &["a", "an", "the", "any", "some", "one", "two", "three", "and", "or"];

/// Nothing but plain words for people. These fit every person a little and none of them well, so
/// strength alone cannot tell pictures of people from others.
pub fn only_people(query: &str) -> bool {
    let query = query.to_lowercase();
    let mut words = query.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty() && !SMALL.contains(w)).peekable();
    words.peek().is_some() && words.all(|w| PEOPLE.contains(&w))
}

const SOMEBODY: [&str; 6] = ["a photo of a person", "a photo of a man", "a photo of a woman", "a photo of people", "a person's face", "part of a person's body"];
const NOBODY: [&str; 8] = ["a photo of an object", "a photo of a landscape", "a photo of an animal", "a photo of a building", "a photo of food",
    "a photo of a plant", "an abstract picture", "a photo with no people"];

/// Tells whether a picture looks more like one of people than like one without them.
pub struct Somebody(Vec<Wanted>);

impl Somebody {
    pub fn new(reader: &mut dyn Reader) -> Result<Self> {
        SOMEBODY.iter().chain(&NOBODY).map(|text| Ok(Wanted::new(reader.read(text)?))).collect::<Result<_>>().map(Self)
    }
    pub fn is_in(&self, record: &[u8]) -> bool {
        // 100 is the scale this kind of model was trained with.
        let sum = |list: &[Wanted]| list.iter().map(|w| (100. * w.likeness(record)).exp()).sum::<f32>();
        let (some, none) = self.0.split_at(SOMEBODY.len());
        sum(some) >= sum(none)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_words_for_people_are_known() {
        for q in ["a person", "People", "two women", "a man and a woman", "the kids."] { assert!(only_people(q), "{q}") }
        for q in ["a dog", "a person cooking", "a man in a suit", "a woman with an umbrella", "a snowman", "two", "?"] { assert!(!only_people(q), "{q}") }
    }
}
