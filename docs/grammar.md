# Grammar correction

`crates/gtscribe-grammar` fixes grammar slips in dictated English. It is
pure Rust with no model and no data files, so it runs wherever the core
runs, including low-end phones.

It only changes text when the fix is certain. Anything with more than one
plausible fix ("she go yesterday": goes or went) is reported by
`suggestions()` but never applied by `correct()`.

## What it fixes

| Kind | Example |
|---|---|
| Subject-verb agreement | they was → they were, he don't → he doesn't, he go → he goes |
| Verb form after an auxiliary | have went → have gone, didn't saw → didn't see, can sings → can sing, could of → could have |
| a / an | a apple → an apple, an university → a university |
| its / it's, their / there / they're, your / you're, to / too, then / than | only in contexts where one reading is impossible |
| Missing apostrophe | dont → don't, im → I'm |
| Doubled word | the the → the |

## What it never changes

- inline code, URLs, email addresses, decimals
- numbers, number words and negations
- capitalization, and capitalized words inside a sentence (names)
- spelling and style
- words that are not in its closed word lists

## Measured

`tests/fixtures/grammar-cases.tsv`, 291 rows, run by
`cargo test -p gtscribe-grammar`:

| Rows | Result |
|---|---|
| 157 with an error | 157 fixed exactly as expected |
| 119 correct sentences | 119 unchanged |
| 15 ambiguous sentences | 15 unchanged |

A second pass over its own output changes nothing.

These rows were written alongside the rules, so the score shows the rules
do what they intend, not how they do on unseen text.

On unseen text: the 2,620 transcripts Google returned for LibriSpeech
test-clean (52,400 words, `docs/evidence/librispeech-test-clean.jsonl`),
run through `cargo run --release -p gtscribe-grammar --example scan`:

| Run | Lines changed | Wrong changes |
|---|---|---|
| First version of the rules | 4 | 3 |
| After fixing those three | 1 ("did he gave" → "did he give") | 0 |

The three wrong changes are now rows in the case file. That corpus is read
books, so it has few of the slips the rules target; conversational
transcripts and a comparison with other checkers are not measured yet.

## Use

- Rust: `gtscribe_grammar::correct(text)`, or
  `gtscribe_auto::auto_format_corrected(raw)` for punctuation plus grammar.
- CLI: `gtscribe transcribe FILE --text-mode auto --grammar` (final result
  only; partials get punctuation but are not corrected).
- C: `gts_format(text, GTS_FORMAT_AUTO_GRAMMAR, 1)`.
- Java: `Gtscribe.format(text, Gtscribe.FORMAT_AUTO_GRAMMAR, true)`.
- Relay: `gtscribe-server --punctuate --grammar` (final result only).

Each of these is covered by a check: C and Java in their live test
programs, the relay in its unit tests.
