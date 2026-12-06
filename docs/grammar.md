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

`tests/fixtures/grammar-cases.tsv`, 296 rows, run by
`cargo test -p gtscribe-grammar`:

| Rows | Result |
|---|---|
| 159 with an error | 159 fixed exactly as expected |
| 122 correct sentences | 122 unchanged |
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
books, so it has few of the slips the rules target.

Conversation: the 1,373 transcripts Google returned for the EdAcc test set
(two people talking, many accents, 16,864 words; see docs/accuracy.md):

| Run | Lines changed | Wrong changes |
|---|---|---|
| Rules as they were | 61 | 3 ("had a I mean" → "an I", "as a it's" → "an it's", "a always" → "an always") |
| After fixing those | 58 | 0 in English; 1 on a Spanish word ("like a esta" → "an esta") |

Those 58 lines hold 61 changes: 56 are a word said twice or more ("the
the", "I I", "in in in"), the commonest slip in real speech; the others
are "is a awesome" (twice), "did you ever tried", "they was able" and the
Spanish word. "a" before a word that
cannot follow an article is now left alone, since in speech it is nearly
always the speaker starting over.

## Compared with LanguageTool

LanguageTool 6.8 (from Maven Central, `language-en`, English US), 6
December 2026: every match's first suggestion applied, in two settings.
"Grammar" has only its grammar rules (spelling, capitals, punctuation,
typography and style off: recognized text has no spelling mistakes and
its capitals and marks come from elsewhere). "Wide" adds its spelling,
confused-word and miscellaneous rules (among them the repeated word).

The case file (296 rows; written alongside gtscribe's rules, so it
favours them):

| | Errors fixed exactly (of 159) | Correct sentences changed (of 122) | Ambiguous changed (of 15) |
|---|---|---|---|
| gtscribe | 159 | 0 | 0 |
| LanguageTool, grammar | 73 | 5 | 11 |
| LanguageTool, wide | 130 | 12 | 13 |

Its changes to correct sentences include "Give it it back" → "Give it is
back", "We had a I mean we had two cars" → "We had a mean we had two
cars" and "If you need more then call me" → "... more than call me"; to
the ambiguous ones, "She go yesterday" → "She goes yesterday".

Unseen text, judged against what was said: each changed transcript is
compared with the human reference, and the change counts as closer or
further by word edit distance.

LibriSpeech test-clean, 2,620 transcripts of read books (the reference
is the book's text, so a change away from it is nearly always wrong):

| | Lines changed | Closer | Further | Neither |
|---|---|---|---|---|
| gtscribe | 1 | 0 | 1 | 0 |
| LanguageTool, grammar | 91 | 6 | 72 | 13 |
| LanguageTool, wide | 343 | 38 | 151 | 154 |

gtscribe's one change is "did he gave" → "did he give", where the
recognizer had misheard "these he gave". LanguageTool's are mostly older
English that is correct ("if it be not" → "is not", "he had not time" →
"no time", "I well knows" → "know") and words the recognizer misheard;
in the wide setting, names and rare words respelled as well.

EdAcc, 981 transcripts of conversation (the references are verbatim, so
they keep the speakers' own slips: there, a right fix also counts as
further). Removing a word said twice is counted on its own:

| | Lines with only a repeated word removed | Other changes | Closer | Further | Neither |
|---|---|---|---|---|---|
| gtscribe | 53 | 5 | 2 | 2 | 1 |
| LanguageTool, grammar | 43 | 82 | 12 | 55 | 15 |
| LanguageTool, wide | 114 | 142 | 21 | 77 | 44 |

gtscribe's two "further" changes are the speakers' own slips put right
("did you ever tried" → "try", "they was able" → "they were"). So on text
nobody wrote rules for, gtscribe changes little and is right when it
does; LanguageTool finds more kinds of error but changes many lines that
were right, which in speech recognition output, read without checking,
does more harm than good. It is a checker for a writer to review, not
something to apply to dictation by itself.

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
