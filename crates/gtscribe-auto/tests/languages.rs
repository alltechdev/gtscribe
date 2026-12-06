//! The model files in `models/` with the steps around them: what a
//! speaker of each language gets for everyday sentences, in one piece and
//! through the live punctuator.

use gtscribe_auto::{auto_format_in, Language, LivePunctuator};
use std::sync::Arc;

fn language(file: &str, locale: &str) -> Language {
    let path = format!("{}/../../models/{file}", env!("CARGO_MANIFEST_DIR"));
    Language::from_model(&std::fs::read(path).unwrap(), locale).unwrap()
}

fn both_ways(file: &str, locale: &str, raw: &str, expected: &str) {
    let language = language(file, locale);
    assert_eq!(auto_format_in(raw, &[], &language), expected, "{locale}");
    let mut live = LivePunctuator::new().in_language(Arc::new(language));
    let mut said = String::new();
    for word in raw.split(' ') {
        if !said.is_empty() {
            said.push(' ');
        }
        said.push_str(word);
        let shown = live.partial(&said);
        assert_eq!(
            gtscribe_text::word_signature(&shown),
            gtscribe_text::word_signature(&said),
            "{locale}: a partial result changed the words"
        );
    }
    assert_eq!(live.finish(raw), expected, "{locale}, live");
}

#[test]
fn spanish() {
    both_ways(
        "punct-es.bin",
        "es_ES",
        "dónde está la estación de tren no lo sé creo que está cerca del centro",
        "\u{bf}Dónde está la estación de tren? No lo sé. Creo que está cerca del centro.",
    );
}

#[test]
fn german() {
    both_ways(
        "punct-de.bin",
        "de_DE",
        "wie spät ist es ich glaube dass wir jetzt gehen sollten weil es schon dunkel wird",
        "Wie spät ist es? Ich glaube, dass wir jetzt gehen sollten, weil es schon dunkel wird.",
    );
    both_ways(
        "punct-de.bin",
        "de_DE",
        "ich weiß nicht ob er kommt aber wir warten noch ein bisschen",
        "Ich weiß nicht, ob er kommt, aber wir warten noch ein bisschen.",
    );
}

#[test]
fn french() {
    let raw = "est-ce que tu viens ce soir oui je viens après le travail";
    both_ways(
        "punct-fr.bin",
        "fr_FR",
        raw,
        "Est-ce que tu viens ce soir\u{a0}? Oui, je viens après le travail.",
    );
    both_ways(
        "punct-fr.bin",
        "fr_CA",
        raw,
        "Est-ce que tu viens ce soir? Oui, je viens après le travail.",
    );
}

#[test]
fn italian() {
    both_ways(
        "punct-it.bin",
        "it_IT",
        "dove si trova la stazione non lo so credo che sia vicino al centro",
        "Dove si trova la stazione? Non lo so. Credo che sia vicino al centro.",
    );
}

#[test]
fn portuguese() {
    both_ways(
        "punct-pt.bin",
        "pt_BR",
        "você pode me ajudar com isso obrigado eu volto amanhã de manhã",
        "Você pode me ajudar com isso? Obrigado. Eu volto amanhã de manhã.",
    );
    both_ways(
        "punct-pt.bin",
        "pt_BR",
        "a reunião foi boa e todos concordaram com o orçamento o próximo passo é contratar dois engenheiros",
        "A reunião foi boa e todos concordaram com o orçamento. O próximo passo é contratar dois engenheiros.",
    );
}

#[test]
fn dutch() {
    both_ways(
        "punct-nl.bin",
        "nl_NL",
        "waar is het station ik weet het niet ik denk dat het dicht bij het centrum is",
        "Waar is het station? Ik weet het niet. Ik denk dat het dicht bij het centrum is.",
    );
    both_ways(
        "punct-nl.bin",
        "nl_NL",
        "kun je me hiermee helpen dank je wel ik kom morgenochtend terug",
        "Kun je me hiermee helpen? Dank je wel. Ik kom morgenochtend terug.",
    );
}

#[test]
fn polish() {
    // "i" is "and": it keeps its small letter.
    both_ways(
        "punct-pl.bin",
        "pl_PL",
        "spotkanie poszło dobrze i wszyscy zgodzili się na budżet następnym krokiem jest zatrudnienie dwóch inżynierów",
        "Spotkanie poszło dobrze i wszyscy zgodzili się na budżet. Następnym krokiem jest zatrudnienie dwóch inżynierów.",
    );
}

#[test]
fn italian_articles_keep_their_small_letter() {
    let text = auto_format_in(
        "i bambini giocano nel parco e i genitori li guardano",
        &[],
        &language("punct-it.bin", "it_IT"),
    );
    assert!(
        text.starts_with("I bambini") && text.contains(" e i genitori"),
        "{text}"
    );
}
