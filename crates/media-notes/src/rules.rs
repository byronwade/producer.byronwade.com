//! What kind of note this is, by plain word rules, and where a note asks for two things.
use crate::text::{find, has, starts, Kind, Token};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Class {
    Cut,
    Trim,
    Move,
    Level,
    Color,
    Caption,
    Title,
    Replace,
    Question,
    Praise,
    /// "Don't cut this". Nothing to change, but it can disagree with another note.
    Keep,
    /// "Ignore the last note". It is about another note and not about the movie.
    Cancel,
    Unclear,
}
use Class::*;

pub const ALL: [Class; 13] = [Cut, Trim, Move, Level, Color, Caption, Title, Replace, Question, Praise, Keep, Cancel, Unclear];

impl Class {
    pub fn name(self) -> &'static str {
        match self {
            Cut => "cut",
            Trim => "trim",
            Move => "move",
            Level => "level",
            Color => "color",
            Caption => "caption",
            Title => "title",
            Replace => "replace",
            Question => "question",
            Praise => "praise",
            Keep => "keep",
            Cancel => "cancel",
            Unclear => "unclear",
        }
    }
    pub fn parse(name: &str) -> Option<Class> {
        ALL.into_iter().find(|c| c.name() == name)
    }
    pub fn acts(self) -> bool {
        !matches!(self, Question | Praise | Keep | Cancel | Unclear)
    }
}

const SOUND: &str = "music|audio|sound|sounds|volume|voice|voices|vo|voiceover|voice over|narration|narrator|dialogue|dialog|mic|speech|sfx|sound effect*|soundtrack|score|ambience|background noise";
const REMOVE: &str = "remove|removed|delete|deleted|lose|drop|scrap|scrapped|kill|bin|snip|chop|ditch|axe|dump|omit|excise|erase|get rid of|get rid|take ~ out|take out|dont need|do not need";
const GONE: &str = "can go|could go|should go|has to go|needs to go|must go";
/// "Should go first" is about order and "could go up" about loudness, so neither means removal.
const STAYS: &str = "go first|go last|go before|go after|go at|go to|go in|go into|go here|go there|go under|go over|go between|go next|go earlier|go later|go up|go down|go on|go with|go back|go higher|go lower|go by|go @t|go @d|go @db";
const PRAISE: &str = "love|loved|great|nice|nicely|perfect|perfectly|beautiful|beautifully|gorgeous|amazing|awesome|excellent|fantastic|brilliant|wonderful|lovely|stunning|works well|work well|works really well|works great|so good|really good|looks good|look good|looks great|look great|sounds great|sounds good|well done|good job|really like|i like|we like|like the|like this|like how|made me laugh|fine by me|no notes|solid|good|cool|happy with|approved|spot on|on point|nailed|hilarious|so funny|favorite part|favourite part|favorite bit|favourite bit|chefs kiss|fab|great work";
/// A quality that is wrong, or a wish. With one of these, a kind word is not the whole note.
const WANTS: &str = "too|needs|need|should|could|please|but|must|wish|instead|more|less|by @d|@db|louder|quieter|brighter|darker|warmer|cooler|longer|shorter|tighter|fix|wrong|missing|typo";

/// "cut" as a thing, as in "the cut at 0:47" or "perfect cut".
fn cut_is_a_noun(t: &[Token]) -> bool {
    has(t, "the cut|this cut|that cut|a cut|jump cut|jump cuts|perfect cut|great cut|nice cut|good cut|lovely cut|love cut|hard cut|cuts feel|cuts are|the cuts|music cuts|audio cuts|sound cuts|cut on the|cut works|cut feels|rough cut|final cut|cutting room")
}

fn removes(t: &[Token]) -> bool {
    has(t, "@t out") && t.last().is_some_and(|w| w.is("out")) || has(t, REMOVE) || has(t, GONE) && !has(t, STAYS) || has(t, "cut|cuts|cut out|cutting") && !cut_is_a_noun(t) && !has(t, "cut to the|cut to a|cut back to|cut away to|cut to b|cut to black|cut to white")
}

pub fn request(t: &[Token]) -> bool {
    !has(t, "can you confirm|can you check|could you confirm|could you check|can you tell|can someone") && has(t, "can we|can you|could we|could you|can the|could the|can this|could this|would you|will you|please|can i get|could i get|can it|lets")
}

fn later(t: &[Token]) -> bool {
    has(t, "later|earlier|sooner|too early|too late|early|late|delay|delayed")
}

/// The one kind that fits a note, or part of one.
pub fn classify(t: &[Token], quoted: bool) -> Class {
    let first = t.iter().position(|w| w.kind != Kind::Mark).unwrap_or(0);
    let head = &t[first.min(t.len())..];
    let caption = has(t, "caption|captions|subtitle|subtitles|subs|captioning|closed captions");
    let title = has(t, "title|titles|lower third|lower thirds|end card|end cards|title card|chyron|name tag|text|on screen text|credits|super") && (!has(t, "job title") || has(t, "lower third|lower thirds|name tag|chyron|text"));
    let sound = has(t, SOUND);
    let removing = removes(t);

    // Protection comes first: "don't cut this" must never become a cut.
    let protect = "dont ~ cut|dont ~ remove|dont ~ trim|dont ~ lose|dont ~ delete|dont ~ touch|dont ~ change|do not ~ cut|do not ~ remove|do not ~ trim|do not ~ lose|do not ~ delete|do not ~ touch|do not ~ change|never ~ cut|never ~ remove|never ~ trim|wouldnt ~ cut|wouldnt ~ remove|wouldnt ~ trim|wouldnt ~ change|wouldnt ~ touch|wouldnt ~ lose|never ~ touch|shouldnt ~ cut|shouldnt ~ remove|no need to|leave ~ as is|leave ~ alone|leave this in|leave this one|leave the pause|leave the silence|leave the gap|leave the breath|leave it in|keep as is|must stay|has to stay|should stay in";
    if has(t, protect) {
        return Keep;
    }
    let praised = has(t, PRAISE) && !has(t, "not good|not great|isnt good|no good|not nice|not sure|better|would be nice|would be great|would be good|as good|looks like|sounds like|feels like");
    if starts(head, "keep the|keep this|keep that|keep it|please keep|keep him|keep her").is_some() || has(t, "please keep") {
        return if praised { Praise } else { Keep };
    }

    // A question asks to know something. "Can we trim this?" asks for a change.
    let asks = has(t, "?");
    let opener = starts(head, "why|what|whats|who|whos|where|when|which|how|is|are|was|were|do we|do you|does|did|should we|should i|should this|should that|should it|should the|should there|should he|should she|should they|shall|have we|has").is_some();
    if opener && (asks || starts(head, "why|what|whats|who|whos|where|which|how|should we|should i|should this|should that|should it|should the|should there|should he|should she|should they|did we|do we|is the|is this|are we").is_some()) && starts(head, "what if").is_none() {
        return Question;
    }
    if asks && !request(t) && starts(head, "maybe|perhaps").is_none() {
        let tail = t.iter().rposition(|w| w.is(",") || w.is(".")).map_or(&t[..0], |i| &t[i + 1..]);
        let action = removing || has(t, "trim|shorten|tighten|replace|swap|louder|quieter|brighter|darker|mute");
        if !action || starts(tail, "is|are|why|what|whats|was|did|do|does|who").is_some() {
            return Question;
        }
    }

    // Swapping one thing for another.
    let swaps = "replace|replaced|swap ~ for|swap ~ with|swap in|sub in|better take|better angle|another shot|find ~ take|substitute|instead of|use the other|use another|use a different|use take*|different take|other take|another take|different angle|other angle|another angle|different shot|cut to|cut away to|cut back to|b roll|b - roll|broll|alternate take|alt take|switch to the|use the wide|use the close";
    if has(t, swaps) && (!has(t, "cut to") || has(t, "cut to the|cut to a|cut to b|cut to her|cut to him")) && (!removing || has(t, "replace|swap|instead of")) {
        return if (caption || title) && has(t, "text|title|caption|subtitle|wording") && has(t, "replace") { if caption { Caption } else { Title } } else { Replace };
    }

    // "Cut this, it drags" says what to do and why. The reason alone would only ask for a trim.
    let dull = "drags|dragging|too long|too slow|feels long|feels slow|runs long|overstays";
    let edge = "@d|trim|tighten|shorten|shave|make ~ shorter|start|end|front|head|tail|top|bit off|down";
    if removing && has(t, "@t") && has(t, dull) && !has(t, edge) && !sound && !caption && !title {
        return Cut;
    }

    // Words on screen.
    let place = has(t, "move|shift|slide|nudge|push|bring ~ in|come in|comes in|come up|comes up|appear|appears|start|starts|pop up|pops up");
    if caption || title {
        let kind = if caption { Caption } else { Title };
        if has(t, "push|move|shift|nudge|slide|bring") && has(t, "@d") && !quoted {
            return Move;
        }
        let words = has(t, "should say|should read|change|reword|typo|spelling|spelled|misspelled|add|insert|bigger|smaller|font|out of sync|longer|stay|stays|readable|hard to read") || quoted;
        if praised && !words && !has(t, WANTS) && !removing {
            return Praise;
        }
        if place && later(t) && !has(t, "stay|stays|on screen|longer") || has(t, "move|shift|nudge|slide") && !has(t, "to the left|to the right|higher|lower down|up a bit|move ~ up|move ~ down") {
            return Move;
        }
        return kind;
    }
    if has(t, "typo|misspelled|misspelling|spelling|spelled|spelt") || quoted && has(t, "should be|should say|should read") {
        return Caption;
    }

    if quoted && has(t, "put|show|write|flash|display") && has(t, "on screen|on the screen|onscreen") {
        return Title;
    }
    if removing && has(t, "pause|silence|dead air|gap") {
        return Cut;
    }

    // The edges of one shot.
    let shot = has(t, "shot|clip") || has(t, "come out of|get out of");
    let edges = has(t, "trim|trimmed|trims|tighten|tightened|tighter|shorten|shortened|shave|shaved|extend|extended|breathe|off the end|off the start|off the front|off the top|off the head|off the tail|off the beginning|off the back|too long|runs long|run long|drags|dragging|drag|too slow|sags|sagging|pacing is slow|goes on forever|goes on a bit|goes on too long|overstays|come out of|lose @d off|cut @d off|take @d off|@d shorter|@d longer|@d sooner|feels long|feels slow|too short|feels rushed|hold on|hold the|hold this|let ~ breathe|linger|make ~ shorter|make ~ longer|speed ~ along|pick up the pace|cut @d earlier|cut @d later|by @d");
    let slides = has(t, "start|end|begin|starts|ends|finish") && has(t, "@d later|@d earlier|@d sooner|@d early|@d late");
    if slides && sound {
        return Move;
    }
    if (edges && !sound && !has(t, "brighter|darker|exposure|contrast|saturation")) || slides && (shot || starts(head, "start|end").is_some()) || has(t, "cut feels late|cut feels early|cut is late|cut is early") {
        return Trim;
    }

    // Loudness and other sound notes.
    let loud = has(t, "loud|louder|quiet|quieter|mute|muted|silence|silent|duck|ducked|@db|hiss|hum|buzz|pops|popping|clipping|clips|distorted|distortion|muffled|echo|echoey|volume|inaudible|cant hear|cannot hear|hard to hear|drowning|drowns|drowned|noisy|crackle|peaking");
    if has(t, "start|starts|should start|begin") && sound && has(t, "music|song|track") && !has(t, "too loud|louder|quieter") {
        return Move;
    }
    if loud || sound && (!praised || has(t, WANTS)) {
        if praised && !has(t, "too|@db|mute|louder|quieter|cant hear|hiss|hum") {
            return Praise;
        }
        return Level;
    }

    // Picture quality.
    let look = "color|colors|colour|colours|colored|bright|brighter|brighten|brightness|darker|darken|too dark|looks dark|very dark|bit dark|so dark|overexposed|underexposed|exposure|exposed|saturat*|desaturat*|oversaturated|contrast|contrasty|warm|warmer|cooler|too warm|too cool|tint|grade|graded|grading|white balance|skin tone*|highlights|shadows|blown out|vibrant|vibrance|washed out|flat looking|looks flat|too blue|too green|too orange|too yellow|too red|too pink|too magenta|looks green|looks blue|looks orange|looks yellow|bit green|bit blue|bit orange|bit yellow|more pop";
    if has(t, look) {
        if praised && !has(t, "too|warmer|brighter|darker|less|more|needs|bit") {
            return Praise;
        }
        return Color;
    }

    // Order.
    let order = "move|moved|reorder|rearrange|swap|switch ~ around|put ~ before|put ~ after|put ~ at the start|put ~ at the end|put ~ at the beginning|put ~ first|put ~ last|go first|go last|go next|go up front|go at the front|end on|finish on|finish with|first shot last|last shot first|go before|go after|belongs before|belongs after|belongs at|come earlier|come later|come first|come before|come after|should be first|should be last|earlier in|later in|open with|start with|end with";
    if (has(t, order) || !quoted && has(t, "put ~ @t")) && (!removing || has(t, "move|reorder|put")) {
        return Move;
    }

    if praised && (!removing || cut_is_a_noun(t)) && !has(t, "too|needs|please|but|should be") {
        return Praise;
    }
    if removing {
        return Cut;
    }
    if praised && !has(t, "too|needs") { Praise } else { Unclear }
}

/// Orders that can begin a second request.
const VERBS: &str = "cut|remove|delete|lose|drop|trim|shorten|tighten|extend|hold|move|put|swap|replace|use|turn|lower|raise|mute|duck|bring|boost|reduce|increase|make|add|insert|change|brighten|darken|fix|take|kill|fade|warm|cool|shift|start|end|keep|then";

pub fn starts_with_verb(t: &[Token]) -> bool {
    starts(t, VERBS).is_some()
}

/// Where a note divides into separate requests, as token positions. A note is only divided when both sides stand
/// on their own, so "cut shot 3 and shot 9" stays whole.
pub fn split(t: &[Token]) -> Vec<(usize, usize)> {
    let mut parts = Vec::new();
    let (mut start, mut i) = (0, 1);
    while i + 1 < t.len() {
        let w = &t[i];
        let gap = if t[i..].len() > 2 && w.is(",") && (t[i + 1].is("but") || t[i + 1].is("and") || t[i + 1].is("then")) { 2 } else { 1 };
        let strong = w.is(".") || w.is(";") || w.is("!") || w.is("?") || w.is("but") || gap == 2 && t[i + 1].is("but");
        let weak = w.is("and") || w.is("then") || w.is(",") || w.is("&") || w.is("plus") || w.is("also");
        if strong || weak {
            let (left, right) = (&t[start..i], &t[i + gap..]);
            let verb = starts(right, VERBS).is_some() || right.len() > 1 && starts(right, "please ~|also ~|then ~").is_some();
            let quote = |t: &[Token]| t.iter().any(|w| w.kind == Kind::Quote);
            let next = right.iter().position(|w| w.is(".") || w.is(";") || w.is("!")).map_or(right, |e| &right[..e]);
            let (a, b) = (classify(left, quote(left)), classify(next, quote(next)));
            let differ = a != b && !(a == Praise && b == Keep) || a.acts() && a == b && verb && w.is(".");
            // A question or a mood on one side is only a second request next to a real one.
            // "Love it, but the end feels abrupt" still holds a wish that must not disappear behind the praise.
            let vague = a == Praise && b == Unclear && t[i..i + gap].iter().any(|w| w.is("but")) && next.len() > 2;
            let useful = a != Unclear && b != Unclear && (a.acts() || b.acts()) || vague;
            if useful && differ && (strong || verb && a.acts() && b.acts()) && !(w.is(",") && gap == 1 && !b.acts()) {
                parts.push((start, i));
                start = i + gap;
                i = start;
            }
        }
        i += 1;
    }
    parts.push((start, t.len()));
    parts
}

/// Two different orders left in one part mean that an edit would only do half of the note.
pub fn two_orders(t: &[Token]) -> Option<(&'static str, &'static str)> {
    let groups: [(&'static str, &'static str); 6] = [
        ("remove something", "cut|remove|delete|scrap|get rid of|lose"),
        ("trim", "trim|shorten|tighten|extend"),
        ("move something", "move|reorder"),
        ("change the sound", "turn ~ up|turn ~ down|lower the|raise the|mute|duck"),
        ("swap a shot", "replace|swap"),
        ("add something", "add|insert"),
    ];
    let mut found = groups.iter().filter(|g| find(t, g.1).is_some_and(|f| !(g.0 == "remove something" && t.get(f.1).is_some_and(|w| w.is("@d"))))).map(|g| g.0);
    let first = found.next()?;
    found.next().map(|second| (first, second))
}
