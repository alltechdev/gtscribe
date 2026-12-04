# Punctuation quality

The endpoint returns words without punctuation. `crates/gtscribe-punct` adds
sentence ends, question marks and commas with a small built-in English
model (0.79 MB, three hashed linear classifiers, no runtime dependencies).
`gtscribe-auto` then capitalizes, and falls back to plain capitalization if
the result would change any word. Text the recognizer already punctuated,
or that holds inline code, a URL or an email address, is only capitalized;
numbers such as `3.50`, `3,000` and `6:00` do not count as punctuation.

## Measured

Category test set, `tests/fixtures/punctuation-cases.tsv`, 154 utterances.
Each is lower-cased and stripped of punctuation, then punctuated again.

```bash
cargo run --release -p gtscribe-punct --example eval -- tests/fixtures/punctuation-cases.tsv
```

| Category | Cases | Exactly right | Sentence ends right |
|---|---|---|---|
| question | 15 | 100% | 100% |
| numbers | 10 | 100% | 100% |
| command | 8 | 100% | 100% |
| dates | 6 | 100% | 100% |
| names | 8 | 88% | 100% |
| statement | 15 | 80% | 80% |
| fragment | 12 | 75% | 75% |
| mixed | 12 | 75% | 75% |
| email | 7 | 71% | 86% |
| contractions | 10 | 70% | 80% |
| comma | 12 | 67% | 67% |
| notes | 6 | 67% | 67% |
| runon | 5 | 40% | 40% |
| slang | 12 | 25% | 42% |
| list | 11 | 0% | 100% |
| long | 5 | 0% | 40% |
| **All** | **154** | **68%** | **80%** |

Per mark, over all cases:

| Mark | Precision | Recall |
|---|---|---|
| Sentence end | 94% | 91% |
| Question mark | 93% | 83% |
| Comma | 60% | 27% |

## Where it is weak

- Commas: it places few, and lists get none (0 of 11 lists exact).
- Long dictation (several sentences in one utterance) and run-ons: one
  wrong boundary makes the whole utterance wrong.
- Slang and casual speech.

This is not good enough to call finished. The larger model in
`crates/gtscribe-punct-large` exists to close this gap; it has not been
evaluated yet.

## Partial results

Punctuating every partial result from scratch makes marks flicker: the
model has seen nothing after the newest words, so it ends each partial with
a period and then takes it back when the speaker goes on.
`gtscribe_auto::LivePunctuator` shows a mark only once four words follow it
(`LIVE_HOLD_WORDS`) and keeps it while the recognizer keeps the words around
it. The final result is punctuated as before. It is used by the relay with
`--punctuate`, by the CLI's partial lines with `--text-mode auto` and by the
Android sample app, and is available as `gts_live_*` in C and
`Gtscribe.LivePunctuation` in Java.

Measured with `cargo run --release -p gtscribe-auto --example flicker`. Real
partials come from the saved JFK response; the other sequences grow one
word at a time from the LibriSpeech transcripts and from the multi-sentence
punctuation cases. A retraction is a mark shown after a word that is still
there, unchanged and not last, in the next partial, without that mark.

| Sequences | Partials | Retractions, every partial punctuated | Retractions, live |
|---|---|---|---|
| JFK, real partials | 43 | 21 | 0 |
| LibriSpeech, one utterance each (2,620) | 52,400 | 50,970 | 0 |
| LibriSpeech, four utterances in a row (655) | 52,400 | 54,819 | 0 |
| Punctuation cases, several sentences (46) | 587 | 554 | 2 |

The cost is that marks appear a few words late. Of the marks shown in the
last partial, 10 % (LibriSpeech), 12 % (four in a row) and 0 % (cases)
differ in the final result, which sees the whole utterance. Holding two,
three, five or six words was also measured (`-- 2 3 4 5 6`): fewer words
gave more such disagreements (13 % with two), more words gave more
retractions on long dictation and no better marks.

A number written as `3,000`, `3.50` or `6:00` is not punctuation: before
this was handled, such a transcript counted as already punctuated and was
only capitalized, and it caused all the remaining retractions (10 and 53 in
the LibriSpeech rows; 17 of the 2,620 transcripts contain one).
