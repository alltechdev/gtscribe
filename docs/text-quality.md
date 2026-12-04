# Punctuation quality

The endpoint returns words without punctuation. `crates/gtscribe-punct` adds
sentence ends, question marks and commas with a small built-in English
model (0.79 MB, three hashed linear classifiers, no runtime dependencies).
`gtscribe-auto` then capitalizes, and falls back to plain capitalization if
the result would change any word. Text the recognizer already punctuated,
or that holds inline code, a URL or an email address, is only capitalized;
numbers such as `3.50`, `3,000` and `6:00` do not count as punctuation.

## Measured

Two test sets. Each utterance is lower-cased and stripped of punctuation,
then punctuated again and compared with the original.

- The category set, `tests/fixtures/punctuation-cases.tsv`: 154 hand-written
  dictation-style utterances in 16 categories.
- Held-out text: 41,524 utterances (1.02 million words) of one to four
  consecutive lines from the end of each training source (task-oriented
  dialogue, casual chat, sentences written to be read aloud, novels); never
  trained on.

```bash
cargo run --release -p gtscribe-punct --example eval -- tests/fixtures/punctuation-cases.tsv corpus/*.test.txt
```

| | Shipped before 4 Dec 2026 | Now |
|---|---|---|
| Category set: exactly right | 68 % | **73 %** |
| Category set: sentence ends right | 80 % | **81 %** |
| Category set: comma precision / recall | 60 % / 27 % | **72 % / 47 %** |
| Category set: question mark precision / recall | 93 % / 83 % | 89 % / **88 %** |
| Held-out: exactly right | 23.5 % | **36.5 %** |
| Held-out: sentence end F1 | 72.3 % | **82.0 %** |
| Held-out: question mark F1 | 58.6 % | **74.3 %** |
| Held-out: comma F1 | 23.0 % | **40.1 %** |

Category set, current model:

| Category | Cases | Exactly right | Sentence ends right |
|---|---|---|---|
| question | 15 | 100% | 100% |
| numbers | 10 | 100% | 100% |
| command | 8 | 100% | 100% |
| dates | 6 | 100% | 100% |
| names | 8 | 100% | 100% |
| fragment | 12 | 83% | 83% |
| contractions | 10 | 80% | 90% |
| mixed | 12 | 75% | 75% |
| statement | 15 | 73% | 73% |
| comma | 12 | 67% | 75% |
| notes | 6 | 67% | 67% |
| slang | 12 | 58% | 67% |
| email | 7 | 57% | 57% |
| runon | 5 | 40% | 40% |
| long | 5 | 20% | 20% |
| list | 11 | 9% | 100% |
| **All** | **154** | **73%** | **81%** |

Held-out text by source, current model (F1):

| Source | Exactly right | Sentence end | Question | Comma |
|---|---|---|---|---|
| Schema-Guided Dialogue | 53.0 % | 90.2 % | 83.6 % | 60.7 % |
| Taskmaster | 38.6 % | 82.3 % | 71.0 % | 44.3 % |
| Common Voice sentences | 29.3 % | 79.7 % | 23.5 % | 38.3 % |
| Topical-Chat | 26.5 % | 80.2 % | 70.1 % | 30.9 % |
| Gutenberg novels | 6.3 % | 43.9 % | 30.5 % | 6.0 % |

Every text source, including those this machine cannot download (Tatoeba,
TinyStories, C4 web text, novels from gutenberg.org), scored by the
`punctuation` workflow (run 47414288581): 85,493 held-out utterances, 2.35
million words. The sources not used in training show how the model does on
text unlike its training data; web text (C4) and older novels are the
hardest.

| Source | Utterances | Exactly right | Sentence end | Question | Comma |
|---|---|---|---|---|---|
| Schema-Guided Dialogue | 9,317 | 53.0 % | 90.2 % | 83.6 % | 60.7 % |
| Taskmaster | 11,808 | 38.6 % | 82.3 % | 71.0 % | 44.3 % |
| Tatoeba | 14,042 | 39.2 % | 81.0 % | 64.7 % | 30.2 % |
| Common Voice sentences | 14,042 | 29.3 % | 79.7 % | 23.5 % | 38.3 % |
| Topical-Chat | 5,550 | 26.5 % | 80.2 % | 70.1 % | 30.9 % |
| TinyStories (not trained on) | 14,041 | 28.4 % | 78.6 % | 57.1 % | 35.0 % |
| Gutenberg novels | 3,024 | 12.8 % | 58.8 % | 36.8 % | 13.4 % |
| C4 web text (not trained on) | 13,669 | 11.9 % | 60.2 % | 34.5 % | 19.5 % |
| **All** | **85,493** | **31.1 %** | **77.2 %** | **68.5 %** | **32.4 %** |

## Where it is weak

- Commas: still few (recall 30 % on held-out text, 47 % on the category
  set), and lists mostly get none (1 of 11 exact).
- Long dictation and run-ons: one wrong boundary makes the whole utterance
  wrong (1 of 5 long cases exact).
- Literary prose (Gutenberg): long sentences with semicolons and dialogue.
- Rhetorical structures: the JFK clip comes out as "And so my fellow
  Americans ask not. What your country can do for you? Ask what you can do
  for your country." (the previous model put a question mark after "for
  you" as well).

This is not good enough to call finished. The larger model in
`crates/gtscribe-punct-large` exists to close this gap; it has not been
evaluated yet.

## Training

The first model was trained on 2.0 million Tatoeba sentences (short
everyday sentences). The current one starts from its weights and continues
on conversational and read-aloud text, two passes at a low learning rate,
so what it learned from Tatoeba (not reachable from the current training
machine) is kept as a starting point:

| Source | Licence | Weight | Training utterances |
|---|---|---|---|
| Schema-Guided Dialogue | CC BY-SA 4.0 | 1 | 168,546 |
| Taskmaster-1 and -2 | CC BY 4.0 | 1 | 213,304 |
| Topical-Chat | CDLA-Sharing 1.0 | 1 | 100,654 |
| Common Voice sentence collection | CC0 | 0.5 | 392,694 |

Gutenberg novels were tried as well and left out: with them the category
set and the held-out dialogue both scored lower. Training from zero on the
same text, without the Tatoeba start, did better on held-out text (35.2 %
exact) but worse on the category set (64 %).

```bash
scripts/prepare-text-download.sh text        # sources whose host is unreachable are skipped
scripts/prepare-text-corpus.sh text corpus
cargo run --release -p gtscribe-punct --example train -- \
  corpus/sgd:1,corpus/taskmaster:1,corpus/topical:1,corpus/commonvoice:0.5 en.bin \
  --init crates/gtscribe-punct/model/en.bin --epochs 2 --lr 0.1
```

The comma threshold is set for 75 % precision on the tuning text
(`--comma-precision 0.75`). Lower targets were measured: 0.70 and 0.65 raise
held-out comma recall to 34 % and 38 % (F1 42.5 % and 43.9 %) but drop its
precision to 57 % and 52 %; a wrong comma reads worse than a missing one, so
0.75 stays.

Lists were tried two ways and not kept. A comma feature marking runs of
content words before "and"/"or" changed nothing. Repeating the 41,000
training lines that hold a simple list (weight 2 or 5 on top of the rest)
raised the category set's lists from 1 to 3 or 4 of 11, but cost about a
point of exact matches and two of comma F1 on the 41,524 held-out
utterances.

To score another model on exactly the same utterances, `eval --inputs DIR`
writes them unpunctuated, one per line; punctuate each file into
`DIR/<set>.out.txt` and run `eval --predictions DIR`. `--limit N` takes the
first N utterances of each held-out set. The `punctuation` GitHub workflow
does this for the large model, on every text source including those this
machine cannot download.

`--init` continues from an existing model; `examples/merge.rs` blends two
models instead (tried, worse than continuing); `examples/punctuate.rs`
punctuates lines from standard input.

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
| JFK, real partials | 43 | 26 | 0 |
| LibriSpeech, one utterance each (2,620) | 52,400 | 51,181 | 0 |
| LibriSpeech, four utterances in a row (655) | 52,400 | 55,330 | 0 |
| Punctuation cases, several sentences (46) | 587 | 546 | 0 |

The cost is that marks appear a few words late. Of the marks shown in the
last partial, 13 % (LibriSpeech), 15 % (four in a row) and 4 % (cases)
differ in the final result, which sees the whole utterance (10 %, 12 % and
0 % with the previous model, which placed fewer commas). Holding two,
three, five or six words was also measured with the previous model
(`-- 2 3 4 5 6`): fewer words
gave more such disagreements (13 % with two), more words gave more
retractions on long dictation and no better marks.

A number written as `3,000`, `3.50` or `6:00` is not punctuation: before
this was handled, such a transcript counted as already punctuated and was
only capitalized, and it caused all the remaining retractions (10 and 53 in
the LibriSpeech rows; 17 of the 2,620 transcripts contain one).
