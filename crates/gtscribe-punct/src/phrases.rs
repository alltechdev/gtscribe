//! Words that written English does not put a comma after.

use crate::Mark;

/// Frequent words followed by a comma less than once in 250 times in the
/// training text (three million lines of eight kinds). Sorted, for binary
/// search.
const NEVER_BEFORE_A_COMMA: [&str; 69] = [
    "a", "able", "against", "almost", "among", "an", "any", "as", "at", "became", "between",
    "bring", "by", "can", "during", "even", "every", "find", "for", "gave", "get", "getting",
    "give", "got", "has", "have", "having", "he", "his", "if", "in", "into", "its", "just", "keep",
    "let", "makes", "my", "of", "our", "per", "put", "quite", "send", "sent", "several", "shall",
    "she", "should", "some", "take", "takes", "than", "the", "their", "they", "to", "took",
    "under", "until", "upon", "using", "very", "we", "whether", "with", "without", "would", "your",
];

/// Take back a comma after a word that does not end a phrase ("between,
/// the two pools"): what put it there was a pause for breath or thought.
/// Sentence ends stay: spoken questions and answers do end on such words
/// ("who is it for", "yes I can"), and taking those back as well cost
/// more than it gained (measured, docs/text-quality.md).
pub fn no_comma_after_a_word_that_goes_on(words: &[&str], marks: &mut [Mark]) {
    for (word, mark) in words.iter().zip(marks.iter_mut()) {
        if *mark == Mark::Comma && NEVER_BEFORE_A_COMMA.binary_search(word).is_ok() {
            *mark = Mark::None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_is_sorted_and_only_commas_are_taken_back() {
        assert!(NEVER_BEFORE_A_COMMA.windows(2).all(|w| w[0] < w[1]));
        let words = ["between", "the", "two", "pools", "of"];
        let mut marks = [
            Mark::Comma,
            Mark::Period,
            Mark::None,
            Mark::Comma,
            Mark::Period,
        ];
        no_comma_after_a_word_that_goes_on(&words, &mut marks);
        assert_eq!(
            marks,
            [
                Mark::None,
                Mark::Period,
                Mark::None,
                Mark::Comma,
                Mark::Period
            ]
        );
    }
}
