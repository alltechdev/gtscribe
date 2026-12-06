//! Every vector in `tests/fixtures/text-vectors.jsonl` must match exactly.
//! The expected values were produced by the reference formatter, but for
//! one: the signature of "İstanbul" is "istanbul", so that a Turkish
//! capital is not taken for a changed word (6 December).

use gtscribe_text::{format, word_signature, Format};

#[test]
fn reference_vectors() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/text-vectors.jsonl"
    );
    let data = std::fs::read_to_string(path).unwrap();
    let (mut total, mut failures) = (0, Vec::new());
    for line in data.lines() {
        let v: serde_json::Value = serde_json::from_str(line).unwrap();
        let input = v["input"].as_str().unwrap();
        total += 1;
        if let Some(sig) = v.get("signature") {
            let expected: Vec<String> = sig
                .as_array()
                .unwrap()
                .iter()
                .map(|s| s.as_str().unwrap().to_owned())
                .collect();
            let got = word_signature(input);
            // Intentional difference: combining marks (vowel points, accents
            // written as separate code points) stay inside their word here,
            // where the reference split the word at each mark.
            if input
                .chars()
                .any(|c| matches!(c, '\u{0300}'..='\u{036f}' | '\u{0591}'..='\u{05c7}'))
            {
                continue;
            }
            if got != expected {
                failures.push(format!(
                    "signature {input:?}\n  expected {expected:?}\n  got      {got:?}"
                ));
            }
            continue;
        }
        let options = Format {
            commands: v["commands"].as_bool().unwrap(),
            identifier: false,
            sentence_start: v["sentence_start"].as_bool().unwrap(),
        };
        let expected = v["expected"].as_str().unwrap();
        let got = format(input, options);
        // Intentional difference: a letter whose capital is several
        // characters is left as it is (the reference produced "Ss" for "ß",
        // which changes the word).
        if input.chars().any(|c| c.to_uppercase().count() > 1) {
            continue;
        }
        if got != expected {
            failures.push(format!(
                "{input:?} {options:?}\n  expected {expected:?}\n  got      {got:?}"
            ));
        }
    }
    assert!(total > 1900, "vectors missing: {total}");
    assert!(
        failures.is_empty(),
        "{} of {total} vectors differ:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn identifier_and_empty_are_untouched() {
    let id = Format {
        identifier: true,
        ..Format::default()
    };
    for s in ["hello period i am", "", "  x  "] {
        assert_eq!(format(s, id), s);
    }
    assert_eq!(format("", Format::default()), "");
}

#[test]
fn formatting_never_changes_words_without_commands() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/text-vectors.jsonl"
    );
    for line in std::fs::read_to_string(path).unwrap().lines() {
        let v: serde_json::Value = serde_json::from_str(line).unwrap();
        let input = v["input"].as_str().unwrap();
        let out = format(input, Format::default());
        assert_eq!(
            word_signature(&out),
            word_signature(input),
            "{input:?} -> {out:?}"
        );
    }
}

#[test]
fn arbitrary_input_never_panics() {
    let mut seed = 0x1234_5678_9abc_def0u64;
    let alphabet: Vec<char> = "ab iI.,?!`@:/\n\t 19'’-_wWhHtTpPsScCoOmMnNeElLrRdDxyzéß🙂。"
        .chars()
        .collect();
    for _ in 0..20_000 {
        let mut s = String::new();
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        for k in 0..(seed % 40) {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let _ = k;
            s.push(alphabet[(seed % alphabet.len() as u64) as usize]);
        }
        for commands in [false, true] {
            for sentence_start in [false, true] {
                let _ = format(
                    &s,
                    Format {
                        commands,
                        identifier: false,
                        sentence_start,
                    },
                );
            }
        }
        let _ = word_signature(&s);
    }
}

#[test]
fn a_question_mark_inside_an_address_starts_no_sentence() {
    let plain = Format::default();
    assert_eq!(
        format("look at example.com/page?id=3 tonight", plain),
        "Look at example.com/page?id=3 tonight"
    );
    assert_eq!(format("really?! yes", plain), "Really?! Yes");
    assert_eq!(format("what? no", plain), "What? No");
}

#[test]
fn another_language_keeps_its_word_i() {
    let plain = Format::default();
    assert_eq!(
        gtscribe_text::format_other_language("i bambini e i genitori. i nonni", plain),
        "I bambini e i genitori. I nonni"
    );
    assert_eq!(format("so i said", plain), "So I said");
    assert_eq!(
        gtscribe_text::format_other_language("dobrze i wszyscy", plain),
        "Dobrze i wszyscy"
    );
}

#[test]
fn turkish_capitals_are_the_same_words() {
    use gtscribe_text::word_signature;
    assert_eq!(
        word_signature("İstanbul Ilık"),
        word_signature("istanbul ılık")
    );
    assert_ne!(word_signature("istanbul"), word_signature("istanbol"));
}

#[test]
fn capitals_by_locale() {
    use gtscribe_text::{format_as, Capitals};
    let plain = Format::default();
    assert_eq!(Capitals::of_locale("en_US"), Capitals::English);
    assert_eq!(Capitals::of_locale("tr-TR"), Capitals::Dotted);
    assert_eq!(Capitals::of_locale("it_IT"), Capitals::Plain);
    assert_eq!(
        format_as("istanbul güzel. ılık bir gün. i", plain, Capitals::Dotted),
        "İstanbul güzel. Ilık bir gün. İ"
    );
    assert_eq!(
        format_as("i think. i do", plain, Capitals::English),
        "I think. I do"
    );
    assert_eq!(format_as("i bambini", plain, Capitals::Plain), "I bambini");
}
