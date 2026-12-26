//! Words that make a finished-looking edit doubtful.
//!
//! A rule finds "cut" and a time, but the note may say "cut everything except 0:12". So an edit is only ready when
//! nothing in the note turns it around and every word up to its reason is known. Only new words on screen without quotation marks are not checked.
use crate::{
    movie::Edit,
    text::{find, has, starts, Kind, Token},
};
use std::{collections::HashSet, sync::LazyLock};

/// These hold a "no" and are still plain requests.
const FINE: &str = "dont need|do not need|dont really need|not needed|no longer needed|no music|no sound|cant hear|cannot hear|not loud enough|no need for|\
    does not work|doesnt work|not working|isnt working|never lands|does not add|doesnt add|nobody will miss|nothing happens";
const NOT: &str = "not|dont|never|no|nobody|none|nothing|without|wouldnt|shouldnt|couldnt|cant|cannot|wont|didnt|doesnt|isnt|wasnt|arent|rather|was cut|were cut|been cut|got cut|was removed|were removed|keep|restore|put ~ back|like that we|like that you|like how|love that|love how|glad|happy that|or|disagree|\
    @db more than|@db less than|@db under|@db below|@db above|@db over|@db louder than|@db quieter than|relative to|compared to|\
    i moved|i lowered|i raised|i trimmed|i replaced|i swapped|i removed|i deleted|i changed|we moved|we lowered|we raised|we trimmed|we replaced|we swapped|we removed|we deleted|we changed|\
    you moved|you lowered|you raised|you trimmed|you replaced|you swapped|you removed|you deleted|you changed";
/// A question about an edit, even without its question mark.
const ASKS: &str = "is it|is this|is that|was|were|did|does|do you|do we|should i|should we|are we|are you|am i|why";
/// Only a piece of what is named, or another meaning of "cut".
const PIECE: &str = "part of|parts of|some of|bit of|bits of|bit out|bit off|piece of|pieces of|piece out|chunk of|section of|cut in|cut into|cuts in";
/// The footage should be exchanged, so taking it out and closing the gap is only half of it.
const SWAP: &str = "use the|use another|use a|use take*|replace it|replace with|replace this|swap it|instead";
/// These count for the whole note, also when it is divided.
const BUT: &str = "keep it|keep this|keep that|leave it in|leave it as|leave it alone|except|excluding|exclude|apart from|aside from|other than|everything but|all but|anything but|besides|the rest|unless|if|in case|depending|ignore|undo|nevermind|never mind|scratch that|forget|cancel|last week|last time|last round|previously|just kidding";

/// The word that may turn the note into something else than the edit.
pub fn against<'a>(part: &'a [Token], whole: &'a [Token], edit: &Edit) -> Option<&'a str> {
    let takes = matches!(edit, Edit::Remove { .. } | Edit::Delete { .. });
    if let Some((i, _)) = find(whole, BUT).or_else(|| find(whole, SWAP).filter(|_| takes)) {
        return Some(&whole[i].text);
    }
    let first = part.iter().position(|t| t.kind == Kind::Word).unwrap_or(0);
    if starts(&part[first..], ASKS).is_some() && starts(&part[first..], "is it possible").is_none() {
        return Some(&part[first].text);
    }
    let mut rest = part;
    while let Some((i, _)) = find(rest, NOT) {
        // Look one word back too, because "we don't need" and "cannot hear" are found by their middle.
        match (i.saturating_sub(1)..=i).find_map(|k| starts(&rest[k..], FINE).map(|n| k + n)).filter(|end| *end > i) {
            Some(end) => rest = &rest[end..],
            None => return Some(&rest[i].text),
        }
    }
    None
}

/// "To 10 seconds" is a length to reach and not a length to change by.
pub fn reaches_length(t: &[Token]) -> bool {
    has(t, "to @d|to about @d|to around @d|to just @d|to only @d|to exactly @d|to under @d")
}

const PLAIN: &str = "remove removed removing delete deleted lose drop scrap scrapped kill bin snip chop ditch axe dump omit excise erase get rid of take out cut cuts cutting \
    please can could would you we i id lets let us should must will be is are was it its this that these those the a an and also then so just really go goes gone to from at in on \
    until till through thru between by for of off here there has have need needs dont do not possible think feel like want ok okay hey hi yo \
    shot shots clip clips scene bit bits part parts section sections segment segments stretch chunk piece moment passage word words line sentence phrase \
    says say said saying where when while she he they her his him everything anything all whole entire entirely completely totally altogether \
    pause pauses gap silence dead air breath um uh er erm uhm umm weight drags dragging long slow boring unnecessary redundant repeated repetitive weird awkward bad \
    after before up onwards onward back too needed no longer intro outro opening";
const EDGES: &str = "start starts beginning end ends front head tail top back come sooner earlier later early late trim trimmed shave shaved lop tighten tightened shorten shortened shorter first last frame frames half extra another";
const WORDS: &str = "title titles caption captions subtitle subtitles lower third thirds end card cards chyron credits name tag text graphic no";
const SOUND: &str = "mute muted silence silent music song track soundtrack score sound audio voice voices vo voiceover narration narrator dialogue sfx effect effects no without level volume background";

const LEVELS: &str = "db down knock nudge ease lower lowered raise raised turn bring boost duck dip drop reduce increase push pull take put set make set louder quieter softer loud quiet higher level levels volume gain \
    under behind over beneath against throughout across during whole movie film video bit little more less another extra through ambience atmos room tone mix speech talking dialog interview whenever talks speaks speaking \
    everywhere sit sits fight fighting drowning hear";
const COLORS: &str = "down nudge knock exposure contrast saturation temperature temp tint brightness brighter darker dark bright brighten darken lift warm warmer cool cooler colder saturated desaturate desaturated color colors colour colours grade \
    picture image increase decrease raise lower reduce add set make turn bring bump push pull take drop more less bit little slightly touch throughout whole movie film video every on plus minus points point";
const MOVES: &str = "with instead move moved moving swap switch put place shift bring go goes come comes first last before after start beginning end front ahead order reorder swapped opening earlier later sooner between next very";
const TIMES: &str = "shift hold holds extend extended extending longer long more another extra second seconds linger lingers stay stays breathe breathes run runs up on screen add give make start starts end ends come comes appear appears \
    earlier later sooner early late last first frame frames beginning head tail bring move push delay little bit";
const WRITES: &str = "insert mistake mistakes error tiny small minor thing change changed changing replace swap fix correct typo spelling spell spelled misspelled read reads reading should to with instead not add put new make screen on lower text wording copy as called call rename titled";
const REPLACES: &str = "replace replaced swap switch change use put with instead for file footage media broll";

static LOUD: Known = LazyLock::new(|| LEVELS.split_whitespace().chain(SOUND.split_whitespace()).collect());
static SHADES: Known = LazyLock::new(|| COLORS.split_whitespace().collect());
static MOVING: Known = LazyLock::new(|| MOVES.split_whitespace().collect());
static MEDIA: Known = LazyLock::new(|| REPLACES.split_whitespace().collect());
static TIMING: Known = LazyLock::new(|| TIMES.split_whitespace().chain(WORDS.split_whitespace()).collect());
static MOVED: Known = LazyLock::new(|| TIMING.iter().copied().chain(SOUND.split_whitespace()).collect());
static WRITING: Known = LazyLock::new(|| WRITES.split_whitespace().chain(WORDS.split_whitespace()).collect());
type Known = LazyLock<HashSet<&'static str>>;
static KNOWN: Known = LazyLock::new(|| PLAIN.split_whitespace().collect());
static EDGE: Known = LazyLock::new(|| EDGES.split_whitespace().collect());
static WORDY: Known = LazyLock::new(|| WORDS.split_whitespace().collect());
static HEARD: Known = LazyLock::new(|| SOUND.split_whitespace().collect());

/// Where a reason begins, such as ", it drags" or "because he coughs". A reason does not have to be understood.
fn reason(t: &[Token]) -> usize {
    let why = "because|nobody will|nothing happens|it does|it doesnt|it never|its|shes|hes|theyre|weve|ive|it is|it was|it drags|it feels|it sounds|it looks|too|she|he|they|we already|we have|theres|there is|not needed";
    let wish = "should|could|can|need|needs|want|wants|make|give|leave|only|just|half|most|some|instead|put|add|replace|use|but|or|remove|cut|more|except|@d|@t|@db";
    (1..t.len()).find(|i| {
        let (w, after) = (&t[*i], &t[i + 1..]);
        let opens = w.is("because") || w.is("since") || w.is("as") && starts(after, "it|he|she|they|we|this").is_some()
            || w.is("where") && t[i - 1].is("@t") && starts(after, "it|he|she|they").is_some()
            || (w.is(",") || w.is(".") || w.is("-")) && (starts(after, why).is_some() || starts(after, "way too").is_some());
        opens && !after.is_empty() && !has(after, wish)
    }).unwrap_or(t.len())
}

/// The first word that nobody taught these rules.
/// `named` holds the words of the shot this note is about.
pub fn unknown<'a>(t: &'a [Token], edit: &Edit, trims: bool, line: bool, named: &[String]) -> Option<&'a str> {
    let extra: &HashSet<&str> = match edit {
        Edit::Remove { .. } if trims => &EDGE,
        Edit::Delete { .. } => &WORDY,
        Edit::Level { db: None, .. } => &HEARD,
        Edit::Remove { .. } => &KNOWN,
        Edit::Level { .. } => &LOUD,
        Edit::Color { .. } => &SHADES,
        Edit::Move { .. } => &MOVING,
        Edit::Replace { .. } => &MEDIA,
        Edit::Extend { .. } | Edit::Lengthen { .. } => &TIMING,
        Edit::Shift { .. } => &MOVED,
        // Without quotation marks nobody can tell the new words from the others.
        Edit::Text { .. } | Edit::AddText { .. } if t.iter().any(|w| w.kind == Kind::Quote) => &WRITING,
        Edit::Text { .. } | Edit::AddText { .. } => return None,
    };
    let mut t = &t[..reason(t)];
    if line {
        // The words after "she says" were found in what is said.
        t = find(t, "says|say|said|saying|the line|the words").filter(|_| !t.iter().any(|w| w.kind == Kind::Quote)).map_or(t, |f| &t[..f.0]);
    }
    if let Some((i, _)) = find(t, PIECE).filter(|_| matches!(edit, Edit::Remove { .. }) && !trims) {
        return Some(&t[i].text);
    }
    let shot = |i: usize| t.get(i).is_some_and(|w| ["shot", "shots", "clip", "clips"].iter().any(|s| w.is(s)));
    (0..t.len()).find(|i| {
        let w = &t[*i];
        let ordinal = || shot(i + 1) && (w.is("last") || w.is("final") || w.is("first") || crate::facts::ordinal(&w.text).is_some()) || w.is("second") && has(&t[*i..], "second to last");
        !match w.kind {
            Kind::Quote | Kind::Mark => true,
            // The number is the change itself, part of a file's name or the number of a title.
            Kind::Number if matches!(edit, Edit::Color { .. } | Edit::Replace { .. } | Edit::Text { .. } | Edit::AddText { .. }) => true,
            Kind::Number => *i > 0 && (shot(i - 1) || t[..*i].iter().any(|w| w.is("shots"))),
            Kind::Word => KNOWN.contains(w.text.as_str()) || extra.contains(w.text.as_str()) || named.contains(&w.text) || ordinal()
                || *i > 1 && t[i - 2].is("\u{1b}") // a terminal color code, not a word
                || *i > 0 && shot(i - 1) && crate::facts::small_number(&w.text).is_some(),
        }
    }).map(|i| t[i].text.as_str())
}
