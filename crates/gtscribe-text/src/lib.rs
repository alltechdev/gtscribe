//! Deterministic text formatting for recognized speech.
//!
//! Nothing here changes which words were recognized: it capitalizes sentence
//! starts and the pronoun "I", optionally turns spoken commands ("comma",
//! "new line") into symbols, and leaves protected spans (inline code, URLs,
//! email addresses, decimals) untouched. It is cheap enough to run on every
//! partial result.

/// Formatting switches.
#[derive(Clone, Copy, Debug)]
pub struct Format {
    /// Convert spoken commands such as "comma" and "new line".
    pub commands: bool,
    /// Return the text untouched (for identifiers, codes, passwords).
    pub identifier: bool,
    /// Whether the text begins a sentence.
    pub sentence_start: bool,
}

impl Default for Format {
    fn default() -> Self {
        Format {
            commands: false,
            identifier: false,
            sentence_start: true,
        }
    }
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn is_space(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

/// Case-insensitive comparison against an ASCII lower-case pattern letter.
fn same_letter(c: char, pattern: char) -> bool {
    if c.is_ascii() {
        return c.to_ascii_lowercase() == pattern;
    }
    matches!(
        (c, pattern),
        ('\u{130}' | '\u{131}', 'i') | ('\u{17f}', 's') | ('\u{212a}', 'k')
    )
}

fn starts_with_ci(text: &[char], at: usize, pattern: &str) -> bool {
    let mut i = at;
    for p in pattern.chars() {
        match text.get(i) {
            Some(&c) if same_letter(c, p) => i += 1,
            _ => return false,
        }
    }
    true
}

/// End of the protected span starting exactly at `i`, if any.
fn protected_at(t: &[char], i: usize) -> Option<usize> {
    let n = t.len();
    // Inline code: `...`
    if t[i] == '`' {
        if let Some(close) = t[i + 1..].iter().position(|&c| c == '`') {
            return Some(i + 1 + close + 1);
        }
    }
    // URL: http://, https:// or www. followed by non-space characters.
    for prefix in ["http://", "https://", "www."] {
        if starts_with_ci(t, i, prefix) {
            let start = i + prefix.len();
            let mut end = start;
            while end < n && !is_space(t[end]) {
                end += 1;
            }
            if end > start {
                return Some(end);
            }
        }
    }
    // Email: local@domain.tld
    let local = |c: char| is_word(c) || matches!(c, '.' | '+' | '-');
    let mut at = i;
    while at < n && local(t[at]) {
        at += 1;
    }
    if at > i && at < n && t[at] == '@' {
        let dom_start = at + 1;
        let mut dom_end = dom_start;
        while dom_end < n && (is_word(t[dom_end]) || matches!(t[dom_end], '.' | '-')) {
            dom_end += 1;
        }
        // Rightmost dot that has a non-empty name before it and a label after it.
        let mut dot = dom_end;
        while dot > dom_start {
            dot -= 1;
            if t[dot] == '.' && dot > dom_start {
                let mut end = dot + 1;
                while end < dom_end && (is_word(t[end]) || t[end] == '-') {
                    end += 1;
                }
                if end > dot + 1 {
                    return Some(end);
                }
            }
        }
    }
    // Decimal number: digits, '.' or ',', digits, bounded by non-word characters.
    if t[i].is_ascii_digit() && (i == 0 || !is_word(t[i - 1])) {
        let mut j = i;
        while j < n && t[j].is_ascii_digit() {
            j += 1;
        }
        if j < n && matches!(t[j], '.' | ',') {
            let mut k = j + 1;
            while k < n && t[k].is_ascii_digit() {
                k += 1;
            }
            if k > j + 1 && (k == n || !is_word(t[k])) {
                return Some(k);
            }
        }
    }
    None
}

/// Non-overlapping protected spans as (start, end) character indices.
fn protected_spans(t: &[char]) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut i = 0;
    while i < t.len() {
        match protected_at(t, i) {
            Some(end) => {
                spans.push((i, end));
                i = end;
            }
            None => i += 1,
        }
    }
    spans
}

/// True if `text` contains inline code, a URL, an email address or a decimal.
pub fn has_protected_span(text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    !protected_spans(&chars).is_empty()
}

const ABBREVIATIONS: [&str; 18] = [
    "mr", "mrs", "ms", "dr", "prof", "sr", "jr", "st", "vs", "etc", "inc", "corp", "dept", "fig",
    "e.g", "i.e", "a.m", "p.m",
];

/// `(?:[A-Za-z]\.)+[A-Za-z]` or a single capital letter.
fn is_initialism(prior: &[char]) -> bool {
    if prior.len() == 1 {
        return prior[0].is_ascii_uppercase();
    }
    prior.len() >= 3
        && prior.len() % 2 == 1
        && prior.iter().enumerate().all(|(i, &c)| {
            if i % 2 == 0 {
                c.is_ascii_alphabetic()
            } else {
                c == '.'
            }
        })
}

fn push_title(out: &mut String, c: char, dotted: bool) {
    if dotted && c == 'i' {
        out.push('İ');
        return;
    }
    // Titlecase: the digraph letters have their own form.
    let special = match c {
        'ǆ' | 'Ǆ' | 'ǅ' => Some('ǅ'),
        'ǉ' | 'Ǉ' | 'ǈ' => Some('ǈ'),
        'ǌ' | 'Ǌ' | 'ǋ' => Some('ǋ'),
        'ǳ' | 'Ǳ' | 'ǲ' => Some('ǲ'),
        _ => None,
    };
    if let Some(s) = special {
        out.push(s);
        return;
    }
    // Letters whose capital form is several characters (such as the German
    // sharp s) are left alone, so formatting can never alter a word.
    let mut upper = c.to_uppercase();
    match (upper.next(), upper.next()) {
        (Some(u), None) => out.push(u),
        _ => out.push(c),
    }
}

/// Replace the standalone pronoun "i" with "I" inside one unprotected piece.
fn fix_pronoun(piece: &[char], out: &mut String) {
    for (k, &c) in piece.iter().enumerate() {
        let standalone = c == 'i'
            && (k == 0 || !is_word(piece[k - 1]))
            && !piece.get(k + 1).is_some_and(|&n| is_word(n))
            && !(piece.get(k + 1) == Some(&'.')
                && piece.get(k + 2).is_some_and(|n| n.is_ascii_alphabetic()));
        out.push(if standalone { 'I' } else { c });
    }
}

fn capitalize(text: &[char], mut sentence_start: bool, capitals: Capitals) -> String {
    let spans = protected_spans(text);
    let mut span = spans.iter().peekable();
    let mut first = String::with_capacity(text.len() + 8);
    let mut i = 0;
    while i < text.len() {
        if let Some(&&(start, end)) = span.peek() {
            if start == i {
                first.extend(&text[start..end]);
                sentence_start = false;
                i = end;
                span.next();
                continue;
            }
        }
        let c = text[i];
        if c.is_alphabetic() {
            if sentence_start {
                push_title(&mut first, c, capitals == Capitals::Dotted);
            } else {
                first.push(c);
            }
            sentence_start = false;
        } else {
            first.push(c);
            if matches!(c, '\n' | '!') {
                sentence_start = true;
            } else if c == '?' {
                // Not the "?" inside a web address written without its
                // scheme ("example.com/page?id=3").
                if text.get(i + 1).is_none_or(|&n| !is_word(n)) {
                    sentence_start = true;
                }
            } else if c == '.' && text.get(i + 1).is_none_or(|&n| is_space(n)) {
                let mut begin = i;
                while begin > 0 && (is_word(text[begin - 1]) || text[begin - 1] == '.') {
                    begin -= 1;
                }
                let prior = &text[begin..i];
                let lower: String = prior.iter().collect::<String>().to_lowercase();
                if !(ABBREVIATIONS.contains(&lower.as_str()) || is_initialism(prior)) {
                    sentence_start = true;
                }
            } else if c.is_numeric() {
                sentence_start = false;
            }
        }
        i += 1;
    }
    if capitals != Capitals::English {
        return first;
    }
    // Capitalizing can change lengths, so find the protected spans again.
    let chars: Vec<char> = first.chars().collect();
    let mut out = String::with_capacity(first.len());
    let mut start = 0;
    for (a, b) in protected_spans(&chars) {
        fix_pronoun(&chars[start..a], &mut out);
        out.extend(&chars[a..b]);
        start = b;
    }
    fix_pronoun(&chars[start..], &mut out);
    out
}

/// Spoken command phrases, in matching priority order, and their symbols.
const COMMANDS: [(&[&str], &str); 13] = [
    (&["question", "mark"], "?"),
    (&["exclamation", "mark"], "!"),
    (&["exclamation", "point"], "!"),
    (&["new", "paragraph"], "\n\n"),
    (&["next", "paragraph"], "\n\n"),
    (&["new", "line"], "\n"),
    (&["next", "line"], "\n"),
    (&["newline"], "\n"),
    (&["full", "stop"], "."),
    (&["period"], "."),
    (&["comma"], ","),
    (&["semicolon"], ";"),
    (&["colon"], ":"),
];

fn skip_spaces(t: &[char], mut i: usize) -> Option<usize> {
    let start = i;
    while i < t.len() && is_space(t[i]) {
        i += 1;
    }
    (i > start).then_some(i)
}

/// Match a phrase (words separated by whitespace) at `i`; returns its end.
fn phrase_at(t: &[char], mut i: usize, words: &[&str]) -> Option<usize> {
    for (k, w) in words.iter().enumerate() {
        if k > 0 {
            i = skip_spaces(t, i)?;
        }
        if !starts_with_ci(t, i, w) {
            return None;
        }
        i += w.len();
    }
    Some(i)
}

/// A command at `i` that is not followed by a word character.
fn command_at(t: &[char], i: usize) -> Option<(usize, usize)> {
    COMMANDS.iter().enumerate().find_map(|(index, (words, _))| {
        let end = phrase_at(t, i, words)?;
        (!t.get(end).is_some_and(|&c| is_word(c))).then_some((index, end))
    })
}

fn substitute_commands(piece: &[char], out: &mut String) {
    let mut i = 0;
    while i < piece.len() {
        let boundary = i == 0 || !is_word(piece[i - 1]);
        if boundary {
            // "the word comma" inserts the literal phrase instead of the symbol.
            // The prefix itself must be spoken plainly (single space).
            let literal = ["the word", "the words", "the phrase"]
                .iter()
                .find_map(|prefix| {
                    if !starts_with_ci(piece, i, prefix) {
                        return None;
                    }
                    let after = skip_spaces(piece, i + prefix.len())?;
                    command_at(piece, after).map(|(_, end)| (after, end))
                });
            if let Some((start, end)) = literal {
                let phrase: String = piece[start..end].iter().collect();
                out.push_str(
                    &phrase
                        .split(is_space)
                        .filter(|w| !w.is_empty())
                        .collect::<Vec<_>>()
                        .join(" "),
                );
                i = end;
                if let Some(&p) = piece
                    .get(i)
                    .filter(|c| matches!(c, ',' | '.' | '!' | '?' | ';' | ':'))
                {
                    out.push(p);
                    i += 1;
                }
                continue;
            }
            if let Some((index, end)) = command_at(piece, i) {
                out.push_str(COMMANDS[index].1);
                i = end;
                // Punctuation the recognizer attached to the command word is dropped.
                if piece
                    .get(i)
                    .is_some_and(|c| matches!(c, ',' | '.' | '!' | '?' | ';' | ':'))
                {
                    i += 1;
                }
                continue;
            }
        }
        out.push(piece[i]);
        i += 1;
    }
}

fn tidy_after_commands(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let blank = |c: char| c == ' ' || c == '\t';
    // Remove spaces and tabs before punctuation.
    let mut pass = Vec::with_capacity(chars.len());
    let mut i = 0;
    while i < chars.len() {
        if blank(chars[i]) {
            let mut j = i;
            while j < chars.len() && blank(chars[j]) {
                j += 1;
            }
            if chars
                .get(j)
                .is_some_and(|c| matches!(c, ',' | '.' | ';' | ':' | '!' | '?'))
            {
                i = j;
                continue;
            }
        }
        pass.push(chars[i]);
        i += 1;
    }
    // Remove spaces and tabs around line breaks.
    let mut out: Vec<char> = Vec::with_capacity(pass.len());
    let mut i = 0;
    while i < pass.len() {
        if pass[i] == '\n' {
            while out.last().is_some_and(|&c| blank(c)) {
                out.pop();
            }
            out.push('\n');
            i += 1;
            while i < pass.len() && blank(pass[i]) {
                i += 1;
            }
        } else {
            out.push(pass[i]);
            i += 1;
        }
    }
    out.iter()
        .collect::<String>()
        .trim_matches(|c| c == ' ' || c == '\t')
        .to_owned()
}

/// Format recognized text. Safe to call on every partial hypothesis.
pub fn format(text: &str, options: Format) -> String {
    format_as(text, options, Capitals::English)
}

/// What capitals a language has beyond the first letter of a sentence.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Capitals {
    /// The pronoun "I" is written with a capital.
    English,
    /// The capital of "i" is "İ" (Turkish, Azerbaijani); a word "i" is
    /// left as it is.
    Dotted,
    /// Sentence starts only; a word "i" is left as it is.
    Plain,
}

impl Capitals {
    /// For a recognition locale such as "en_US", "tr-TR" or "pl".
    pub fn of_locale(locale: &str) -> Capitals {
        let language = locale.split(['_', '-']).next().unwrap_or("");
        match language.to_ascii_lowercase().as_str() {
            "en" | "" => Capitals::English,
            "tr" | "az" => Capitals::Dotted,
            _ => Capitals::Plain,
        }
    }
}

/// [`format`] for text in another language than English: a word "i" is
/// left as it is. It is "and" in Polish and "the" in Italian, and only in
/// English the pronoun that is written with a capital.
pub fn format_other_language(text: &str, options: Format) -> String {
    format_as(text, options, Capitals::Plain)
}

/// [`format`] with the capitals of the language that was spoken.
pub fn format_as(text: &str, options: Format, capitals: Capitals) -> String {
    if options.identifier || text.is_empty() {
        return text.to_owned();
    }
    let mut chars: Vec<char> = text.chars().collect();
    if options.commands {
        // Commands apply only outside protected spans.
        let mut replaced = String::with_capacity(text.len());
        let mut start = 0;
        for (a, b) in protected_spans(&chars) {
            substitute_commands(&chars[start..a], &mut replaced);
            replaced.extend(&chars[a..b]);
            start = b;
        }
        substitute_commands(&chars[start..], &mut replaced);
        chars = tidy_after_commands(&replaced).chars().collect();
    }
    capitalize(&chars, options.sentence_start, capitals)
}

/// The recognized words, lower-cased, ignoring punctuation and spacing.
/// Two texts with the same signature contain the same words in the same
/// order; used to verify that punctuation never alters recognition.
pub fn word_signature(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut words = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if !is_word(chars[i]) {
            i += 1;
            continue;
        }
        let start = i;
        while i < chars.len() && is_word(chars[i]) {
            i += 1;
        }
        // Apostrophes join word parts: don't, o'clock, rock'n'roll.
        while i + 1 < chars.len() && matches!(chars[i], '\'' | '\u{2019}') && is_word(chars[i + 1])
        {
            i += 1;
            while i < chars.len() && is_word(chars[i]) {
                i += 1;
            }
        }
        let word: String = chars[start..i].iter().collect();
        // The Turkish letters "ı" and "İ" count as "i": their capitals
        // and small letters cross over ("ılık" is written "Ilık" at a
        // sentence start), and a capital must not look like another word.
        words.push(
            word.to_lowercase()
                .replace('\u{2019}', "'")
                .replace('\u{307}', "")
                .replace('ı', "i"),
        );
    }
    words
}
