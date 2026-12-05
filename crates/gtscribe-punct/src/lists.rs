//! Commas in plain lists ("eggs, milk, bread and butter"). The model sees a
//! few words around each gap and almost never places these; a list of
//! known things of one kind before "and" or "or" is easy to see directly.
//!
//! It only fires when it is sure: at least two items before the
//! conjunction, every one a known word of the same kind (or a plural), the
//! list opened by a word that takes a list ("need", "to", "are"...).

use crate::Mark;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Color,
    Day,
    Language,
    Place,
    Food,
    Instrument,
    Payment,
    Thing,
    Plural,
}

const COLORS: &[&str] = &[
    "red", "green", "blue", "yellow", "purple", "pink", "black", "white", "brown", "gray", "grey",
];
const DAYS: &[&str] = &[
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
    "january",
    "february",
    "april",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
];
const LANGUAGES: &[&str] = &[
    "english",
    "spanish",
    "french",
    "german",
    "italian",
    "portuguese",
    "russian",
    "chinese",
    "japanese",
    "korean",
    "arabic",
    "hindi",
    "dutch",
    "polish",
    "turkish",
    "greek",
    "swedish",
];
const PLACES: &[&str] = &[
    "paris",
    "rome",
    "berlin",
    "madrid",
    "london",
    "tokyo",
    "spain",
    "portugal",
    "italy",
    "france",
    "germany",
    "china",
    "japan",
    "india",
    "canada",
    "mexico",
    "brazil",
    "england",
    "ireland",
    "scotland",
    "europe",
    "asia",
    "africa",
    "america",
    "australia",
    "russia",
    "egypt",
    "greece",
    "sweden",
    "norway",
    "denmark",
    "poland",
    "boston",
    "chicago",
    "seattle",
    "dallas",
    "houston",
    "miami",
    "denver",
    "atlanta",
    "toronto",
    "dublin",
    "vienna",
    "prague",
    "lisbon",
    "moscow",
    "beijing",
    "delhi",
];
const FOODS: &[&str] = &[
    "milk", "bread", "butter", "cheese", "rice", "chicken", "beef", "pork", "fish", "garlic",
    "sugar", "salt", "pepper", "flour", "coffee", "tea", "water", "juice", "wine", "beer", "pasta",
    "salad", "soup", "yogurt", "cereal", "honey", "oil", "vinegar", "lettuce", "spinach", "corn",
    "ham", "bacon", "jam", "cream", "ice",
];
const INSTRUMENTS: &[&str] = &[
    "guitar",
    "piano",
    "drums",
    "violin",
    "bass",
    "flute",
    "trumpet",
    "saxophone",
    "cello",
];
const PAYMENTS: &[&str] = &["cash", "card", "check", "phone"];
const THINGS: &[&str] = &[
    "jacket",
    "hat",
    "coat",
    "umbrella",
    "scarf",
    "bag",
    "backpack",
    "laptop",
    "charger",
    "pen",
    "pencil",
    "notebook",
    "book",
    "towel",
    "blanket",
    "pillow",
    "sunscreen",
    "passport",
    "wallet",
    "camera",
    "tent",
    "map",
];
/// Words ending in "s" that are not plural nouns.
const NOT_PLURAL: &[&str] = &[
    "this",
    "always",
    "yes",
    "was",
    "has",
    "does",
    "goes",
    "says",
    "its",
    "his",
    "hers",
    "ours",
    "yours",
    "theirs",
    "perhaps",
    "thanks",
    "sometimes",
    "besides",
    "towards",
    "unless",
    "across",
    "means",
    "news",
    "series",
    "less",
    "plus",
    "bus",
    "gas",
    "class",
    "pass",
    "miss",
    "kiss",
    "plays",
    "speaks",
    "needs",
    "wants",
    "likes",
    "loves",
    "eats",
    "drinks",
    "buys",
    "sells",
    "makes",
    "takes",
    "gets",
    "brings",
    "uses",
    "visits",
    "includes",
    "contains",
    "comes",
    "works",
    "lives",
    "looks",
    "seems",
    "knows",
    "thinks",
    "sees",
    "gives",
    "puts",
    "keeps",
    "runs",
    "helps",
    "shows",
    "tries",
    "calls",
    "asks",
    "tells",
    "feels",
    "becomes",
    "leaves",
    "starts",
    "turns",
    "moves",
    "pays",
    "meets",
    "sits",
    "stands",
    "loses",
    "adds",
    "opens",
    "walks",
    "offers",
    "remembers",
    "sends",
    "stays",
    "falls",
    "cuts",
    "requires",
    "decides",
    "studies",
    "teaches",
    "learns",
    "writes",
    "reads",
    "watches",
    "hates",
    "enjoys",
    "prefers",
    "cooks",
    "grows",
    "carries",
    "holds",
    "wears",
    "owns",
    "collects",
    "is",
    "as",
    "us",
    "let's",
    "that's",
    "it's",
    "there's",
    "here's",
    "what's",
    "he's",
    "she's",
    "who's",
    "status",
    "focus",
    "bonus",
    "minus",
    "virus",
    "campus",
    "analysis",
    "basis",
    "crisis",
    "business",
    "address",
    "process",
    "access",
    "success",
    "progress",
    "express",
    "stress",
    "dress",
    "glass",
    "grass",
    "boss",
    "loss",
    "cross",
    "press",
    "guess",
    "mess",
];
/// Words a list can follow.
const OPENERS: &[&str] = &[
    "need",
    "needs",
    "needed",
    "buy",
    "bought",
    "get",
    "got",
    "bring",
    "brought",
    "have",
    "has",
    "had",
    "want",
    "wants",
    "like",
    "likes",
    "love",
    "loves",
    "are",
    "were",
    "is",
    "was",
    "to",
    "by",
    "on",
    "in",
    "with",
    "of",
    "for",
    "from",
    "visited",
    "visit",
    "play",
    "plays",
    "played",
    "speak",
    "speaks",
    "include",
    "includes",
    "including",
    "sell",
    "sells",
    "eat",
    "ate",
    "drink",
    "see",
    "saw",
    "pack",
    "packed",
    "take",
    "took",
    "order",
    "ordered",
    "add",
    "added",
    "grab",
    "use",
    "used",
];
const DETERMINERS: &[&str] = &["a", "an", "some", "my", "your", "our", "the"];

fn kind(word: &str) -> Option<Kind> {
    let table: [(&[&str], Kind); 8] = [
        (COLORS, Kind::Color),
        (DAYS, Kind::Day),
        (LANGUAGES, Kind::Language),
        (PLACES, Kind::Place),
        (FOODS, Kind::Food),
        (INSTRUMENTS, Kind::Instrument),
        (PAYMENTS, Kind::Payment),
        (THINGS, Kind::Thing),
    ];
    if let Some((_, k)) = table.iter().find(|(list, _)| list.contains(&word)) {
        return Some(*k);
    }
    let plural = word.len() >= 4
        && word.ends_with('s')
        && !word.ends_with("ss")
        && word.bytes().all(|b| b.is_ascii_lowercase())
        && !NOT_PLURAL.contains(&word);
    plural.then_some(Kind::Plural)
}

/// Plurals go with any kind of thing one can hold or eat.
fn go_together(a: Kind, b: Kind) -> bool {
    let loose = |k| {
        matches!(
            k,
            Kind::Plural | Kind::Food | Kind::Thing | Kind::Instrument
        )
    };
    a == b
        || (loose(a) && loose(b) && (a == Kind::Plural || b == Kind::Plural))
        || (matches!(
            (a, b),
            (Kind::Food, Kind::Thing) | (Kind::Thing, Kind::Food)
        ))
}

/// Add the commas of plain lists to `marks` (one per word, the mark after it).
pub fn list_commas(words: &[&str], marks: &mut [Mark]) {
    let n = words.len();
    for j in 2..n.saturating_sub(1) {
        if !(words[j] == "and" || words[j] == "or") {
            continue;
        }
        // Something listable must follow the conjunction.
        let after = words[j + 1];
        if kind(after).is_none() && !DETERMINERS.contains(&after) {
            continue;
        }
        // Collect items backwards from the conjunction: a known word, with
        // or without a determiner in front. `ends` holds the index of each
        // item's last word, nearest first.
        let mut ends: Vec<usize> = Vec::new();
        let mut first_kind: Option<Kind> = None;
        let mut i = j; // one past the item being looked at
        let mut with_determiner: Option<bool> = None;
        while i > 0 {
            let end = i - 1;
            let Some(k) = kind(words[end]) else { break };
            if first_kind.is_some_and(|f| !go_together(f, k)) {
                break;
            }
            // No sentence end or other mark inside the list, except a comma
            // the model already put there.
            if matches!(marks[end], Mark::Period | Mark::Question) {
                break;
            }
            let det =
                end > 0 && DETERMINERS.contains(&words[end - 1]) && marks[end - 1] == Mark::None;
            // Items all come with a determiner or all without: "a jacket hat"
            // is not two items.
            if with_determiner.is_some_and(|d| d != det) {
                break;
            }
            with_determiner = Some(det);
            first_kind.get_or_insert(k);
            ends.push(end);
            i = if det { end - 1 } else { end };
        }
        if ends.len() < 2 {
            continue;
        }
        // The word before the first item opens the list, or the list opens
        // the sentence.
        let opener_ok = i == 0
            || matches!(marks[i - 1], Mark::Period | Mark::Question)
            || OPENERS.contains(&words[i - 1]);
        if !opener_ok || (i > 0 && marks[i - 1] == Mark::Comma) {
            continue;
        }
        // Commas between the items, none before the conjunction.
        marks[ends[0]] = Mark::None;
        for &end in &ends[1..] {
            marks[end] = Mark::Comma;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::list_commas;
    use crate::Mark;

    fn run(text: &str) -> String {
        let words: Vec<&str> = text.split_whitespace().collect();
        let mut marks = vec![Mark::None; words.len()];
        list_commas(&words, &mut marks);
        let mut out = String::new();
        for (w, m) in words.iter().zip(marks) {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(w);
            if m == Mark::Comma {
                out.push(',');
            }
        }
        out
    }

    #[test]
    fn plain_lists_get_commas() {
        for (input, expected) in [
            (
                "we need eggs milk bread and butter",
                "we need eggs, milk, bread and butter",
            ),
            (
                "she speaks english spanish and a little french",
                "she speaks english, spanish and a little french",
            ),
            (
                "bring a jacket a hat and some water",
                "bring a jacket, a hat and some water",
            ),
            (
                "i've been to paris rome berlin and madrid",
                "i've been to paris, rome, berlin and madrid",
            ),
            (
                "the colors are red green blue and yellow",
                "the colors are red, green, blue and yellow",
            ),
            (
                "he plays guitar piano and drums",
                "he plays guitar, piano and drums",
            ),
            (
                "on monday tuesday and friday i work from home",
                "on monday, tuesday and friday i work from home",
            ),
            (
                "you can pay by cash card or phone",
                "you can pay by cash, card or phone",
            ),
            (
                "i need to buy tomatoes onions garlic rice and chicken",
                "i need to buy tomatoes, onions, garlic, rice and chicken",
            ),
            (
                "can you bring chairs plates and cups",
                "can you bring chairs, plates and cups",
            ),
            (
                "we visited spain portugal and italy last summer",
                "we visited spain, portugal and italy last summer",
            ),
            (
                "apples oranges and bananas are on sale",
                "apples, oranges and bananas are on sale",
            ),
        ] {
            assert_eq!(run(input), expected);
        }
    }

    #[test]
    fn everything_else_is_left_alone() {
        for same in [
            "i need more time and money",
            "we have cats and dogs",
            "he likes red wine and cheese",
            "it is black and white",
            "she runs swims and bikes every week",
            "he sings dances and acts",
            "the kids parents and teachers were there",
            "between monday and friday",
            "i like green beans and rice",
            "this is his and hers",
            "new york and boston are far apart",
            "and",
            "bread and",
            "",
        ] {
            assert_eq!(run(same), same, "{same}");
        }
    }

    #[test]
    fn a_comma_before_the_conjunction_is_removed_and_sentences_are_not_crossed() {
        let words: Vec<&str> = "we need eggs milk and bread".split_whitespace().collect();
        let mut marks = vec![Mark::None; words.len()];
        marks[3] = Mark::Comma;
        list_commas(&words, &mut marks);
        assert_eq!(
            marks,
            [
                Mark::None,
                Mark::None,
                Mark::Comma,
                Mark::None,
                Mark::None,
                Mark::None
            ]
        );
        // "milk" ends a sentence: "eggs milk." is not part of a list with what follows.
        let words: Vec<&str> = "i like milk cheese and bread".split_whitespace().collect();
        let mut marks = vec![Mark::None; words.len()];
        marks[2] = Mark::Period;
        list_commas(&words, &mut marks);
        assert_eq!(marks[2], Mark::Period);
        assert!(marks.iter().all(|m| *m != Mark::Comma));
    }
}
