//! Number words of other languages, for scoring.
//!
//! References spell numbers out ("dertiende", "vingt-trois"); the
//! recognizer writes digits ("13e", "23"). Neither is a hearing error.
//! With `score --numbers LANG` every run of number words or digits, on
//! both sides, counts as one token, so a number is compared as "a number
//! here" and not by how it is written. The value is not checked: this
//! leaves numbers out of the error rate, it does not verify them.
//!
//! A word is a number word when it can be cut entirely into the language's
//! number pieces (German "vierundzwanzigste" = vier + und + zwanzig + ste).
//! The words for "one" that are also articles ("een", "ein", "un", "uma")
//! are left out, so that articles stay words.

/// Pieces a number word may consist of, per language (two-letter code).
fn pieces(language: &str) -> Option<&'static [&'static str]> {
    Some(match language {
        "nl" => &[
            "nul", "twee", "drie", "vier", "vijf", "zes", "zeven", "acht", "negen", "tien", "elf",
            "twaalf", "der", "veer", "tig", "twin", "dertig", "veertig", "vijftig", "zestig",
            "zeventig", "tachtig", "negentig", "honderd", "duizend", "miljoen", "miljard", "en",
            "ën", "eerste", "tweede", "derde", "de", "ste", "een",
        ],
        "de" => &[
            "null",
            "zwei",
            "drei",
            "vier",
            "fünf",
            "sechs",
            "sech",
            "sieben",
            "sieb",
            "acht",
            "neun",
            "zehn",
            "elf",
            "zwölf",
            "zwanzig",
            "dreißig",
            "dreissig",
            "zig",
            "hundert",
            "tausend",
            "million",
            "millionen",
            "milliarde",
            "milliarden",
            "und",
            "erste",
            "ersten",
            "erster",
            "zweite",
            "zweiten",
            "dritte",
            "dritten",
            "te",
            "ten",
            "ter",
            "ste",
            "sten",
            "ster",
            "ein",
            "eins",
        ],
        "fr" => &[
            "zéro",
            "deux",
            "trois",
            "quatre",
            "cinq",
            "six",
            "sept",
            "huit",
            "neuf",
            "dix",
            "onze",
            "douze",
            "treize",
            "quatorze",
            "quinze",
            "seize",
            "vingt",
            "vingts",
            "trente",
            "quarante",
            "cinquante",
            "soixante",
            "cent",
            "cents",
            "mille",
            "million",
            "millions",
            "milliard",
            "milliards",
            "premier",
            "première",
            "deuxième",
            "second",
            "seconde",
            "troisième",
            "quatrième",
            "cinquième",
            "sixième",
            "septième",
            "huitième",
            "neuvième",
            "dixième",
            "onzième",
            "douzième",
            "treizième",
            "quatorzième",
            "quinzième",
            "seizième",
            "vingtième",
            "centième",
            "millième",
        ],
        "es" => &[
            "cero",
            "dos",
            "tres",
            "cuatro",
            "cinco",
            "seis",
            "siete",
            "ocho",
            "nueve",
            "diez",
            "once",
            "doce",
            "trece",
            "catorce",
            "quince",
            "dieciséis",
            "diecisiete",
            "dieciocho",
            "diecinueve",
            "veinte",
            "veintiuno",
            "veintidós",
            "veintitrés",
            "veinticuatro",
            "veinticinco",
            "veintiséis",
            "veintisiete",
            "veintiocho",
            "veintinueve",
            "treinta",
            "cuarenta",
            "cincuenta",
            "sesenta",
            "setenta",
            "ochenta",
            "noventa",
            "cien",
            "ciento",
            "doscientos",
            "trescientos",
            "cuatrocientos",
            "quinientos",
            "seiscientos",
            "setecientos",
            "ochocientos",
            "novecientos",
            "mil",
            "millón",
            "millones",
            "primero",
            "primera",
            "primer",
            "segundo",
            "segunda",
            "tercero",
            "tercera",
            "tercer",
            "cuarto",
            "cuarta",
            "quinto",
            "quinta",
        ],
        "pt" => &[
            "zero",
            "dois",
            "duas",
            "três",
            "quatro",
            "cinco",
            "seis",
            "sete",
            "oito",
            "nove",
            "dez",
            "onze",
            "doze",
            "treze",
            "catorze",
            "quatorze",
            "quinze",
            "dezesseis",
            "dezessete",
            "dezoito",
            "dezenove",
            "vinte",
            "trinta",
            "quarenta",
            "cinquenta",
            "sessenta",
            "setenta",
            "oitenta",
            "noventa",
            "cem",
            "cento",
            "duzentos",
            "trezentos",
            "quatrocentos",
            "quinhentos",
            "seiscentos",
            "setecentos",
            "oitocentos",
            "novecentos",
            "mil",
            "milhão",
            "milhões",
            "bilhão",
            "bilhões",
            "primeiro",
            "primeira",
            "segundo",
            "segunda",
            "terceiro",
            "terceira",
            "quarto",
            "quarta",
            "quinto",
            "quinta",
        ],
        "it" => &[
            "zero",
            "due",
            "tre",
            "tré",
            "quattro",
            "cinque",
            "sei",
            "sette",
            "otto",
            "nove",
            "dieci",
            "undici",
            "dodici",
            "tredici",
            "quattordici",
            "quindici",
            "sedici",
            "diciassette",
            "diciotto",
            "diciannove",
            "venti",
            "vent",
            "trenta",
            "trent",
            "quaranta",
            "quarant",
            "cinquanta",
            "cinquant",
            "sessanta",
            "sessant",
            "settanta",
            "settant",
            "ottanta",
            "ottant",
            "novanta",
            "novant",
            "cento",
            "mille",
            "mila",
            "milione",
            "milioni",
            "miliardo",
            "miliardi",
            "uno",
            "primo",
            "prima",
            "secondo",
            "seconda",
            "terzo",
            "terza",
            "quarto",
            "quarta",
            "quinto",
            "quinta",
            "esimo",
            "esima",
        ],
        "id" => &[
            "nol", "satu", "dua", "tiga", "empat", "lima", "enam", "tujuh", "delapan", "sembilan",
            "sepuluh", "sebelas", "belas", "puluh", "seratus", "ratus", "seribu", "ribu", "juta",
            "miliar", "pertama", "kedua", "ketiga", "keempat", "kelima",
        ],
        "tr" => &[
            "sıfır",
            "bir",
            "iki",
            "üç",
            "dört",
            "beş",
            "altı",
            "yedi",
            "sekiz",
            "dokuz",
            "on",
            "yirmi",
            "otuz",
            "kırk",
            "elli",
            "altmış",
            "yetmiş",
            "seksen",
            "doksan",
            "yüz",
            "bin",
            "milyon",
            "milyar",
            "birinci",
            "ikinci",
            "üçüncü",
            "dördüncü",
            "beşinci",
        ],
        "sw" => &[
            "sifuri",
            "moja",
            "mbili",
            "tatu",
            "nne",
            "tano",
            "sita",
            "saba",
            "nane",
            "tisa",
            "kumi",
            "ishirini",
            "thelathini",
            "arobaini",
            "hamsini",
            "sitini",
            "sabini",
            "themanini",
            "tisini",
            "mia",
            "elfu",
            "milioni",
            "bilioni",
        ],
        _ => return None,
    })
}

/// The languages `--numbers` knows.
pub const LANGUAGES: &[&str] = &["nl", "de", "fr", "es", "pt", "it", "id", "tr", "sw"];

/// Words that are number pieces but too common as other words to count
/// when they stand alone.
fn alone_is_a_word(language: &str, word: &str) -> bool {
    match language {
        "nl" => matches!(
            word,
            "een" | "en" | "de" | "der" | "ste" | "veer" | "tig" | "twin" | "acht" | "elf"
        ),
        "de" => matches!(
            word,
            "ein"
                | "und"
                | "te"
                | "ten"
                | "ter"
                | "ste"
                | "sten"
                | "ster"
                | "zig"
                | "sech"
                | "sieb"
                | "acht"
                | "elf"
        ),
        "fr" => matches!(word, "second" | "seconde" | "cent" | "six" | "neuf"),
        "es" => matches!(
            word,
            "cuarto" | "cuarta" | "once" | "primero" | "primera" | "primer" | "segundo" | "segunda"
        ),
        "pt" => matches!(
            word,
            "quarto" | "quarta" | "segundo" | "segunda" | "primeiro" | "primeira"
        ),
        "it" => matches!(
            word,
            "sei"
                | "uno"
                | "prima"
                | "primo"
                | "secondo"
                | "seconda"
                | "quarto"
                | "esimo"
                | "esima"
                | "vent"
                | "trent"
                | "tre"
        ),
        "id" => matches!(word, "belas" | "puluh" | "ratus" | "ribu" | "pertama"),
        "tr" => matches!(word, "bir" | "on" | "yüz" | "bin" | "kırk" | "elli"),
        "sw" => matches!(word, "moja" | "saba" | "mia"),
        _ => false,
    }
}

/// Of those, the ones that are part of a number when they follow one
/// ("dua puluh", "quatre cent", "yirmi bir").
fn continues_a_number(language: &str, word: &str) -> bool {
    match language {
        "fr" => matches!(word, "cent" | "six" | "neuf"),
        "id" => matches!(word, "belas" | "puluh" | "ratus" | "ribu"),
        "tr" => matches!(word, "bir" | "on" | "yüz" | "bin" | "kırk" | "elli"),
        "sw" => matches!(word, "moja" | "saba" | "mia"),
        "it" => matches!(word, "sei" | "uno" | "tre"),
        "nl" | "de" => matches!(word, "acht" | "elf"),
        _ => false,
    }
}

fn is_number_word(language: &str, list: &[&str], word: &str) -> bool {
    if word.chars().any(|c| c.is_ascii_digit()) {
        return true;
    }
    if word.is_empty() || alone_is_a_word(language, word) {
        return false;
    }
    // Can the whole word be cut into pieces? (By byte position; pieces are
    // whole strings, so a cut never lands inside a character.)
    let mut reachable = vec![false; word.len() + 1];
    reachable[0] = true;
    for at in 0..word.len() {
        if !reachable[at] {
            continue;
        }
        for piece in list {
            if word[at..].starts_with(piece) {
                reachable[at + piece.len()] = true;
            }
        }
    }
    reachable[word.len()]
}

/// Every run of number words and digits becomes the one token "<number>".
/// Unknown languages get only the digits treated that way.
pub fn collapse(language: &str, words: Vec<String>) -> Vec<String> {
    let list = pieces(language).unwrap_or(&[]);
    let mut out: Vec<String> = Vec::with_capacity(words.len());
    for word in words {
        let after_number = out.last().map(String::as_str) == Some("<number>");
        if is_number_word(language, list, &word)
            || (after_number && continues_a_number(language, &word))
        {
            if !after_number {
                out.push("<number>".into());
            }
        } else {
            out.push(word);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(language: &str, text: &str) -> String {
        collapse(
            language,
            text.split_whitespace().map(str::to_owned).collect(),
        )
        .join(" ")
    }

    #[test]
    fn numbers_become_one_token_and_articles_stay() {
        assert_eq!(
            run("nl", "op de dertiende dag met een hond"),
            "op de <number> dag met een hond"
        );
        assert_eq!(
            run("nl", "in 1998 waren er vierentwintig duizend"),
            "in <number> waren er <number>"
        );
        assert_eq!(run("nl", "de 13e dag"), "de <number> dag");
        assert_eq!(
            run("de", "am vierundzwanzigsten mai und ein hund"),
            "am <number> mai und ein hund"
        );
        assert_eq!(
            run("de", "dreihundert zwölf menschen um acht"),
            "<number> menschen um acht"
        );
        assert_eq!(
            run("fr", "le treizième jour vingt trois ans un chien"),
            "le <number> jour <number> ans un chien"
        );
        assert_eq!(
            run("es", "en mil novecientos noventa y dos una casa"),
            "en <number> y <number> una casa"
        );
        assert_eq!(
            run("pt", "em dois mil e três uma casa"),
            "em <number> e <number> uma casa"
        );
        assert_eq!(
            run("it", "nel ventitré e quarantacinque un cane"),
            "nel <number> e <number> un cane"
        );
        assert_eq!(run("id", "dua puluh tiga orang"), "<number> orang");
        assert_eq!(run("tr", "yirmi üç kişi bir ev"), "<number> kişi bir ev");
        assert_eq!(
            run("sw", "watu ishirini na tatu"),
            "watu <number> na <number>"
        );
        // Words that merely contain number pieces are not numbers.
        assert_eq!(
            run("nl", "zeven tiental achtergrond eend"),
            "<number> tiental achtergrond eend"
        );
        assert_eq!(
            run("de", "achtung dreieck zweifel"),
            "achtung dreieck zweifel"
        );
        // An unknown language: digits only.
        assert_eq!(run("xx", "two 2 3 dogs"), "two <number> dogs");
        assert_eq!(run("nl", ""), "");
        for language in LANGUAGES {
            assert!(pieces(language).is_some());
        }
    }
}
