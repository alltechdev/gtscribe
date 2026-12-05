//! Word lists. Every list is closed and hand-checked: a word that is not
//! listed is never corrected, so names and unknown words survive.

use std::collections::HashMap;
use std::sync::OnceLock;

/// Irregular verbs: base, simple past, past participle.
pub const IRREGULAR: &[(&str, &str, &str)] = &[
    ("arise", "arose", "arisen"),
    ("awake", "awoke", "awoken"),
    ("be", "was", "been"),
    ("bear", "bore", "borne"),
    ("beat", "beat", "beaten"),
    ("become", "became", "become"),
    ("begin", "began", "begun"),
    ("bend", "bent", "bent"),
    ("bet", "bet", "bet"),
    ("bind", "bound", "bound"),
    ("bite", "bit", "bitten"),
    ("bleed", "bled", "bled"),
    ("blow", "blew", "blown"),
    ("break", "broke", "broken"),
    ("bring", "brought", "brought"),
    ("build", "built", "built"),
    ("burst", "burst", "burst"),
    ("buy", "bought", "bought"),
    ("catch", "caught", "caught"),
    ("choose", "chose", "chosen"),
    ("come", "came", "come"),
    ("cost", "cost", "cost"),
    ("creep", "crept", "crept"),
    ("cut", "cut", "cut"),
    ("deal", "dealt", "dealt"),
    ("dig", "dug", "dug"),
    ("do", "did", "done"),
    ("draw", "drew", "drawn"),
    ("drink", "drank", "drunk"),
    ("drive", "drove", "driven"),
    ("eat", "ate", "eaten"),
    ("fall", "fell", "fallen"),
    ("feed", "fed", "fed"),
    ("feel", "felt", "felt"),
    ("fight", "fought", "fought"),
    ("find", "found", "found"),
    ("flee", "fled", "fled"),
    ("fly", "flew", "flown"),
    ("forbid", "forbade", "forbidden"),
    ("forget", "forgot", "forgotten"),
    ("forgive", "forgave", "forgiven"),
    ("freeze", "froze", "frozen"),
    ("get", "got", "gotten"),
    ("give", "gave", "given"),
    ("go", "went", "gone"),
    ("grind", "ground", "ground"),
    ("grow", "grew", "grown"),
    ("hang", "hung", "hung"),
    ("have", "had", "had"),
    ("hear", "heard", "heard"),
    ("hide", "hid", "hidden"),
    ("hit", "hit", "hit"),
    ("hold", "held", "held"),
    ("hurt", "hurt", "hurt"),
    ("keep", "kept", "kept"),
    ("kneel", "knelt", "knelt"),
    ("know", "knew", "known"),
    ("lay", "laid", "laid"),
    ("lead", "led", "led"),
    ("leave", "left", "left"),
    ("lend", "lent", "lent"),
    ("let", "let", "let"),
    ("lose", "lost", "lost"),
    ("make", "made", "made"),
    ("mean", "meant", "meant"),
    ("meet", "met", "met"),
    ("mistake", "mistook", "mistaken"),
    ("overcome", "overcame", "overcome"),
    ("pay", "paid", "paid"),
    ("put", "put", "put"),
    ("quit", "quit", "quit"),
    ("read", "read", "read"),
    ("ride", "rode", "ridden"),
    ("ring", "rang", "rung"),
    ("rise", "rose", "risen"),
    ("run", "ran", "run"),
    ("say", "said", "said"),
    ("see", "saw", "seen"),
    ("seek", "sought", "sought"),
    ("sell", "sold", "sold"),
    ("send", "sent", "sent"),
    ("set", "set", "set"),
    ("shake", "shook", "shaken"),
    ("shine", "shone", "shone"),
    ("shoot", "shot", "shot"),
    ("shrink", "shrank", "shrunk"),
    ("shut", "shut", "shut"),
    ("sing", "sang", "sung"),
    ("sink", "sank", "sunk"),
    ("sit", "sat", "sat"),
    ("sleep", "slept", "slept"),
    ("slide", "slid", "slid"),
    ("speak", "spoke", "spoken"),
    ("spend", "spent", "spent"),
    ("spin", "spun", "spun"),
    ("split", "split", "split"),
    ("spread", "spread", "spread"),
    ("stand", "stood", "stood"),
    ("steal", "stole", "stolen"),
    ("stick", "stuck", "stuck"),
    ("sting", "stung", "stung"),
    ("strike", "struck", "struck"),
    ("swear", "swore", "sworn"),
    ("sweep", "swept", "swept"),
    ("swim", "swam", "swum"),
    ("swing", "swung", "swung"),
    ("take", "took", "taken"),
    ("teach", "taught", "taught"),
    ("tear", "tore", "torn"),
    ("tell", "told", "told"),
    ("think", "thought", "thought"),
    ("throw", "threw", "thrown"),
    ("understand", "understood", "understood"),
    ("upset", "upset", "upset"),
    ("wake", "woke", "woken"),
    ("wear", "wore", "worn"),
    ("win", "won", "won"),
    ("withdraw", "withdrew", "withdrawn"),
    ("write", "wrote", "written"),
];

/// Regular verbs (forms are derived). Common in dictation; words that are
/// mostly used as something else were left out.
pub const REGULAR: &[&str] = &[
    "accept",
    "add",
    "agree",
    "allow",
    "answer",
    "appear",
    "arrive",
    "ask",
    "attach",
    "avoid",
    "bake",
    "believe",
    "belong",
    "borrow",
    "bother",
    "call",
    "care",
    "carry",
    "change",
    "chat",
    "check",
    "clean",
    "click",
    "close",
    "collect",
    "compare",
    "complain",
    "complete",
    "confirm",
    "connect",
    "contain",
    "continue",
    "cook",
    "copy",
    "count",
    "crash",
    "create",
    "cry",
    "dance",
    "decide",
    "delete",
    "deliver",
    "depend",
    "describe",
    "deserve",
    "destroy",
    "die",
    "download",
    "drop",
    "earn",
    "edit",
    "email",
    "enjoy",
    "enter",
    "expect",
    "explain",
    "fail",
    "fill",
    "finish",
    "fix",
    "follow",
    "forward",
    "guess",
    "happen",
    "hate",
    "help",
    "hope",
    "hurry",
    "ignore",
    "imagine",
    "improve",
    "include",
    "install",
    "introduce",
    "invite",
    "join",
    "jump",
    "kick",
    "kill",
    "kiss",
    "knock",
    "laugh",
    "learn",
    "like",
    "listen",
    "live",
    "load",
    "look",
    "love",
    "manage",
    "marry",
    "matter",
    "mention",
    "miss",
    "move",
    "need",
    "notice",
    "offer",
    "open",
    "order",
    "pass",
    "pick",
    "plan",
    "play",
    "prefer",
    "prepare",
    "pretend",
    "print",
    "promise",
    "protect",
    "pull",
    "push",
    "reach",
    "realize",
    "receive",
    "refresh",
    "refuse",
    "relax",
    "remember",
    "remind",
    "remove",
    "repair",
    "repeat",
    "replace",
    "reply",
    "report",
    "restart",
    "return",
    "save",
    "scroll",
    "search",
    "seem",
    "share",
    "shop",
    "shout",
    "smell",
    "smile",
    "snow",
    "solve",
    "start",
    "stay",
    "stop",
    "study",
    "suggest",
    "support",
    "suppose",
    "talk",
    "tap",
    "taste",
    "text",
    "thank",
    "touch",
    "travel",
    "try",
    "turn",
    "type",
    "update",
    "upload",
    "visit",
    "wait",
    "walk",
    "want",
    "wash",
    "watch",
    "wish",
    "wonder",
    "work",
    "worry",
    "yell",
];

/// Regular verbs that double their last consonant (stop, stopped).
const DOUBLING: &[&str] = &["chat", "drop", "plan", "prefer", "shop", "stop", "tap"];

/// Base forms whose simple past is the same word: "he cut" may already be past.
pub fn past_equals_base(base: &str) -> bool {
    matches!(lookup(base), Some(v) if v.past == v.base)
}

#[derive(Clone, Debug)]
pub struct Verb {
    pub base: String,
    pub s3: String,
    pub past: String,
    pub pp: String,
}

/// Which form a word is, for one verb.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Form {
    Base,
    S3,
    Past,
    Participle,
}

fn third_person(base: &str) -> String {
    match base {
        "have" => return "has".into(),
        "be" => return "is".into(),
        "do" => return "does".into(),
        "go" => return "goes".into(),
        _ => {}
    }
    let b = base.as_bytes();
    let n = b.len();
    let vowel = |c: u8| matches!(c, b'a' | b'e' | b'i' | b'o' | b'u');
    if base.ends_with('y') && n > 1 && !vowel(b[n - 2]) {
        format!("{}ies", &base[..n - 1])
    } else if ["s", "sh", "ch", "x", "z", "o"]
        .iter()
        .any(|e| base.ends_with(e))
    {
        format!("{base}es")
    } else {
        format!("{base}s")
    }
}

fn regular_past(base: &str) -> String {
    let b = base.as_bytes();
    let n = b.len();
    let vowel = |c: u8| matches!(c, b'a' | b'e' | b'i' | b'o' | b'u');
    if DOUBLING.contains(&base) {
        format!("{base}{}ed", &base[n - 1..])
    } else if base.ends_with('e') {
        format!("{base}d")
    } else if base.ends_with('y') && n > 1 && !vowel(b[n - 2]) {
        format!("{}ied", &base[..n - 1])
    } else {
        format!("{base}ed")
    }
}

struct Tables {
    by_base: HashMap<&'static str, Verb>,
    /// Inflected form -> (base, which forms it is).
    by_form: HashMap<String, Vec<(&'static str, Form)>>,
}

fn tables() -> &'static Tables {
    static T: OnceLock<Tables> = OnceLock::new();
    T.get_or_init(|| {
        let mut by_base = HashMap::new();
        for &(base, past, pp) in IRREGULAR {
            by_base.insert(
                base,
                Verb {
                    base: base.into(),
                    s3: third_person(base),
                    past: past.into(),
                    pp: pp.into(),
                },
            );
        }
        for &base in REGULAR {
            let past = regular_past(base);
            by_base.insert(
                base,
                Verb {
                    base: base.into(),
                    s3: third_person(base),
                    past: past.clone(),
                    pp: past,
                },
            );
        }
        let mut by_form: HashMap<String, Vec<(&'static str, Form)>> = HashMap::new();
        for (&base, v) in &by_base {
            for (word, form) in [
                (&v.base, Form::Base),
                (&v.s3, Form::S3),
                (&v.past, Form::Past),
                (&v.pp, Form::Participle),
            ] {
                let e = by_form.entry(word.clone()).or_default();
                if !e.contains(&(base, form)) {
                    e.push((base, form));
                }
            }
        }
        Tables { by_base, by_form }
    })
}

pub fn lookup(base: &str) -> Option<&'static Verb> {
    tables().by_base.get(base)
}

/// The verbs and forms a lower-case word can be.
pub fn forms(word: &str) -> &'static [(&'static str, Form)] {
    tables().by_form.get(word).map_or(&[], |v| v.as_slice())
}

pub fn is_form(word: &str, form: Form) -> bool {
    forms(word).iter().any(|&(_, f)| f == form)
}

/// The verb whose base form is `word`, if `word` is a base form and not
/// also some other verb's inflected form.
pub fn base_verb(word: &str) -> Option<&'static Verb> {
    let f = forms(word);
    if f.is_empty()
        || !f
            .iter()
            .all(|&(b, form)| b == word && (form == Form::Base || form == Form::Participle))
    {
        return None;
    }
    lookup(word)
}

/// The verb for which `word` is the third-person singular, if unambiguous.
pub fn s3_verb(word: &str) -> Option<&'static Verb> {
    let f = forms(word);
    let mut it = f.iter().filter(|&&(_, form)| form == Form::S3);
    let (base, _) = it.next()?;
    if it.next().is_some() || f.iter().any(|&(b, form)| form != Form::S3 && b != *base) {
        return None;
    }
    lookup(base)
}

/// The verb for which `word` is the simple past (and not the base form).
pub fn past_verb(word: &str) -> Option<&'static Verb> {
    let f = forms(word);
    let base = f.iter().find(|&&(_, form)| form == Form::Past)?.0;
    if f.iter()
        .any(|&(b, form)| b != base || form == Form::Base || form == Form::S3)
    {
        return None;
    }
    lookup(base)
}

/// Irregular simple past forms that are not the participle ("went", not
/// "gone"), minus words with another common use as noun or adjective.
pub fn wrong_participle(word: &str) -> Option<&'static Verb> {
    // rose (flower), fell, bit (a bit), lay, bore, ground, found are left
    // out on purpose; "saw" is handled with extra context by the caller.
    const SKIP: &[&str] = &[
        "rose", "fell", "bit", "lay", "bore", "ground", "found", "beat", "shone",
    ];
    if SKIP.contains(&word) {
        return None;
    }
    let v = past_verb(word)?;
    (v.past != v.pp && IRREGULAR.iter().any(|&(b, _, _)| b == v.base)).then_some(v)
}

pub const SUBJECT_PRONOUNS: &[&str] = &["i", "you", "he", "she", "it", "we", "they"];

pub const INDEFINITE_SINGULAR: &[&str] = &[
    "everyone",
    "everybody",
    "someone",
    "somebody",
    "anyone",
    "anybody",
    "nobody",
    "everything",
    "something",
];

/// Words between a subject and its verb that do not change agreement.
pub const ADVERBS: &[&str] = &[
    "always",
    "usually",
    "often",
    "sometimes",
    "never",
    "really",
    "also",
    "just",
    "still",
    "rarely",
    "seldom",
    "normally",
    "generally",
    "actually",
    "even",
    "ever",
    "already",
    "recently",
    "finally",
    "not",
    "probably",
    "definitely",
];

/// Cues that a sentence is about the past or the future, making a bare
/// verb ("she go") ambiguous between tenses.
pub const TENSE_CUES: &[&str] = &[
    "yesterday",
    "ago",
    "last",
    "earlier",
    "previously",
    "before",
    "once",
    "was",
    "were",
    "did",
    "had",
    "tomorrow",
    "tonight",
    "later",
    "soon",
    "next",
    "will",
    "gonna",
    "someday",
    "eventually",
    "would",
    "used",
];

/// Cues of a habit in the present.
#[allow(dead_code)]
pub const HABIT_CUES: &[&str] = &[
    "every",
    "always",
    "usually",
    "often",
    "sometimes",
    "never",
    "normally",
    "generally",
    "daily",
    "each",
];

pub const NUMBER_WORDS: &[&str] = &[
    "zero",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "ten",
    "eleven",
    "twelve",
    "thirteen",
    "fourteen",
    "fifteen",
    "sixteen",
    "seventeen",
    "eighteen",
    "nineteen",
    "twenty",
    "thirty",
    "forty",
    "fifty",
    "sixty",
    "seventy",
    "eighty",
    "ninety",
    "hundred",
    "thousand",
    "million",
    "billion",
    "trillion",
    "dozen",
    "half",
    "once",
    "twice",
    "first",
    "second",
    "third",
    "fourth",
    "fifth",
    "sixth",
    "seventh",
    "eighth",
    "ninth",
    "tenth",
    "eleventh",
    "twelfth",
    "twentieth",
    "hundredth",
    "thousandth",
];

pub const NEGATIONS: &[&str] = &[
    "no", "not", "never", "none", "nothing", "nobody", "nowhere", "neither", "nor", "cannot",
];

/// Spoken without an apostrophe, these are not words; the contraction is
/// certain. ("cant" and "wont" are real words and need context.)
pub const CONTRACTIONS: &[(&str, &str)] = &[
    ("aint", "ain't"),
    ("arent", "aren't"),
    ("cant", "can't"),
    ("couldnt", "couldn't"),
    ("couldve", "could've"),
    ("didnt", "didn't"),
    ("doesnt", "doesn't"),
    ("dont", "don't"),
    ("hadnt", "hadn't"),
    ("hasnt", "hasn't"),
    ("havent", "haven't"),
    ("hes", "he's"),
    ("im", "I'm"),
    ("isnt", "isn't"),
    ("itll", "it'll"),
    ("ive", "I've"),
    ("mightve", "might've"),
    ("mustnt", "mustn't"),
    ("mustve", "must've"),
    ("neednt", "needn't"),
    ("shes", "she's"),
    ("shouldnt", "shouldn't"),
    ("shouldve", "should've"),
    ("thats", "that's"),
    ("theres", "there's"),
    ("theyll", "they'll"),
    ("theyre", "they're"),
    ("theyve", "they've"),
    ("wasnt", "wasn't"),
    ("werent", "weren't"),
    ("weve", "we've"),
    ("whats", "what's"),
    ("wont", "won't"),
    ("wouldnt", "wouldn't"),
    ("wouldve", "would've"),
    ("yall", "y'all"),
    ("youll", "you'll"),
    ("youre", "you're"),
    ("youve", "you've"),
];

pub fn contraction(word: &str) -> Option<&'static str> {
    CONTRACTIONS
        .binary_search_by(|(k, _)| k.cmp(&word))
        .ok()
        .map(|i| CONTRACTIONS[i].1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_are_sorted_and_forms_derive() {
        assert!(CONTRACTIONS.windows(2).all(|w| w[0].0 < w[1].0));
        assert_eq!(lookup("try").unwrap().s3, "tries");
        assert_eq!(lookup("watch").unwrap().s3, "watches");
        assert_eq!(lookup("stop").unwrap().past, "stopped");
        assert_eq!(lookup("go").unwrap().s3, "goes");
        assert_eq!(wrong_participle("went").unwrap().pp, "gone");
        assert!(wrong_participle("left").is_none());
        assert!(wrong_participle("rose").is_none());
        assert_eq!(base_verb("walk").unwrap().s3, "walks");
        assert!(base_verb("walks").is_none());
        assert_eq!(s3_verb("goes").unwrap().base, "go");
        assert_eq!(past_verb("saw").unwrap().base, "see");
        assert!(past_verb("read").is_none());
        assert!(past_equals_base("cut"));
    }
}
