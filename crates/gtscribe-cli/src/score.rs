//! `gtscribe score`: word error rate of bench results against references.
//!
//! Both sides are normalized before comparison (case, punctuation, numbers
//! written as digits, a few spelling variants), because the recognizer
//! formats text differently from read-speech references.

use std::collections::{BTreeMap, HashMap};

const ONES: [&str; 20] = [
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
];
const TENS: [&str; 8] = [
    "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
];

fn number_words(n: u64, out: &mut Vec<String>) {
    match n {
        0..=19 => out.push(ONES[n as usize].into()),
        20..=99 => {
            out.push(TENS[(n / 10 - 2) as usize].into());
            if n % 10 != 0 {
                out.push(ONES[(n % 10) as usize].into());
            }
        }
        100..=999 => {
            out.push(ONES[(n / 100) as usize].into());
            out.push("hundred".into());
            if n % 100 != 0 {
                number_words(n % 100, out);
            }
        }
        1000..=999_999 => {
            number_words(n / 1000, out);
            out.push("thousand".into());
            if n % 1000 != 0 {
                number_words(n % 1000, out);
            }
        }
        _ => out.push(n.to_string()),
    }
}

fn variant(word: &str) -> Option<&'static str> {
    Some(match word {
        "ok" => "okay",
        "mr" => "mister",
        "mrs" => "missus",
        "dr" => "doctor",
        "st" => "saint",
        "&" => "and",
        "%" => "percent",
        "1st" => "first",
        "2nd" => "second",
        "3rd" => "third",
        "4th" => "fourth",
        "5th" => "fifth",
        "6th" => "sixth",
        "7th" => "seventh",
        "8th" => "eighth",
        "9th" => "ninth",
        "10th" => "tenth",
        _ => return None,
    })
}

/// Lower-case word list with punctuation removed and digits spelled out.
/// Marks and joiners that belong to the word they stand in although they
/// are not letters: accents written as separate characters, the vowel and
/// joining signs of Arabic, Hebrew, Thai and the Indic scripts (the virama
/// in "हिन्दी" would otherwise cut the word in two).
fn joins(c: char) -> bool {
    matches!(c as u32,
        0x0300..=0x036F | 0x0483..=0x0489 | 0x0591..=0x05BD | 0x05BF | 0x05C1..=0x05C2 | 0x05C4..=0x05C5 | 0x05C7
        | 0x0610..=0x061A | 0x064B..=0x065F | 0x0670 | 0x06D6..=0x06DC | 0x06DF..=0x06E4 | 0x06E7..=0x06E8
        | 0x06EA..=0x06ED | 0x0E31 | 0x0E34..=0x0E3A | 0x0E47..=0x0E4E | 0x0EB1 | 0x0EB4..=0x0EBC
        | 0x0EC8..=0x0ECD | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x200C..=0x200D | 0x20D0..=0x20FF
        | 0xFE20..=0xFE2F)
        // Indic blocks: everything but the danda marks, which end sentences.
        || matches!(c as u32, 0x0900..=0x0DFF | 0x1000..=0x109F | 0x1780..=0x17D3) && !matches!(c as u32, 0x0964 | 0x0965 | 0x0970 | 0x104A..=0x104F)
}

/// Spelling differences that are not recognition errors, removed on both
/// sides with `--fold`. Arabic: short-vowel marks and the lengthening
/// stroke dropped, the forms of alef written as plain alef, final ة as ه
/// and ى as ي (the recognizer writes "المائيه" where a reference has
/// "المائية"). Hindi: the dot under a letter that marks a borrowed sound
/// is dropped ("ज़्यादा" and "ज्यादा"). Latin and Cyrillic: an accent
/// written as a separate character is dropped, and ё is written е.
pub fn fold(word: &str) -> String {
    word.chars()
        .filter_map(|c| match c {
            '\u{064B}'..='\u{065F}'
            | '\u{0670}'
            | '\u{0640}'
            | '\u{0300}'..='\u{036F}'
            | '\u{093C}' => None,
            'أ' | 'إ' | 'آ' | 'ٱ' => Some('ا'),
            'ة' => Some('ه'),
            'ى' => Some('ي'),
            'ё' => Some('е'),
            c => Some(c),
        })
        .collect()
}

/// The text without what stands in round brackets (ASCII or full-width):
/// some references repeat a name in another script there ("摩尔多瓦
/// (Moldova)"), which nobody reads out.
pub fn without_brackets(text: &str) -> String {
    let mut depth = 0u32;
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '(' | '（' => depth += 1,
            ')' | '）' => depth = depth.saturating_sub(1),
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out
}

/// How the words of a transcript are compared.
#[derive(Default, Clone, Copy)]
pub struct Compare {
    /// Nothing English: see [`normalize_plain`].
    pub plain: bool,
    /// Leave out what the reference has in round brackets.
    pub no_brackets: bool,
    /// Count every number, written in digits or in this language's
    /// words, as one token (see `numbers.rs`).
    pub numbers: Option<&'static str>,
    /// Apply [`fold`] to every word.
    pub fold: bool,
    /// Compare characters instead of words (character error rate): for
    /// languages written without spaces, and to leave out differences in
    /// where words are divided.
    pub chars: bool,
}

impl Compare {
    pub fn apply(&self, words: Vec<String>) -> Vec<String> {
        let words = match self.numbers {
            Some(language) => crate::numbers::collapse(language, words),
            None => words,
        };
        let words: Vec<String> = if self.fold {
            words
                .iter()
                .map(|w| fold(w))
                .filter(|w| !w.is_empty())
                .collect()
        } else {
            words
        };
        if self.chars {
            words
                .iter()
                .flat_map(|w| w.chars())
                .map(String::from)
                .collect()
        } else {
            words
        }
    }
}

pub fn normalize(text: &str) -> Vec<String> {
    normalize_with(text, false)
}

/// As [`normalize`]; with `years`, four-digit numbers from 1100 to 2099 are
/// read the way years are spoken ("eighteen forty eight").
pub fn normalize_with(text: &str, years: bool) -> Vec<String> {
    words_of(text, years, true)
}

/// As [`normalize`] without anything English: digits stay digits and no
/// abbreviation or spelling variant is rewritten. For other languages,
/// where "2" is not "two".
pub fn normalize_plain(text: &str) -> Vec<String> {
    words_of(text, false, false)
}

fn words_of(text: &str, years: bool, english: bool) -> Vec<String> {
    let lower = text
        .to_lowercase()
        .replace('\u{2019}', "'")
        .replace('-', " ");
    let chars: Vec<char> = lower.chars().collect();
    // Drop thousands separators: 1,234 -> 1234.
    let mut clean = String::with_capacity(lower.len());
    for (i, &c) in chars.iter().enumerate() {
        let sep = c == ','
            && i > 0
            && chars[i - 1].is_ascii_digit()
            && chars
                .get(i + 1..i + 4)
                .is_some_and(|d| d.len() == 3 && d.iter().all(char::is_ascii_digit));
        if !sep {
            clean.push(c);
        }
    }
    let mut words = Vec::new();
    let mut token = String::new();
    let flush = |token: &mut String, words: &mut Vec<String>| {
        let t = token.trim_matches('\'');
        if !t.is_empty() {
            if !english {
                words.push(t.to_owned());
            } else if let Some(v) = variant(t) {
                words.push(v.into());
            } else if t.bytes().all(|b| b.is_ascii_digit()) && t.len() <= 9 {
                let n: u64 = t.parse().unwrap_or(0);
                if years
                    && t.len() == 4
                    && (1100..=2099).contains(&n)
                    && !(2000..=2009).contains(&n)
                {
                    number_words(n / 100, words);
                    match n % 100 {
                        0 => words.push("hundred".into()),
                        r @ 1..=9 => {
                            words.push("oh".into());
                            number_words(r, words);
                        }
                        r => number_words(r, words),
                    }
                } else {
                    number_words(n, words);
                }
            } else {
                words.push(t.to_owned());
            }
        }
        token.clear();
    };
    for c in clean.chars() {
        if c.is_alphanumeric() || c == '\'' || joins(c) {
            token.push(c);
        } else {
            flush(&mut token, &mut words);
            if english && (c == '&' || c == '%') {
                words.push(variant(&c.to_string()).unwrap().into());
            }
        }
    }
    flush(&mut token, &mut words);
    words
}

#[derive(Default, Clone, Copy)]
pub struct Counts {
    pub words: usize,
    pub subs: usize,
    pub dels: usize,
    pub ins: usize,
    pub clips: usize,
    pub exact: usize,
}

impl Counts {
    pub fn wer(&self) -> f64 {
        100.0 * (self.subs + self.dels + self.ins) as f64 / self.words.max(1) as f64
    }
}

/// Minimum-edit alignment. Returns (subs, dels, ins) and the differing pairs
/// as (reference word, recognized word), with "" for a missing side.
pub fn align(reference: &[String], hyp: &[String]) -> (usize, usize, usize, Vec<(String, String)>) {
    let (n, m) = (reference.len(), hyp.len());
    let w = m + 1;
    let mut cost = vec![0u32; (n + 1) * w];
    for (j, c) in cost.iter_mut().take(w).enumerate() {
        *c = j as u32;
    }
    for i in 1..=n {
        cost[i * w] = i as u32;
        for j in 1..=m {
            let sub = cost[(i - 1) * w + j - 1] + u32::from(reference[i - 1] != hyp[j - 1]);
            cost[i * w + j] = sub
                .min(cost[(i - 1) * w + j] + 1)
                .min(cost[i * w + j - 1] + 1);
        }
    }
    let (mut i, mut j) = (n, m);
    let (mut s, mut d, mut ins) = (0, 0, 0);
    let mut pairs = Vec::new();
    while i > 0 || j > 0 {
        let here = cost[i * w + j];
        if i > 0
            && j > 0
            && here == cost[(i - 1) * w + j - 1] + u32::from(reference[i - 1] != hyp[j - 1])
        {
            if reference[i - 1] != hyp[j - 1] {
                s += 1;
                pairs.push((reference[i - 1].clone(), hyp[j - 1].clone()));
            }
            i -= 1;
            j -= 1;
        } else if i > 0 && here == cost[(i - 1) * w + j] + 1 {
            d += 1;
            pairs.push((reference[i - 1].clone(), String::new()));
            i -= 1;
        } else {
            ins += 1;
            pairs.push((String::new(), hyp[j - 1].clone()));
            j -= 1;
        }
    }
    (s, d, ins, pairs)
}

pub struct ScoreArgs {
    pub manifest: String,
    pub results: String,
    pub by: Option<String>,
    pub worst: usize,
    pub confusions: usize,
    pub compare: Compare,
}

fn median(v: &mut [f64]) -> f64 {
    if v.is_empty() {
        return f64::NAN;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    v[v.len() / 2]
}

fn percentile(v: &[f64], p: f64) -> f64 {
    if v.is_empty() {
        return f64::NAN;
    }
    v[((v.len() - 1) as f64 * p).round() as usize]
}

pub fn score(args: &ScoreArgs) -> Result<String, String> {
    use std::fmt::Write;
    let manifest =
        std::fs::read_to_string(&args.manifest).map_err(|e| format!("{}: {e}", args.manifest))?;
    let mut refs: HashMap<&str, (&str, &str)> = HashMap::new();
    for line in manifest.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() >= 3 {
            refs.insert(f[0], (f[2], f.get(3).copied().unwrap_or("")));
        }
    }
    let results =
        std::fs::read_to_string(&args.results).map_err(|e| format!("{}: {e}", args.results))?;
    // The latest run of a clip wins.
    let mut latest: BTreeMap<String, serde_json::Value> = BTreeMap::new();
    for line in results.lines().filter(|l| !l.trim().is_empty()) {
        let v: serde_json::Value =
            serde_json::from_str(line).map_err(|e| format!("bad result line: {e}"))?;
        if let Some(id) = v["id"].as_str() {
            latest.insert(id.to_owned(), v);
        }
    }

    let mut groups: BTreeMap<String, Counts> = BTreeMap::new();
    let mut confusions: HashMap<(String, String), usize> = HashMap::new();
    let mut rows: Vec<(f64, String, String, String)> = Vec::new();
    let mut failed = Vec::new();
    let (mut speed, mut first, mut tail) = (Vec::new(), Vec::new(), Vec::new());
    let mut lags: Vec<f64> = Vec::new();
    let mut audio = 0.0;
    for (id, v) in &latest {
        let Some(&(reference, tag)) = refs.get(id.as_str()) else {
            continue;
        };
        if let Some(e) = v["error"].as_str() {
            failed.push(format!("{id}: {e}"));
            continue;
        }
        let text = v["text"].as_str().unwrap_or("");
        // A written number can be read two ways; score the reading that
        // matches the reference better.
        let cmp = args.compare;
        let words = |t: &str| {
            if cmp.plain {
                normalize_plain(t)
            } else {
                normalize(t)
            }
        };
        let unbracketed;
        let reference: &str = if cmp.no_brackets {
            unbracketed = without_brackets(reference);
            &unbracketed
        } else {
            reference
        };
        let r = cmp.apply(words(reference));
        let plain = align(&r, &cmp.apply(words(text)));
        let as_years = if cmp.plain {
            (usize::MAX / 4, 0, 0, Vec::new())
        } else {
            align(&r, &cmp.apply(normalize_with(text, true)))
        };
        let (s, d, i, pairs) = if as_years.0 + as_years.1 + as_years.2 < plain.0 + plain.1 + plain.2
        {
            as_years
        } else {
            plain
        };
        for p in pairs {
            *confusions.entry(p).or_default() += 1;
        }
        let seconds = v["audio_s"].as_f64().unwrap_or(0.0);
        let took = v["took_s"].as_f64().unwrap_or(0.0);
        audio += seconds;
        if took > 0.0 {
            speed.push(seconds / took);
            tail.push(took - seconds);
        }
        if let Some(f) = v["first_partial_s"].as_f64() {
            first.push(f);
        }
        // How far each partial is behind the audio it covers: when it
        // arrived, counted from the first audio sent, minus how far into the
        // audio it reaches (`bench --paced --partials`).
        if let (Some(started), Some(list)) =
            (v["audio_start_s"].as_f64(), v["partial_times"].as_array())
        {
            for p in list {
                if let (Some(t), Some(reach)) = (p[0].as_f64(), p[2].as_f64()) {
                    lags.push(t - started - reach);
                }
            }
        }
        let key = match args.by.as_deref() {
            Some("speaker") => id.split('-').next().unwrap_or("").to_owned(),
            Some("tag") => tag.to_owned(),
            Some("length") => if seconds < 5.0 {
                "<5s"
            } else if seconds < 15.0 {
                "5-15s"
            } else {
                ">15s"
            }
            .to_owned(),
            // The service's own confidence (`bench --segments`), weighted by
            // segment length: does it tell good results from bad ones?
            Some("confidence") => {
                let (mut sum, mut words) = (0.0, 0usize);
                for s in v["segments"].as_array().map(Vec::as_slice).unwrap_or(&[]) {
                    if let (Some(c), Some(t)) = (s["confidence"].as_f64(), s["text"].as_str()) {
                        let n = t.split_whitespace().count();
                        sum += c * n as f64;
                        words += n;
                    }
                }
                match (words > 0).then(|| sum / words as f64) {
                    None => "confidence unknown",
                    Some(c) if c >= 0.97 => "confidence 0.97 and up",
                    Some(c) if c >= 0.95 => "confidence 0.95-0.97",
                    Some(c) if c >= 0.92 => "confidence 0.92-0.95",
                    Some(c) if c >= 0.88 => "confidence 0.88-0.92",
                    Some(_) => "confidence below 0.88",
                }
                .to_owned()
            }
            _ => String::new(),
        };
        for name in [key.as_str(), "all"] {
            if name.is_empty() {
                continue;
            }
            let g = groups.entry(name.to_owned()).or_default();
            g.words += r.len();
            g.subs += s;
            g.dels += d;
            g.ins += i;
            g.clips += 1;
            g.exact += usize::from(s + d + i == 0);
        }
        rows.push((
            (s + d + i) as f64 / r.len().max(1) as f64,
            id.clone(),
            reference.to_lowercase(),
            text.to_owned(),
        ));
    }

    let mut out = String::new();
    let _ = writeln!(
        out,
        "{:<12} {:>6} {:>8} {:>7} {:>6} {:>6} {:>6} {:>7}",
        "group",
        "clips",
        if args.compare.chars { "chars" } else { "words" },
        if args.compare.chars { "CER%" } else { "WER%" },
        "sub",
        "del",
        "ins",
        "exact%"
    );
    let mut names: Vec<&String> = groups.keys().collect();
    names.sort_by_key(|n| (n.as_str() == "all", n.to_string()));
    for name in names {
        let g = groups[name];
        let _ = writeln!(
            out,
            "{:<12} {:>6} {:>8} {:>7.2} {:>6} {:>6} {:>6} {:>7.1}",
            name,
            g.clips,
            g.words,
            g.wer(),
            g.subs,
            g.dels,
            g.ins,
            100.0 * g.exact as f64 / g.clips.max(1) as f64
        );
    }
    let missing = refs.keys().filter(|k| !latest.contains_key(**k)).count();
    first.sort_by(|a, b| a.total_cmp(b));
    let _ = writeln!(
        out,
        "\nclips ok {}, failed {}, not run {}; audio {:.2} h; median speed {:.1}x realtime",
        rows.len(),
        failed.len(),
        missing,
        audio / 3600.0,
        median(&mut speed)
    );
    if !first.is_empty() {
        let _ = writeln!(
            out,
            "first partial after start: median {:.2} s, p90 {:.2} s, max {:.2} s",
            percentile(&first, 0.5),
            percentile(&first, 0.9),
            percentile(&first, 1.0)
        );
    }
    // Real-time runs only: sent faster, a partial arrives before its audio
    // "happened" and the difference is negative.
    lags.sort_by(|a, b| a.total_cmp(b));
    if !lags.is_empty() && percentile(&lags, 0.1) >= 0.0 {
        let _ = writeln!(
            out,
            "partial results behind the audio they cover: median {:.2} s, p90 {:.2} s, max {:.2} s ({} partials)",
            percentile(&lags, 0.5), percentile(&lags, 0.9), percentile(&lags, 1.0), lags.len()
        );
    }
    // Only meaningful for real-time (paced) runs, where a session cannot
    // finish before its audio does.
    let mut after: Vec<f64> = tail.iter().copied().filter(|t| *t >= 0.0).collect();
    if !after.is_empty() && after.len() * 10 >= tail.len() * 9 {
        after.sort_by(|a, b| a.total_cmp(b));
        let _ = writeln!(
            out,
            "final result after the end of audio: median {:.2} s, p90 {:.2} s, max {:.2} s",
            percentile(&after, 0.5),
            percentile(&after, 0.9),
            percentile(&after, 1.0)
        );
    }
    for f in failed.iter().take(20) {
        let _ = writeln!(out, "FAILED {f}");
    }
    if args.confusions > 0 {
        let mut c: Vec<_> = confusions.into_iter().collect();
        c.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        let _ = writeln!(out, "\nmost common differences (reference -> recognized):");
        for ((a, b), n) in c.into_iter().take(args.confusions) {
            let show = |s: &str| {
                if s.is_empty() {
                    "(nothing)".to_owned()
                } else {
                    s.to_owned()
                }
            };
            let _ = writeln!(out, "{n:>5}  {} -> {}", show(&a), show(&b));
        }
    }
    rows.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    for (wer, id, reference, text) in rows.iter().take(args.worst) {
        let _ = writeln!(
            out,
            "\n{id}  WER {:.0}%\n  ref: {reference}\n  got: {text}",
            100.0 * wer
        );
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(s: &str) -> String {
        normalize(s).join(" ")
    }

    #[test]
    fn normalization() {
        assert_eq!(n("Hello, World!"), "hello world");
        assert_eq!(
            n("it's the 2nd of 12 well-known items"),
            "it's the second of twelve well known items"
        );
        assert_eq!(
            n("1,234 and 305"),
            "one thousand two hundred thirty four and three hundred five"
        );
        assert_eq!(
            n("Mr. Smith & Dr. Jones 50%"),
            "mister smith and doctor jones fifty percent"
        );
        assert_eq!(n("'quoted' don\u{2019}t"), "quoted don't");
        assert_eq!(n("TWENTY ONE"), n("21"));
        assert_eq!(normalize_with("in 1848 and 1900 and 1905 and 2005", true).join(" "),
            "in eighteen forty eight and nineteen hundred and nineteen oh five and two thousand five");
        assert_eq!(n(""), "");
    }

    #[test]
    fn marks_stay_inside_words() {
        assert_eq!(normalize("हिन्दी में क्या है।"), ["हिन्दी", "में", "क्या", "है"]);
        assert_eq!(normalize("مُحَمَّد، قال"), ["مُحَمَّد", "قال"]);
        assert_eq!(normalize("cafe\u{301} noir"), ["cafe\u{301}", "noir"]);
        assert_eq!(normalize("ภาษาไทย ดีมาก"), ["ภาษาไทย", "ดีมาก"]);
    }

    #[test]
    fn folding_and_characters() {
        assert_eq!(fold("المائية"), fold("المائيه"));
        assert_eq!(fold("إلى"), "الي");
        assert_eq!(fold("مُحَمَّد"), "محمد");
        assert_eq!(fold("cafe\u{301}"), "cafe");
        assert_eq!(fold("ещё"), "еще");
        assert_eq!(fold("ज़्यादा"), "ज्यादा");
        assert_eq!(
            normalize_plain("Dr. 2 & 1767年, 1,234"),
            ["dr", "2", "1767年", "1234"]
        );
        assert_eq!(normalize("2"), ["two"]);
        assert_eq!(
            without_brackets("摩尔多瓦 (Moldova) 的（x）主要) a (b (c) d) e"),
            "摩尔多瓦  的主要 a  e"
        );
        assert_eq!(fold("word"), "word");
        let chars = Compare {
            plain: false,
            fold: false,
            chars: true,
            ..Compare::default()
        };
        assert_eq!(chars.apply(normalize("ab c")), ["a", "b", "c"]);
        // Word division does not count when characters are compared.
        let (s, d, i, _) = align(
            &chars.apply(normalize("zee spiegel")),
            &chars.apply(normalize("zeespiegel")),
        );
        assert_eq!((s, d, i), (0, 0, 0));
        let both = Compare {
            plain: true,
            fold: true,
            chars: true,
            ..Compare::default()
        };
        assert_eq!(both.apply(normalize("ة ى")), ["ه", "ي"]);
    }

    #[test]
    fn alignment_counts() {
        let w = |s: &str| normalize(s);
        let (s, d, i, pairs) = align(&w("the cat sat on the mat"), &w("the cat sat on the mat"));
        assert_eq!((s, d, i, pairs.len()), (0, 0, 0, 0));
        let (s, d, i, pairs) = align(&w("the cat sat on the mat"), &w("the bat sat on mat"));
        assert_eq!((s, d, i), (1, 1, 0));
        assert!(pairs.contains(&("cat".into(), "bat".into())));
        let (s, d, i, _) = align(&w("the cat sat"), &w("the cat sat today"));
        assert_eq!((s, d, i), (0, 0, 1));
        let (s, d, i, _) = align(&w("a b c"), &w(""));
        assert_eq!((s, d, i), (0, 3, 0));
        let (s, d, i, _) = align(&w(""), &w("a b"));
        assert_eq!((s, d, i), (0, 0, 2));
    }
}
