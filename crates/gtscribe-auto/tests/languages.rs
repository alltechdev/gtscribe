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

#[test]
fn russian() {
    both_ways(
        "punct-ru.bin",
        "ru_RU",
        "где находится вокзал я не знаю думаю что он рядом с центром",
        "Где находится вокзал? Я не знаю. Думаю, что он рядом с центром.",
    );
    both_ways(
        "punct-ru.bin",
        "ru_RU",
        "встреча прошла хорошо и все согласились с бюджетом следующий шаг это нанять двух инженеров",
        "Встреча прошла хорошо, и все согласились с бюджетом. Следующий шаг это нанять двух инженеров.",
    );
}

#[test]
fn indonesian() {
    both_ways(
        "punct-id.bin",
        "id_ID",
        "apakah kamu bisa membantu saya terima kasih saya akan kembali besok pagi",
        "Apakah kamu bisa membantu saya? Terima kasih saya akan kembali besok pagi.",
    );
}

#[test]
fn turkish() {
    both_ways(
        "punct-tr.bin",
        "tr_TR",
        "bana yardım edebilir misin teşekkür ederim yarın sabah döneceğim",
        "Bana yardım edebilir misin? Teşekkür ederim. Yarın sabah döneceğim.",
    );
    // "i" and "ı" each get their own capital.
    both_ways(
        "punct-tr.bin",
        "tr_TR",
        "ılık bir gündü ve herkes dışarıdaydı istanbul çok kalabalıktı",
        "Ilık bir gündü ve herkes dışarıdaydı. İstanbul çok kalabalıktı.",
    );
}

#[test]
fn ukrainian() {
    both_ways(
        "punct-uk.bin",
        "uk_UA",
        "ти можеш мені допомогти дякую я повернуся завтра вранці",
        "Ти можеш мені допомогти? Дякую. Я повернуся завтра вранці.",
    );
}

#[test]
fn vietnamese() {
    both_ways(
        "punct-vi.bin",
        "vi_VN",
        "bạn có thể giúp tôi không cảm ơn bạn tôi sẽ quay lại vào sáng mai",
        "Bạn có thể giúp tôi không? Cảm ơn bạn. Tôi sẽ quay lại vào sáng mai.",
    );
}

#[test]
fn korean() {
    both_ways(
        "punct-ko.bin",
        "ko_KR",
        "저를 도와주실 수 있나요 감사합니다 내일 아침에 다시 올게요",
        "저를 도와주실 수 있나요? 감사합니다. 내일 아침에 다시 올게요.",
    );
}

#[test]
fn hindi() {
    // The danda ends a sentence; the question mark is the plain one.
    both_ways(
        "punct-hi.bin",
        "hi_IN",
        "आप कहाँ रहते हैं मैं दिल्ली में रहता हूँ और कल मुंबई जा रहा हूँ",
        "आप कहाँ रहते हैं? मैं दिल्ली में रहता हूँ और कल मुंबई जा रहा हूँ\u{964}",
    );
}

#[test]
fn arabic() {
    // Its own question mark; and the recognizer's spelling of a word
    // ("\u{627}\u{644}\u{627}\u{646}" without the madda) is the same word to the model.
    both_ways(
        "punct-ar.bin",
        "ar_EG",
        "كم الساعة الآن أعتقد أننا يجب أن نذهب",
        "كم الساعة الآن\u{61f} أعتقد أننا يجب أن نذهب.",
    );
    let language = language("punct-ar.bin", "ar_EG");
    assert_eq!(
        auto_format_in("كم الساعه الان اعتقد اننا يجب ان نذهب", &[], &language),
        "كم الساعه الان\u{61f} اعتقد اننا يجب ان نذهب."
    );
}

#[test]
fn hebrew() {
    both_ways(
        "punct-he.bin",
        "he_IL",
        "מה השעה עכשיו אני חושב שאנחנו צריכים ללכת",
        "מה השעה עכשיו? אני חושב שאנחנו צריכים ללכת.",
    );
}

#[test]
fn stray_capitals_are_undone_with_the_words_of_the_language() {
    // The recognizer writes capitals inside Polish sentences now and
    // then; the file brings the words that are all but never capitalized.
    let polish = language("punct-pl.bin", "pl_PL");
    let text = auto_format_in(
        "w ciemnościach Dzięki zdolności widzenia w nocy oraz poruszają się",
        &[],
        &polish,
    );
    assert!(text.contains("ciemnościach dzięki zdolności"), "{text}");
    // A name keeps its capital, and so does a word beside one.
    let text = auto_format_in("jutro jadę do Warszawy z Anną Kowalską", &[], &polish);
    assert!(
        text.contains("Warszawy") && text.contains("Anną Kowalską"),
        "{text}"
    );
    // German nouns are capitals by rule; its file brings no such words.
    let german = language("punct-de.bin", "de_DE");
    let text = auto_format_in("wir gehen heute zum Essen in die Stadt", &[], &german);
    assert!(text.contains("zum Essen in die Stadt"), "{text}");
}

#[test]
fn a_damaged_language_file_is_refused() {
    let path = format!("{}/../../models/punct-pl.bin", env!("CARGO_MANIFEST_DIR"));
    let file = std::fs::read(path).unwrap();
    assert!(file.starts_with(b"GTSLANG1"));
    assert!(Language::from_model(&file, "pl_PL").is_ok());
    // Cut off inside the head, inside the model, and in the middle of a
    // letter of the word list.
    for keep in [9, 11, 12, 5000, 700_000] {
        assert!(
            Language::from_model(&file[..keep], "pl_PL").is_err(),
            "{keep}"
        );
    }
    let mut cut = file.clone();
    while cut.last().is_some_and(|b| b.is_ascii()) {
        cut.pop();
    }
    cut.pop();
    assert!(Language::from_model(&cut, "pl_PL").is_err());
    // Words out of order.
    let mut unsorted = file.clone();
    unsorted.extend_from_slice(b"aaa\n");
    assert!(Language::from_model(&unsorted, "pl_PL").is_err());
    // A length that points past the end.
    let mut long = file.clone();
    long[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(Language::from_model(&long, "pl_PL").is_err());
    // The model alone, as before, is still a language file.
    let length = u32::from_le_bytes(file[8..12].try_into().unwrap()) as usize;
    assert!(Language::from_model(&file[12..12 + length], "pl_PL").is_ok());
}
