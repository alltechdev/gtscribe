//! The two browser clients (the relay's own and the Discourse component's)
//! carry the same audio conversion.

fn resampler(source: &str) -> String {
    let from = source
        .find("function makeResampler")
        .expect("makeResampler");
    let to = from + source[from..].find("const WORKLET").expect("WORKLET");
    source[from..to]
        .lines()
        // Comments differ in how they are wrapped; code may not.
        .map(|line| line.split("//").next().unwrap_or("").trim())
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn discourse_client_has_the_relay_clients_resampler() {
    let relay = gtscribe_server::CLIENT_JS;
    let discourse =
        include_str!("../../../discourse-gtscribe/javascripts/discourse/lib/gtscribe-client.js");
    let (a, b) = (resampler(relay), resampler(discourse));
    assert!(
        a.contains("Math.sin") && a.len() > 800,
        "not the filter: {a}"
    );
    assert_eq!(a, b);
    // Definition, worklet and fallback in both; the relay's client also
    // converts recordings.
    for (source, uses) in [(relay, 4), (discourse, 3)] {
        // Neither goes back to picking samples without filtering.
        assert!(!source.contains("ratio = sampleRate / 16000"));
        // The worklet names the function itself (minifiers rename it here).
        assert!(source.contains("\"const makeResampler = \" + makeResampler.toString()"));
        assert_eq!(source.matches("makeResampler(").count(), uses);
    }
}
