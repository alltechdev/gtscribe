//! Questions inside statements ("tell me what you think", "I am not sure
//! which one is better"). The model sees a few words around each gap; a
//! question word in the middle of a sentence looks to it like the start of
//! a question, so it tends to end the sentence before the word, or to put a
//! question mark after a sentence that only reports a question.
//!
//! Two corrections, each only where the words leave little doubt:
//!
//! - A sentence end between a verb that takes such a clause and the
//!   question word is removed when the model took the rest for a question
//!   ("I am not sure. Which one is better?" becomes one sentence), unless
//!   the speaker paused there or what follows is built as a real question
//!   ("I don't know. What do you think?").
//! - A question mark after a sentence that is built as a statement and holds
//!   such a clause becomes a full stop ("Tell me what you think.").

use crate::Mark;

const QUESTION_WORDS: &[&str] = &[
    "what", "where", "when", "why", "how", "which", "who", "whom", "whose", "whether", "if",
];

/// Words that open a question when they come first ("do you", "is it").
const AUXILIARIES: &[&str] = &[
    "is",
    "are",
    "was",
    "were",
    "am",
    "do",
    "does",
    "did",
    "can",
    "could",
    "will",
    "would",
    "should",
    "shall",
    "may",
    "might",
    "must",
    "have",
    "has",
    "had",
    "isn't",
    "aren't",
    "wasn't",
    "weren't",
    "don't",
    "doesn't",
    "didn't",
    "can't",
    "couldn't",
    "won't",
    "wouldn't",
    "shouldn't",
    "haven't",
    "hasn't",
    "hadn't",
    "what's",
    "where's",
    "who's",
    "how's",
    "when's",
    "why's",
];

/// Words that may stand before the real start of a sentence.
const OPENERS: &[&str] = &[
    "and", "but", "so", "well", "okay", "ok", "oh", "hey", "please", "now", "then", "also",
];

/// Verbs and phrases that take a clause opened by a question word.
const TAKES_CLAUSE: &[&str] = &[
    "ask",
    "asks",
    "asked",
    "asking",
    "tell",
    "tells",
    "told",
    "telling",
    "wonder",
    "wonders",
    "wondered",
    "wondering",
    "know",
    "knows",
    "knew",
    "knowing",
    "sure",
    "idea",
    "explain",
    "explains",
    "explained",
    "understand",
    "understands",
    "understood",
    "remember",
    "remembers",
    "remembered",
    "decide",
    "decides",
    "decided",
    "show",
    "shows",
    "showed",
    "learn",
    "learned",
    "see",
    "check",
    "matter",
    "forgot",
    "forget",
    "clear",
    "certain",
    "depends",
    "figure",
    "figured",
    "find",
    "found",
];

/// The surer ones: only after these is a sentence end taken back.
const SURELY_TAKES_CLAUSE: &[&str] = &[
    "ask",
    "asks",
    "asked",
    "asking",
    "tell",
    "tells",
    "told",
    "telling",
    "wonder",
    "wonders",
    "wondered",
    "wondering",
    "know",
    "knows",
    "knew",
    "sure",
    "idea",
    "explain",
    "explains",
    "explained",
    "understand",
    "understands",
    "understood",
    "remember",
    "remembers",
    "remembered",
    "figure",
    "figured",
];

/// Subjects that follow an auxiliary when a question is asked ("are they").
const SUBJECTS: &[&str] = &[
    "i", "you", "he", "she", "it", "we", "they", "there", "this", "that", "these", "those",
    "anyone", "anybody", "someone",
];

/// Words that may stand between such a verb and the question word.
const BETWEEN: &[&str] = &[
    "me", "us", "him", "her", "them", "you", "not", "out", "on", "about", "exactly",
];

fn lower(word: &str) -> String {
    word.trim_matches(|c: char| !c.is_alphanumeric())
        .to_lowercase()
        .replace('\u{2019}', "'")
}

fn is(list: &[&str], word: &str) -> bool {
    list.contains(&word)
}

/// The first word that is not an opener, from `start`.
fn real_start(words: &[String], start: usize, end: usize) -> usize {
    let mut i = start;
    while i < end && is(OPENERS, &words[i]) {
        i += 1;
    }
    i.min(end)
}

/// Built as a question: opens with an auxiliary or a question word, or is
/// said to "you" ("you know what I mean?").
fn built_as_question(words: &[String], start: usize, end: usize) -> bool {
    // A sentence of openers only ("and so.") has no real start.
    let Some(first) = words
        .get(real_start(words, start, end))
        .filter(|_| start < end)
    else {
        return false;
    };
    is(AUXILIARIES, first)
        || is(QUESTION_WORDS, first)
        || first == "you"
        || first == "anyone"
        || first == "anybody"
}

/// Words in the order of a question: an auxiliary and then its subject
/// ("can you", "are they"), anywhere in `words[start..end]`.
fn inverted(words: &[String], start: usize, end: usize) -> bool {
    (start..end.saturating_sub(1))
        .any(|k| is(AUXILIARIES, &words[k]) && is(SUBJECTS, &words[k + 1]))
}

/// Does `words[at]` end a verb phrase that takes a question-word clause?
/// Looks back over the words allowed in between ("tell me", "ask not",
/// "figure out"), not past `start`.
fn takes_clause_before(words: &[String], start: usize, at: usize, list: &[&str]) -> bool {
    let mut i = at;
    for _ in 0..3 {
        if is(list, &words[i]) {
            // A lone "sure" or "see" is an answer, not a verb with a clause.
            return !(i == start && at == i);
        }
        if !is(BETWEEN, &words[i]) || i == start {
            return false;
        }
        i -= 1;
    }
    false
}

/// Correct the marks around questions inside statements. `pauses` is the
/// silence in seconds after each word, when known.
pub fn embedded_questions(words: &[&str], marks: &mut [Mark], pauses: Option<&[f32]>) {
    let n = words.len().min(marks.len());
    if n < 4 {
        return;
    }
    let words: Vec<String> = words[..n].iter().map(|w| lower(w)).collect();
    let paused = |i: usize| pauses.and_then(|p| p.get(i)).is_some_and(|&s| s >= 0.45);

    // A sentence end right before the question word of such a clause.
    for i in 0..n - 3 {
        if !matches!(marks[i], Mark::Period | Mark::Question) || paused(i) {
            continue;
        }
        let start = marks[..i]
            .iter()
            .rposition(|m| matches!(m, Mark::Period | Mark::Question))
            .map_or(0, |p| p + 1);
        if !is(QUESTION_WORDS, &words[i + 1])
            || !takes_clause_before(
                &words,
                real_start(&words, start, i + 1),
                i,
                SURELY_TAKES_CLAUSE,
            )
        {
            continue;
        }
        // "What would you like to know? What place are they in?": the
        // first is a question of its own.
        if marks[i] == Mark::Question && built_as_question(&words, start, i + 1) {
            continue;
        }
        // "I don't know. What do you think?" stays two sentences: what
        // follows is built as a question of its own.
        if is(AUXILIARIES, &words[i + 2]) || words[i + 2] == "about" {
            continue;
        }
        // Only where the model took what follows for a question. The same
        // words open other things ("I told her. When we arrived it was
        // late.", "I'm not sure. If it rains we stay."), and those it ends
        // with a full stop.
        let next_end = (i + 1..n)
            .find(|&k| matches!(marks[k], Mark::Period | Mark::Question))
            .unwrap_or(n - 1);
        if marks[next_end] != Mark::Question {
            continue;
        }
        // Words in question order anywhere in it: a real question
        // ("Find me places to see. What city shall I look in?").
        if inverted(&words, i + 1, next_end + 1) {
            continue;
        }
        marks[i] = Mark::None;
        marks[next_end] = if built_as_question(&words, start, i + 1) {
            Mark::Question
        } else {
            Mark::Period
        };
    }

    // A question mark after a statement that only reports a question.
    let mut start = 0;
    for end in 0..n {
        if !matches!(marks[end], Mark::Period | Mark::Question) {
            continue;
        }
        if marks[end] == Mark::Question
            && end > start + 2
            && !built_as_question(&words, start, end + 1)
        {
            let begin = real_start(&words, start, end + 1);
            // The clause needs a body: "guess what?" is left alone.
            let reports = (begin + 1..end.saturating_sub(1)).any(|k| {
                is(QUESTION_WORDS, &words[k])
                    && takes_clause_before(&words, begin, k - 1, TAKES_CLAUSE)
                    && marks[k - 1] != Mark::Period
                    // The clause itself in statement order, not "what is
                    // their record" or "what place are they in".
                    && !is(AUXILIARIES, &words[k + 1])
                    && !(k + 2 <= end && is(AUXILIARIES, &words[k + 2]) && !is(SUBJECTS, &words[k + 1]))
            }) && !inverted(&words, start, end + 1);
            // A tag at the end makes it a question after all.
            let tag = matches!(
                words[end].as_str(),
                "right" | "okay" | "ok" | "huh" | "yeah" | "no" | "correct" | "please"
            ) || (end >= 1
                && is(AUXILIARIES, &words[end - 1])
                && marks[end - 1] == Mark::None
                && matches!(
                    words[end].as_str(),
                    "it" | "you" | "they" | "we" | "he" | "she" | "i"
                ));
            if reports && !tag {
                marks[end] = Mark::Period;
            }
        }
        start = end + 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Marks written inline: "i am not sure. which one is better?"
    fn run(text: &str) -> String {
        run_timed(text, None)
    }

    fn run_timed(text: &str, pause_after: Option<(&str, f32)>) -> String {
        let mut words = Vec::new();
        let mut marks = Vec::new();
        for token in text.split_whitespace() {
            let (word, mark) = match token.chars().last() {
                Some('.') => (&token[..token.len() - 1], Mark::Period),
                Some('?') => (&token[..token.len() - 1], Mark::Question),
                Some(',') => (&token[..token.len() - 1], Mark::Comma),
                _ => (token, Mark::None),
            };
            words.push(word);
            marks.push(mark);
        }
        let pauses: Option<Vec<f32>> = pause_after.map(|(word, seconds)| {
            words
                .iter()
                .map(|w| if *w == word { seconds } else { 0.0 })
                .collect()
        });
        embedded_questions(&words, &mut marks, pauses.as_deref());
        words
            .iter()
            .zip(&marks)
            .map(|(w, m)| {
                format!(
                    "{w}{}",
                    match m {
                        Mark::None => "",
                        Mark::Comma => ",",
                        Mark::Period => ".",
                        Mark::Question => "?",
                    }
                )
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn sentence_ends_inside_a_reported_question_are_removed() {
        assert_eq!(
            run("i am not sure. which one is better?"),
            "i am not sure which one is better."
        );
        assert_eq!(
            run("and so my fellow americans ask not. what your country can do for you? ask what you can do for your country."),
            "and so my fellow americans ask not what your country can do for you. ask what you can do for your country."
        );
        assert_eq!(
            run("she asked me. where the keys were?"),
            "she asked me where the keys were."
        );
        assert_eq!(
            run("we need to figure out. why it failed? and fix it."),
            "we need to figure out why it failed. and fix it."
        );
        // The whole thing is a question when it opens like one.
        assert_eq!(
            run("do you know. where the station is?"),
            "do you know where the station is?"
        );
        assert_eq!(
            run("can you tell me. how this works?"),
            "can you tell me how this works?"
        );
    }

    #[test]
    fn real_questions_after_such_a_verb_stay() {
        for text in [
            "i don't know. what do you think?",
            "i am not sure. where is the station?",
            "let me ask. who's coming tonight?",
            "i don't know. what about you?",
            "i'm not sure. if it rains we stay home.",
            "i told her. when we arrived it was late.",
            "she asked me. where the keys were she did not say.",
            "i see. how nice.",
            "that is all i know. the rest is up to you.",
        ] {
            assert_eq!(run(text), text);
        }
        // The speaker stopped there: two sentences.
        let text = "i am not sure. which one is better?";
        assert_eq!(run_timed(text, Some(("sure", 0.8))), text);
        assert_eq!(
            run_timed(text, Some(("sure", 0.2))),
            "i am not sure which one is better."
        );
    }

    #[test]
    fn question_marks_after_reported_questions_become_full_stops() {
        assert_eq!(
            run("tell me what you think about the proposal?"),
            "tell me what you think about the proposal."
        );
        assert_eq!(
            run("i wonder what time the meeting starts tomorrow?"),
            "i wonder what time the meeting starts tomorrow."
        );
        assert_eq!(
            run("i was wondering if you could help me with this?"),
            "i was wondering if you could help me with this."
        );
        assert_eq!(
            run("and so ask not, what your country can do for you? ask what you can do."),
            "and so ask not, what your country can do for you. ask what you can do."
        );
        assert_eq!(
            run("okay. so i don't know why it broke?"),
            "okay. so i don't know why it broke."
        );
    }

    #[test]
    fn questions_stay_questions() {
        for text in [
            "do you know where the station is?",
            "can you tell me how to get there?",
            "what do you know about how it works?",
            "you know what i mean?",
            "guess what?",
            "you asked her why she left?",
            "he knows where it is, right?",
            "she told you what happened, didn't she?",
            "is that what you wanted?",
            "and do you remember when it started?",
            "the meeting is at five?",
            "ready to go?",
            "anyone know how this works?",
        ] {
            assert_eq!(run(text), text);
        }
    }

    #[test]
    fn short_and_odd_input() {
        for text in [
            "",
            "what?",
            "i know. why?",
            "know what",
            "sure. what. if?",
            "and so. now then also?",
            "so and but well okay",
            "tell me. what. and so?",
        ] {
            assert_eq!(run(text), text);
        }
        // More marks than words, or fewer: no panic.
        let words = ["tell", "me", "what", "you", "think"];
        let mut marks = vec![Mark::None; 3];
        embedded_questions(&words, &mut marks, None);
        let mut marks = vec![Mark::Question; 9];
        embedded_questions(&words, &mut marks, Some(&[0.1]));
        // Every arrangement of marks over words made of the rule's own
        // vocabulary: no panic, and the words are never touched.
        let vocabulary = [
            "and", "so", "tell", "me", "what", "you", "know", "is", "sure", "not", "if", "out",
            "right", "it", "ask",
        ];
        let mut state = 0x243f_6a88_85a3_08d3u64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for _ in 0..200_000 {
            let n = (next() % 9) as usize;
            let words: Vec<&str> = (0..n)
                .map(|_| vocabulary[(next() % vocabulary.len() as u64) as usize])
                .collect();
            let mut marks: Vec<Mark> = (0..n)
                .map(|_| {
                    [
                        Mark::None,
                        Mark::None,
                        Mark::Comma,
                        Mark::Period,
                        Mark::Question,
                    ][(next() % 5) as usize]
                })
                .collect();
            let pauses: Vec<f32> = (0..n).map(|_| (next() % 10) as f32 / 10.0).collect();
            embedded_questions(
                &words,
                &mut marks,
                if next() % 2 == 0 { Some(&pauses) } else { None },
            );
            assert_eq!(marks.len(), n);
        }
    }
}
