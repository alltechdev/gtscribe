//! Tag the clips of a manifest by what their reference contains, for
//! `gtscribe score --by tag`: "numbers" (a digit or an English number
//! word), "names" (a capitalized word after the first), "numbers and
//! names", or "neither".

const NUMBER_WORDS: &[&str] = &[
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
    "first",
    "second",
    "third",
    "fourth",
    "fifth",
    "percent",
];

pub fn tag(reference: &str) -> &'static str {
    let mut numbers = reference.chars().any(|c| c.is_ascii_digit());
    let mut names = false;
    for (i, word) in reference.split_whitespace().enumerate() {
        // "one-hundred", "twenty-first": every part counts.
        for part in word.split(|c: char| !c.is_alphanumeric() && c != '\'') {
            numbers |= NUMBER_WORDS.contains(&part.to_lowercase().as_str());
        }
        let bare = word.trim_matches(|c: char| !c.is_alphanumeric());
        let pronoun = matches!(bare, "I" | "I'm" | "I've" | "I'll" | "I'd");
        names |= i > 0 && !pronoun && bare.chars().next().is_some_and(char::is_uppercase);
    }
    match (numbers, names) {
        (true, true) => "numbers and names",
        (true, false) => "numbers",
        (false, true) => "names",
        (false, false) => "neither",
    }
}

/// `tag-references <manifest.tsv>`: the manifest with the tag as its
/// fourth column (replacing one that is there), on stdout.
pub fn run(args: &[String]) -> Result<(), String> {
    let [manifest] = args else {
        return Err(crate::USAGE.to_string());
    };
    for line in crate::read(manifest)?.lines() {
        let mut fields = line.split('\t');
        let (Some(id), Some(path), Some(reference)) = (fields.next(), fields.next(), fields.next())
        else {
            return Err(format!(
                "{manifest}: a line without id, path and reference: {line}"
            ));
        };
        println!("{id}\t{path}\t{reference}\t{}", tag(reference));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::tag;

    #[test]
    fn tags() {
        assert_eq!(tag("The weather was fine and nobody minded."), "neither");
        assert_eq!(tag("Then I said I'm not sure."), "neither");
        assert_eq!(
            tag("It cannot be predicted with one-hundred percent certainty."),
            "numbers"
        );
        assert_eq!(tag("In 1998 it rained."), "numbers");
        assert_eq!(tag("She went to Paris, alone."), "names");
        assert_eq!(
            tag("The twenty-first game was in (Boston)."),
            "numbers and names"
        );
        assert_eq!(tag("Someone left."), "neither");
        assert_eq!(tag(""), "neither");
    }
}
