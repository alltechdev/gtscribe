//! Every row of tests/fixtures/grammar-cases.tsv: rows that need a fix get
//! exactly the expected text, "correct" and "ambiguous" rows do not change.

use std::collections::BTreeMap;

#[test]
fn grammar_cases() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/grammar-cases.tsv"
    );
    let data = std::fs::read_to_string(path).unwrap();
    let mut totals: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    let mut failures = Vec::new();
    for line in data
        .lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
    {
        let cols: Vec<&str> = line.split('\t').collect();
        assert_eq!(cols.len(), 3, "bad row: {line}");
        let (out, applied) = gtscribe_grammar::correct(cols[1]);
        for s in &applied {
            assert_eq!(&cols[1][s.start..s.end], s.original, "offsets: {line}");
        }
        let t = totals.entry(cols[0].to_string()).or_default();
        t.1 += 1;
        if out == cols[2] {
            t.0 += 1;
        } else {
            failures.push(format!(
                "[{}] {:?} -> {:?}, expected {:?}",
                cols[0], cols[1], out, cols[2]
            ));
        }
    }
    for (category, (ok, all)) in &totals {
        println!("{category}: {ok}/{all}");
    }
    assert!(
        failures.is_empty(),
        "{} failed:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn second_pass_changes_nothing() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/grammar-cases.tsv"
    );
    let data = std::fs::read_to_string(path).unwrap();
    for line in data
        .lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
    {
        let input = line.split('\t').nth(1).unwrap();
        let once = gtscribe_grammar::correct(input).0;
        assert_eq!(
            gtscribe_grammar::correct(&once).0,
            once,
            "not stable: {input}"
        );
    }
}
