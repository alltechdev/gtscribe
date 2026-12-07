# Punctuation quality

The speech service returns words without punctuation. gtscribe adds
sentence ends, question marks and commas on the device, with small models
that need no network and no runtime dependencies: built in for English
(0.61 MB), and a model file for each of 16 more languages (`models/`).

## In short

- **How to turn it on:** `--text-mode auto` in the CLI, `--punctuate` on
  the relay, format mode 2 in C and Java; for partial results the live
  punctuator (`LivePunctuator` in Rust, `gts_live_*` in C,
  `LivePunctuation` in Java, .NET and Swift), whose marks settle instead
  of flickering. Give it the audio too, and it uses pauses and how the voice
  falls and rises to place marks.
- **How good it is**, on speech recognized live:

  | Speech | Sentence ends (F1) | Commas |
  |---|---|---|
  | Single read sentences (2,017 LibriSpeech utterances) | 88.5 % | 53 % of those written right, 53 % of the reference's found |
  | Long read dictation (299 recordings, ~120 words each) | 69.1 % (56.2 % from the words alone) | 42 % right, 59 % found |
  | Parliament speeches (1,645 VoxPopuli segments) | 89.5 % | 45 % F1 |
  | Earnings calls (832 stretches, 11 hours, many accents) | 55.9 % | 40 % F1 |
  | 16 other languages (FLEURS dev, every recording) | 82.6 to 93.5 % | see [Other languages](#other-languages) |

- **Where it is weak:** in long and spontaneous speech, about half the
  sentence ends are still missed or written as commas, and a speaker's long
  stop in the middle of a sentence (Kennedy's "ask not") can get a full
  stop. See [Where it is weak](#where-it-is-weak).
- **What it never does:** change a word. `gtscribe-auto` then capitalizes,
  and falls back to plain capitalization if the result would change any
  word. Text the recognizer already punctuated, or that holds inline code,
  a URL or an email address, is only capitalized; numbers such as `3.50`,
  `3,000` and `6:00` do not count as punctuation.

The rest of this page is the record of how the models were built,
measured and improved, and the data behind every figure.

## History of the English model

Since 5 December 2026 the built-in English model is the recurrent model
described under [A recurrent model](#a-recurrent-model), which reads the
whole utterance: 38.8 % of 43,741 held-out utterances exactly right where
the model before it had 35.4 %, sentence end F1 86.0 % against 81.2 %, and
on speech recognized live 32.3 % against 20.6 % (FLEURS) and 29.8 % against
24.5 % (LibriSpeech). The model before it (0.79 MB, three hashed linear
classifiers) is kept as `crates/gtscribe-punct/model/en-linear.bin`, and
"the built-in model" in the sections up to that one means it.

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

| | Shipped before 4 Dec 2026 | Retrained model | With the list rule (now) |
|---|---|---|---|
| Category set: exactly right | 68 % | 73 % | **79 %** |
| Category set: sentence ends right | 80 % | 81 % | **81 %** |
| Category set: comma precision / recall | 60 % / 27 % | 72 % / 47 % | **82 % / 73 %** |
| Category set: question mark precision / recall | 93 % / 83 % | 89 % / 88 % | 89 % / **88 %** |
| Held-out: exactly right | 23.5 % | **36.5 %** | not rerun |
| Held-out: sentence end F1 | 72.3 % | **82.0 %** | not rerun |
| Held-out: question mark F1 | 58.6 % | **74.3 %** | not rerun |
| Held-out: comma F1 | 23.0 % | **40.1 %** | not rerun |

The list rule (`gtscribe_punct::list_commas`, applied after the model) puts
commas between two or more known things of one kind before "and" or "or"
("eggs, milk, bread and butter"; colours, days, languages, places, foods,
plurals...), when a word that takes a list comes before them. The list
category went from 1 of 11 to 10 of 11. The rule was written with those
11 cases in view, so that jump shows it works on them, not how often lists
in real dictation match it. On the 85,493 held-out utterances below it
changes little, in the right direction: comma precision 60.5 % to 60.7 %,
recall 22.1 % to 22.3 %, the share exactly right unchanged (31.1 %).

The held-out column was not rerun on the same 41,524 utterances after the
list rule. The copy of those five sources on the development machine now
cuts into 43,825 utterances (1.10 million words); on it the current model
with the rule gets 35.8 % exactly right, sentence end F1 81.1 %, question
mark F1 73.3 %, comma F1 38.6 % (precision 62.1 %, recall 28.0 %), at 2.3
microseconds per word.

A comma rule for "and", "but", "so" and "or" was looked at and not built.
The comma the model misses most often is the one before "and" (8,165 in
the references of all held-out sources, 323 found). But the references do
not agree with each other there: where the model put nothing before "and",
a comma stood in 11 % of the places after a clause of six words or more,
and even before "and he" in only 46 %; before "but", 45 %. No context made
of the conjunction, the word after it and the length of the clause before
it reaches one comma in two, so any such rule would add more commas that
the references lack than commas they have. What decides these commas in
speech is the pause, which the timed mode uses.

A second rule (`gtscribe_punct::embedded_questions`) handles questions
inside statements. The model sees a few words around each gap, so a
question word in mid-sentence looks to it like the start of a question:
it wrote "I am not sure. Which one is better?" and "Tell me what you think
about the proposal?". The rule takes back a sentence end between a verb
that takes such a clause ("ask", "tell me", "know", "not sure", "wonder",
"figure out"...) and the question word when the model took the rest for a
question, and turns a question mark into a full stop after a sentence that
is built as a statement and only reports a question. It leaves alone
anything in question order ("Do you know where the station is?", "I don't
know. What do you think?", "I'm wondering, what is their record?"),
sentences said to "you" ("You know what I mean?"), tags ("..., right?")
and places where the speaker paused. It changes well under 1 % of
utterances. Measured on the same text as above:

| | Before | With the rule |
|---|---|---|
| Category set: sentence ends right | 81 % | 82 % |
| Category set: question mark precision / recall | 89 % / 88 % | 91 % / 88 % |
| Five sources (43,825 utterances): question mark precision / recall | 73.9 % / 72.7 % | 74.5 % / 72.3 % |
| All sources (129,574 utterances): question mark F1 | 70.4 % | 70.6 % |
| All sources: exactly right | 32.8 % | 32.9 % |

The gain on running text is small, because writers do not agree with the
grammar books: about half of the sentences of the kind "I wonder if that is
unique to Canada" end with a question mark in chat transcripts.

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
| list | 11 | 91% | 100% |
| **All** | **154** | **79%** | **81%** |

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
| Taskmaster | 11,808 | 38.6 % | 82.3 % | 71.0 % | 44.4 % |
| Tatoeba | 14,042 | 39.2 % | 81.0 % | 64.7 % | 30.5 % |
| Common Voice sentences | 14,042 | 29.4 % | 79.7 % | 23.5 % | 38.7 % |
| Topical-Chat | 5,550 | 26.5 % | 80.2 % | 70.1 % | 30.9 % |
| TinyStories (not trained on) | 14,041 | 28.4 % | 78.6 % | 57.1 % | 35.4 % |
| Gutenberg novels | 3,024 | 12.8 % | 58.8 % | 36.8 % | 13.6 % |
| C4 web text (not trained on) | 13,669 | 11.9 % | 60.2 % | 34.5 % | 19.8 % |
| **All** | **85,493** | **31.1 %** | **77.2 %** | **68.5 %** | **32.6 %** |

The optional large model (`gtscribe-punct-large`,
punctuation_fullstop_truecase_english, 209 MB) on the same first 2,000
utterances of each source (run 47415921322):

| First 2,000 of each source (16,000) | Linear model (0.79 MB, built in then) | Large (209 MB) | Recurrent model (0.61 MB, built in now) |
|---|---|---|---|
| Exactly right | 30.9 % | 32.5 % | **37.6 %** |
| Sentence end F1 | 76.9 % | 82.6 % | **84.8 %** |
| Question mark F1 | 69.2 % | 76.9 % | **79.6 %** |
| Comma F1 | 31.5 % | **55.1 %** | 44.7 % |
| Category set, exactly right | 73 % | 81 % | **87 %** |
| Peak memory | a few MB | 5.5 GB (430 MB since 6 December) | a few MB |
| Time per utterance | under 0.1 ms | about 37 ms (CI runner) | about 1 ms |

(The last column was measured on 5 December on the same 16,000
utterances; the linear model gives the same 30.9 % there as on CI. Three
of the eight sources, C4, TinyStories and Gutenberg, are kinds of text
the recurrent model was trained on and the linear one was not; what the
large model was trained on is its makers' business.)

The large model places far more commas than either (recall 64 %, precision
49 %; the recurrent model 35 % and 63 %) and was better than the linear
model on every source except Schema-Guided Dialogue and Taskmaster. Its
memory rules it out on phones, and since the recurrent model it no
longer has an advantage in sentence ends to offer a desktop or the relay
either; commas are what it would still add.

## Where it is weak

- Commas: still few on running text (recall 22 % over all held-out
  sources); lists are found only when their items are in the rule's word
  lists.
- Long dictation and run-ons: one wrong boundary makes the whole utterance
  wrong (1 of 5 long cases exact).
- Literary prose (Gutenberg): long sentences with semicolons and dialogue.
- Capitals the recognizer adds inside sentences: still 5.5 % of words.
- Rhetorical structures. The model's own marks for the JFK clip are "And
  so my fellow Americans ask not. What your country can do for you? Ask
  what you can do for your country."; the rule for questions inside
  statements (below) turns that into "And so my fellow Americans ask not
  what your country can do for you. Ask what you can do for your
  country." A semicolon, as the speech is usually printed, is beyond it.

This is not good enough to call finished. The larger model
(`crates/gtscribe-punct-large`, measured above) closes part of the gap on
commas, at a memory cost that rules it out on phones.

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

## A recurrent model

The built-in model looks at a few words on either side of a gap. Whether a
comma belongs there often depends on more: where the clause began, what
kind of sentence it is. `gtscribe_punct::recurrent` is a model that reads
the whole utterance: every word becomes a vector (the sum of one found by
hashing the word and one found by hashing its last three letters, so
there is no word list), a recurrent layer (GRU) reads the words from the
left and another from the right, and for the gap after each word the two
states at that point decide between nothing, a comma, a full stop and a
question mark. Every weight is stored as one byte.

It is trained by `examples/nn.rs`, in Rust, on the same text as the
built-in model and scored on the same held-out utterances. The trainer
writes checkpoints and goes on from them, so training can be spread over
several sittings; a run that was stopped and resumed ends with exactly the
weights of one that was not.

Checked before trusting any number from it: `nn --check` compares the
gradient at every kind of weight with differences of the loss (largest
disagreement 1.8 %, which is what 32-bit arithmetic gives), and the model
file the library reads with what the trainer itself computes (probabilities
0.001 apart).

Training it takes longer than one sitting on the development machine, so
it was measured as it went. In the table "Built-in" is the linear model
that was built in until then. Two snapshots of one run (128 units
in each layer, 0.61 MB against 0.79 MB), after 100,000 and after 350,000
of the 1.27 million training utterances of one pass, with the comma
threshold at 0.45:

| | Built-in | At 100,000 | At 350,000 |
|---|---|---|---|
| Category set: exactly right | 79 % | 82 % | **87 %** |
| Category set: sentence ends right | 82 % | 84 % | **90 %** |
| Category set: comma precision / recall | 82 % / 73 % | 94 % / 73 % | **92 % / 76 %** |
| Category set: question mark precision / recall | 91 % / 88 % | 100 % / 83 % | **100 % / 88 %** |
| Held-out (43,741 utterances): exactly right | 35.4 % | 33.6 % | **36.7 %** |
| Held-out: sentence end F1 | 81.2 % | 82.7 % | **84.6 %** |
| Held-out: question mark F1 | 73.7 % | 75.9 % | **79.5 %** |
| Held-out: comma precision / recall | 62.1 % / 28.1 % | 58.8 % / 30.0 % | 60.8 % / **33.6 %** |
| 400 live clips, text only: sentence end F1 | 71.8 % | 80.2 % | 79.5 % |
| 400 live clips, with pauses: sentence end F1 | 84.2 % | 92.5 % | **93.8 %** |
| 400 live clips, with pauses: comma F1 | 37.9 % | 41.9 % | **43.2 %** |
| 400 live clips, with pauses: exactly right | 24.5 % | 26.2 % | **27.5 %** |

By source, exactly right at 350,000 against the built-in model: 51.1 %
against 53.0 % on Schema-Guided Dialogue (the one set where it is still
behind), 39.6 % against 38.6 % on Taskmaster, 26.4 % against 26.7 % on
casual chat, 33.6 % against 29.4 % on read sentences, 14.6 % against
12.8 % on novels. What it does that the built-in model cannot is end a
sentence where nothing nearby marks it: "It's late. I'm going to bed.",
"I'm running late. Can you start without me?", "He said it might be the
battery. I'll know more tomorrow." all come out right, and the built-in
model writes each as one sentence. The live clips (the recognizer's own
words for 400 LibriSpeech utterances, with the pauses measured in them;
see below) are where that shows most, with pause weights fitted for each
model the same way. It also makes mistakes of its own: from the text
alone the second snapshot writes "what your country can do for. You. Ask
what you can do for your country."

In partial results (`flicker --every=20`: 131 LibriSpeech transcripts
growing a word at a time, alone and four in a row) no model takes a mark
back. Marks shown that the final text contradicts, for four in a row:
12.7 % built-in, 10.3 % and 14.5 % for the snapshots; final marks already
on screen before the end: 75.4 %, 86.5 % and 77.8 %.

The second snapshot became the built-in model on 5 December: it was
ahead on the category set, on held-out text as a whole and on live clips,
at the price of 42 microseconds per word instead of 2.3. The finished run
(one pass over 1.37 million utterances) replaced it the same day:

| | Linear model | At 350,000 | Finished (built in) |
|---|---|---|---|
| Category set: exactly right | 79 % | 87 % | 86 % |
| Category set: comma precision / recall | 82 % / 73 % | 92 % / 76 % | 94 % / 76 % |
| Category set: question mark precision / recall | 91 % / 88 % | 100 % / 88 % | 100 % / 90 % |
| Held-out: exactly right | 35.4 % | 36.7 % | **38.8 %** |
| Held-out: sentence end F1 | 81.2 % | 84.6 % | **86.0 %** |
| Held-out: question mark F1 | 73.7 % | 79.5 % | **81.7 %** |
| Held-out: comma precision / recall | 62.1 % / 28.1 % | 60.8 % / 33.6 % | **62.6 % / 35.1 %** |
| Schema-Guided Dialogue: exactly right | 53.0 % | 51.1 % | **54.4 %** |
| Taskmaster | 38.6 % | 39.6 % | **41.1 %** |
| Casual chat | 26.7 % | 26.4 % | **28.1 %** |
| Read sentences | 29.4 % | 33.6 % | **35.9 %** |
| Novels | 12.8 % | 14.6 % | **15.3 %** |
| 400 LibriSpeech live clips with pauses: exactly right | 24.5 % | 29.0 % | **29.8 %** |
| the same: sentence end F1 | 84.2 % | 90.4 % | **91.5 %** |
| the same: comma precision / recall | 38.6 % / 37.3 % | 49.3 % / 23.7 % | **53.7 % / 26.7 %** |
| 647 FLEURS live clips with pauses: exactly right | 20.6 % | 30.0 % | **32.3 %** |
| the same: sentence end F1 | 76.3 % | 84.0 % | **85.6 %** |
| the same: comma precision / recall | 40.8 % / 28.3 % | 52.4 % / 32.1 % | **56.1 % / 32.2 %** |
| Partial results, four in a row: shown marks the final text contradicts | 12.7 % | 14.5 % | **12.5 %** |
| the same, single utterances | 10.9 % | 0.0 % | 5.1 % |

(Live clips: the recurrent models with the pause weights that are the
default now, the linear model with weights fitted for it. No model takes
a mark back in partial results. The two rows on partial results are from
every twentieth transcript.)

A second pass over the same text was started and scored a third of the
way through (435,000 utterances into it), at the same comma threshold: on
held-out text 39.2 % exactly right against 38.8 % (with the threshold the
trainer picked for it, 0.40), but 85 % against 86 % on the category set,
28.5 % against 29.8 % on the LibriSpeech live clips and 32.6 % against
32.3 % on the FLEURS ones. Nothing in that says more passes over this
text help; it was stopped. More and other text did:

**A wider mix.** The model went on training, from where the one pass
ended, on 722,000 utterances of which 300,000 were of kinds it had not
seen: web text (C4, 168,000), novels (Project Gutenberg, 55,000) and
children's stories (TinyStories, 78,000), with less of the five dialogue
and sentence sources (422,000 together). That is the built-in model now.

| | One pass, five sources | After the wider mix (built in) |
|---|---|---|
| Category set: exactly right | 86 % | **87 %** |
| Category set: comma precision / recall | 94 % / 76 % | 97 % / 73 % |
| 400 LibriSpeech live clips with pauses: exactly right | 29.8 % | **31.2 %** |
| the same: sentence end F1 | 91.5 % | **93.0 %** |
| the same: comma precision / recall | 53.7 % / 26.7 % | **55.4 % / 36.5 %** |
| 647 FLEURS live clips with pauses: exactly right | 32.3 % | **33.1 %** |
| the same: sentence end F1 | 85.6 % | **87.8 %** |
| the same: comma precision / recall | 56.1 % / 32.2 % | 54.2 % / 35.6 % |
| Web text, held out (13,669 utterances): exactly right | 16.1 % | **17.5 %** |
| Stories, held out (14,041): exactly right | 35.6 % | **54.2 %** |
| The five earlier held-out sets (43,741): exactly right | **38.8 %** | 37.6 % |
| the same: sentence end F1 | **86.0 %** | 85.8 % |
| the same: comma precision / recall | 62.6 % / 35.1 % | 61.0 % / 37.0 % |
| Schema-Guided Dialogue / Taskmaster: exactly right | **54.4 % / 41.1 %** | 52.2 % / 38.6 % |
| Read sentences / novels | 35.9 % / 15.3 % | 35.5 % / **16.0 %** |

It gives up two points on task-oriented dialogue text, which it now sees
less of, and gains on everything that was recognized from speech and on
both kinds of text it had never been scored on; over all seven held-out
sets 37.0 % against 33.8 % exactly right. Speech is what this is for, so
the wider model is built in. Forty FLEURS sentences sent live in real
time before and after the change: 55 sentence ends written before and 48
after where the references have 44, the right number of them in 28 and
then 32 of the 40, and 33 then 43 commas where the references have 53
("...mangrove belt in the world. Stretching 80 km..." and "...the
territory of Hong Kong. Its name and is..." are each one sentence now).

**A larger set of live clips, used for nothing before.** (The pauses in
these files were placed one word late in one case out of six; see the
correction under "Long dictation" below. The comparisons between models
stand, the absolute figures with pauses are a little off.) To check all of
this on speech that no weight or choice here was fitted to, the other
2,017 LibriSpeech test-clean recordings that have punctuated references
were recognized live (5 December, with partial results) and scored with
their pauses:

| 2,017 live clips, with pauses (comma weight 6) | Exactly right | Sentence end F1 | Comma precision / recall |
|---|---|---|---|
| Linear model | 26.5 % | 86.1 % | 55.1 % / 19.1 % |
| Recurrent, one pass over five sources | 29.4 % | 91.4 % | 56.1 % / 25.6 % |
| **After the wider mix (built in)** | **30.9 %** | **92.6 %** | 55.7 % / **32.5 %** |
| After the third stage (below) | 30.6 % | 92.5 % | 55.8 % / 32.3 % |

With three sets of clips the comma weight was looked at once more, for
the built-in model (exactly right / sentence end F1 / comma precision on
the 2,017, the 400 and the FLEURS clips):

| Comma weight | 2,017 LibriSpeech | 400 LibriSpeech | 647 FLEURS |
|---|---|---|---|
| 4 | 31.5 % / 92.2 % / 60.2 % | 30.0 % / 91.9 % / 59.1 % | 34.5 % / 87.6 % / 58.4 % |
| **5 (now)** | 31.2 % / 92.5 % / 57.3 % | 30.8 % / 92.6 % / 57.6 % | 34.2 % / 87.9 % / 56.7 % |
| 6 (the table above) | 30.9 % / 92.6 % / 55.7 % | 31.2 % / 93.0 % / 55.6 % | 33.2 % / 87.8 % / 54.4 % |

Five keeps the sentence ends of six and gets more right overall (31.8 %
of all 3,064 clips against 31.4 %; four: 31.9 %, with sentence ends a
little worse).

The model's own comma threshold (0.45) was moved as well: at 0.35, 0.40,
0.50 and 0.55 the 2,017 clips give 30.8, 31.1, 30.8 and 30.7 % (0.45:
31.2 %) exactly right, held-out text 37.6, 37.7, 37.3 and 36.8 %
(37.6 %); lower finds
more commas and gets fewer of them right (38 % found and 55 % right at
0.35, 28 % and 59 % at 0.50). It stays.

The other pause weights were each moved to either side of their value on
the 2,017 clips and on FLEURS, and none did better anywhere else: the
shortest silence that counts as a pause (0.15 s; 0.10, 0.20, 0.25),
a pause making a sentence end more likely (no; 2 and 4 per second lose
one and three points of sentence end F1), the weight against a sentence
end without a pause (-4; -6 and -8 change nothing), and against a comma
without one (-0.5; 0 and -1).

From the text alone the built-in model gets 29.2 % of them exactly right
and sentence end F1 86.1 %, the linear model 23.0 % and 72.9 %. On the
same recordings the formatter leaves 481 stray capitals inside sentences
where the recognizer wrote 993 (35,707 words; 465 missing where 454 were).

**Two rows per word.** Words reach the model through a table of 16,384
rows found by hashing, so many words share a row. A variant in which a
word's vector is the sum of two rows, found by two hashes (words that
share one still differ in the other; same size, `nn --two-rows`, model
magic `GTSPUNR2`), was trained from nothing in one pass over all eight
sources (1.45 million utterances), with a one-row model trained the same
way beside it:

| One pass over eight sources | One row | Two rows | Built in (two stages) |
|---|---|---|---|
| Five held-out sets: exactly right (comma threshold 0.5) | 38.3 % | 38.6 % | 37.6 % |
| 2,017 LibriSpeech live clips with pauses | 30.9 % | 30.5 % | 31.2 % |
| 400 LibriSpeech live clips | 29.2 % | 29.8 % | 30.8 % |
| 647 FLEURS live clips | 33.5 % | 34.0 % | 34.2 % |
| Category set | 88 % | 84 % | 87 % |

Three tenths of a point on text and nothing consistent on speech: shared
rows are not what holds this model back. The library reads both kinds;
the built-in model stays. (Building the punctuation crate for speed also
made the trainer three times as fast: a pass like this takes 20 minutes
on the development machine where the first took a day of sittings.)

**A larger model.** 192 units in each layer and vectors of 32 numbers
instead of 128 and 24 (about twice the arithmetic per word), trained the
same way: after 800,000 utterances its training loss was 0.1391 where
the smaller model's was 0.1396, and it had 54.5 % of the first 2,000
Schema-Guided Dialogue utterances exactly right where the smaller had
54.9 %. The run was stopped there: size is not what holds this back
either.

A third stage (889,000 utterances, the same eight sources with more
dialogue again) was better on text and not on speech: 38.4 % against
37.6 % exactly right on the five earlier held-out sets, 17.8 % against
17.5 % on web text and 55.3 % against 54.2 % on stories, but 30.2 %
against 31.2 % on the LibriSpeech live clips and 31.8 % against 33.2 % on
the FLEURS ones (sentence end F1 92.7 % against 93.0 %, 87.3 % against
87.8 %). The differences on the clips are a handful of clips each way;
with nothing gained where it counts, the model after the second stage
stays. A model of this size seems to have learned what this text can
teach it.

On all 2,620 transcripts the picture for long dictation is less good
than that sample says: with the finished model the final text contradicts
11.1 % of the marks shown for single utterances (linear model 13.2 %) but
18.3 % for four in a row (14.8 %), while more of the final marks are on
screen before the end (74.7 % against 66.3 %, 80.3 % against 73.4 %). A
mark in a partial result is decided with four words after it; the final
text is read as a whole, and this model makes more of the whole than the
linear one did. Waiting for more words does not change that: on a
fifth of the transcripts, holding back six or eight words instead of four
gave 18.1 % and 17.3 % against 16.0 % for four in a row and 10.6 % and
10.0 % against 10.1 % for single utterances, and showed marks later. The
hold stays at four.

What did help is the final text itself. `LivePunctuator::finish` used to
punctuate the whole dictation again in one piece. Against the references
(`live_accuracy`: held-out utterances four in a row, fed a word at a
time, 300 sequences from each source) that is not better for a long
dictation, and it rewrites sentences the speaker saw settle long before:

| Sentence end F1, four in a row | In one piece | Marks shown kept, last words decided at the end | Settled beginning kept, the rest read again (now) |
|---|---|---|---|
| Novels | 63.0 % | 64.6 % | **66.0 %** |
| Read sentences | **80.3 %** | 74.3 % | 78.9 % |
| Casual chat | 71.9 % | **76.5 %** | 76.1 % |

So the final text now keeps the beginning that partial results had
settled (everything before a sentence end at least 48 words back) exactly
as it was shown, and reads only the rest again as a whole. The marks it
changes at the end went from 2.2 to 2.5 % of the words on screen to 1.0
to 1.3 %. A single utterance is short enough to be read again whole, as
before (sentence end F1 76.3 % and 76.4 % on 600 novel utterances). If the
final text does not begin with what was settled, it is read in one piece. On
the fifth of the LibriSpeech transcripts used above, the marks shown that
the final text contradicts went from 16.0 % to 9.1 % for four in a row
(single utterances 9.9 %), and 82.3 % of the final marks are on screen
before the end. Live, in a 330 s dictation in real time (the JFK clip 30
times, 698 partial results, two upstream sessions), the final text was
the last partial result with one change: the full stop at its end.

**Speech with no sentence end.** The beginning was only ever settled at
a sentence end. A 20-minute live dictation of the JFK clip over and over
(2,420 words, 2,548 partial results, five upstream sessions, 9.0 MB,
16.1 s of CPU) showed what that leaves open: said back to back, the clip
reads as one endless sentence ("...for your country, and so my fellow
Americans, ask not..."), no sentence end was shown, nothing settled, and
every partial result went through all the words so far. Now, when 64
words before the open ones hold no sentence end, the beginning is settled
at a comma, or failing that anywhere, and the word after it does not get
a capital. The part gone through stays under 114 words whatever is said
(unit test with 400 words that never end a sentence); a 330 s live run of
the same clip took 3.6 s of CPU with 698 partial results and no capital
after any comma.

**Marks while speaking, with pauses.** The live clips fed to
`LivePunctuator` a word at a time with their pauses (`live_accuracy
--clips`), scoring the marks on screen before the end against the final
text's: sentence end F1 92.6 % against 93.0 % on LibriSpeech and 88.2 %
against 87.8 % on FLEURS, exactly right 30.5 % against 31.2 % and 31.1 %
against 33.2 %. What a speaker sees while talking is about as good as
what the final text says. The finished model also writes the JFK
sentence right from the text alone ("...can do for you. Ask what you can
do for your country."). Every offline test of the workspace passes with
it (`scripts/ci-local.sh`, all checks), and so do the relay's nine live
tests.

A second set of live clips, made while the second snapshot was built in: the 647 FLEURS
en_us recordings (read sentences from Wikipedia, with the references'
own punctuation), recognized live at full speed. From the text alone the
second snapshot gets 31.1 % of them exactly right (the finished model
32.9 %), sentence end F1 82.2 %,
comma precision 62.6 % and recall 24.0 %; the linear model 20.7 %, 72.5 %,
56.5 % and 16.0 %. (`gtscribe-tools pause-levels` makes the level file
for a manifest of one's own.)

Those clips also showed that the weight a pause gives a comma, fitted
for the linear model on LibriSpeech alone (16 per second of pause), was
too much for a model that already places commas from the text: readers
pause where no comma is written. The second snapshot on both sets, for
several weights:

| Comma weight per second of pause | LibriSpeech: exactly right | comma precision / recall | sentence end F1 | FLEURS: exactly right | comma precision / recall | sentence end F1 |
|---|---|---|---|---|---|---|
| 0 | 27.5 % | 46.3 % / 8.4 % | 89.5 % | 32.8 % | 63.6 % / 23.6 % | 84.0 % |
| 4 | 28.0 % | 52.5 % / 19.3 % | 90.2 % | 31.4 % | 56.2 % / 29.3 % | 84.0 % |
| **6** | 29.0 % | 49.3 % / 23.7 % | 90.4 % | 30.0 % | 52.4 % / 32.1 % | 84.0 % |
| 8 | 29.5 % | 48.2 % / 29.4 % | 91.5 % | 28.4 % | 49.2 % / 34.3 % | 84.0 % |
| 12 | 27.8 % | 44.1 % / 37.0 % | 93.2 % | 27.5 % | 44.2 % / 37.1 % | 84.0 % |
| 16 (before) | 27.2 % | 41.9 % / 40.8 % | 93.8 % | 26.6 % | 41.1 % / 38.7 % | 84.0 % |

No weight is best on everything: a larger one finds more commas, writes
more wrong ones, and on LibriSpeech turns some wrong sentence ends into
commas. Six is where about half the commas written are right on both
sets and the share exactly right is near its best on both. (That was
the choice with these two sets and the model of that hour; with a third
set and the model built in now it became 5, further down:
`PauseWeights::default`.)

Three more things about pauses were measured with the model that is
built in now (LibriSpeech clips / FLEURS clips, exactly right and
sentence end F1; with the comma weight at 6: 31.2 % and 93.0 % / 33.1 %
and 87.8 %):

- "No pause after this word, so hardly a sentence end" (the weight
  `end_below`, -4): at -3 and -2 nearly the same (93.0 → 92.9 → 92.5 % /
  87.8 → 87.8 → 87.9 %), at -1 and 0 worse on LibriSpeech (90.6 %,
  86.0 %). It stays.
- Never letting a pause turn a sentence end into a comma: worse (30.8 %
  and 91.0 % / 33.1 % and 87.5 %). Where these readers pause and the
  model wants a sentence end, a comma is right more often. Not done.
- Applying the no-pause rule only to speakers who pause every few words:
  worse (29.8 % and 91.3 % / 32.9 % and 87.8 %); more than half the clips
  have fewer than one pause in sixteen words and the rule still helps
  them. Not done.

A pause also put commas after words that never end a phrase ("back and
forth between, the two pools"). Sixty-nine frequent words that are
followed by a comma less than once in 250 times in three million lines
of the training text ("the", "of", "between", "into", "their"...) no
longer take one (`phrases.rs`). It is a small thing in the scores (comma
precision 55.4 → 55.6 % and 54.2 → 54.4 % on the two clip sets, held-out
text and the category set unchanged). Taking sentence ends back after
those words as well was tried and cost more than it gained: spoken
questions and answers do end on them ("who is it for", "yes I can";
held-out exactly right 35.0 → 34.4 %, question mark recall 72.1 →
69.4 % on 2,500 utterances from each of seven sources).

One thing was wrong, though, and no clip shows it because clips are
short: a speaker who stopped once to think and then dictated without a
break got no sentence end for the rest of the dictation. Every later gap
counted as "no pause", and with no sentence end shown the beginning never
settled, so the one pause never left the window. The lack of a pause now
counts only within 24 words of a measured pause; further away the text
decides. The clip scores are the same to the decimal, and the 150-word
dictation with one pause gets its sentence ends again from the 37th word
on (unit test). The run goes on, and a later state of it
replaces this one if it scores better the same way
(`scripts/eval-punctuation.sh`).

Reading a whole utterance costs more than the built-in model's 2.3
microseconds per word: with 128 units, 35 (42 while the machine was also
training; 96 before the punctuation crate was built for speed instead of
size, which is what lets the compiler use vector instructions).
The layers' weights stay bytes in memory. Partial results are not affected
the same way, because only the marks not yet shown are worked out
(`Model::predict_from`).

## Pauses in live speech

Text alone cannot hear where the speaker stopped. `gtscribe_core::PauseDetector`
reports each pause inside speech when the speaker goes on, from the same
audio level meter as end-of-speech detection; `LivePunctuator::pause` gives
it to the last word of the latest partial result, and the decoder adds a
logit for it (`Model::predict_timed`, `PauseWeights`): a pause of 0.15 s or
more makes a comma more likely, a long one a sentence end (since 6
December; "Long dictation" below), and no pause after a word makes a
sentence end there much less likely. Timing is used only if at least one
pause was found, so noisy audio falls back to text alone.

**Pause weights measured on spontaneous speech** (6 December). The
weights above were chosen on read speech, where a pause of more than a
second is nearly always a sentence end; people talking also stop in the
middle of a sentence. 832 stretches of earnings calls and 1,645
VoxPopuli parliament segments were recognized live for this
(docs/measuring.md). In the calls a pause of 0.8 s or more comes before a
sentence end 38 % of the time (read books: 56 %). Sentence end F1, all
with the voice cue below:

| | 4/s from 0.3 s (before) | 6/s from 0.4 s (now) | 6/s from 0.3 s |
|---|---|---|---|
| Long read, readers B / A | 63.4 / 68.1 % | 66.4 / 71.0 % | 69.7 / 74.3 % |
| Earnings calls, 832 long | 54.4 % | 55.9 % | 57.1 % |
| LibriSpeech single / FLEURS single | 88.7 / 85.8 % | 88.5 / 85.9 % | 87.6 / 85.7 % |
| VoxPopuli, 1,645 single | 89.9 % | 89.5 % | 88.1 % |

6/s from 0.4 s gains everywhere a dictation runs on, with the calls'
precision unchanged (72.9 → 72.8 %), and costs at most half a point on
single sentences; from 0.3 s gains more on long speech but breaks single
sentences more often (39 instead of 32 of 200 LibriSpeech sentences live).
A pause under 0.4 s no longer counts for a sentence end at all. The
test recording's rhetorical pauses (1.16 s after "Americans", 1.12 s
after "ask not") are sentence ends now.

**What the voice does at a pause** (since 6 December). Pause length
alone cannot tell a sentence end from a comma: of the pauses of 0.8 s or
more in the long LibriSpeech dictations, 56 % come before a sentence end
and 19 % before a comma. Readers also end a sentence more quietly than
they speak, and start the next one higher than they stopped (by 4.6
semitones after a sentence end, 2.2 after a comma, in the median). On
the 1,885 pauses of 0.5 s or more before a sentence end or a comma there,
cross-validated: pause length alone separates the two with an AUC of
0.66, with loudness before the pause 0.71, with pitch after against
before as well 0.73. `PauseDetector` therefore gives every pause of 0.3 s
or more a cue (`Cue`, `take_cues`) once 0.36 s of speech has followed
it: how much louder than the speaker's median so far the last 0.24 s
before the pause were, and how many semitones higher the 0.36 s after it
start than the 0.36 s before it ended (autocorrelation pitch of the
voiced 40 ms windows, every 20 ms). `LivePunctuator::cue_at` gives it to
the word that pause went to, and it moves the sentence end there (not
the comma: measured both ways, the same sentence ends and more precise
commas). Weights fitted on half the readers of the 299 long recordings
and scored on the other half, both ways:

| | Without | With the cue |
|---|---|---|
| Long, readers B (fitted on A) | 60.3 % | 63.4 % |
| Long, readers A (fitted on B) | 66.6 % | 68.1 % |
| LibriSpeech, 2,017 single | 88.5 % | 88.7 % |
| FLEURS, 647 single (other readers) | 85.6 % | 85.8 % |

(Sentence end F1.) End to end, live: 60 of the long recordings of readers
B, each sent through the CLI at speaking speed (`--paced --text-mode
auto`) by the build just before the cue and by the one with it, the
final texts scored against the punctuated references (`gtscribe-tools
score-formatting`, the same 7,167 words): sentence ends 58.1 / 51.0 /
54.3 → 63.3 / 56.9 / 60.0 (precision / recall / F1), commas 44.3 →
45.0, sentence starts left small 124 → 112. Its cost: 70 s of speech as live
input with punctuation took 620–710 ms of CPU before and 670–730 ms with
it, memory the same; it is worked out only at pauses of 0.3 s or more.

On speech of another kind, 1,645 VoxPopuli parliament segments recognized
live (docs/measuring.md), the cue fitted on read books lifts sentence ends
from 89.0 to 89.9 % (precision 84.7 → 86.5 %), commas 45.1 → 45.4 %.

Fitted on the whole set, as shipped: −0.090 logits
per dB louder, +0.080 per semitone higher, ×1.5. Measured offline first
with the whole recording's level as the reference, the gain was larger
(60.3 → 67.0 on readers B); what the detector can know while the speech
goes on is less. Tried and left out: each pause measured against the
speaker's median pause (62.7 % against 63.8 %), and the cue on FLEURS
long dictations, which join different readers at different levels (pitch
and loudness jump at exactly the places judged). Other languages leave
the cue out (`Options::cue_weight`) until it is measured on them. On the
test recording the text stays as it was.

The meter follows the background level on frames that are not speech.
Two cases used to stop it for good (since 6 December they do not):
digital silence, through which the level fell to nothing so that the
room counted as speech afterwards (two readings with silence between
them, in one session: the second got no marks), and a room that grows
louder than three times its level. The level the room had now comes back
with the sound after half a second of digital silence, and three seconds
without one quiet frame set it to the quietest of them.

Measured live (`pauses` workflow, run 47417318134): 400 LibriSpeech
test-clean utterances with punctuated references (LibriSpeech-PC), sent at
recording speed, with every partial result and its arrival time. Weights
fitted on 200 utterances, scored on the other 200:

| Held-out 200 utterances | Text only | With pauses |
|---|---|---|
| Exactly right | 22.5 % | **27.5 %** |
| Sentence end F1 | 70.5 % | **81.0 %** |
| Question mark F1 | 21.3 % | **25.6 %** |
| Comma F1 | 11.7 % | **41.3 %** |

The same measurement again at the end of 4 December, from the development
machine, with the model and both rules as they are now (other 400
sessions of the same utterances; weights fitted on one half again):

| Held-out 200 utterances | Text only | With pauses |
|---|---|---|
| Exactly right | 21.0 % | **26.5 %** |
| Sentence end F1 | 71.4 % | **81.6 %** |
| Question mark F1 | 33.3 % | **45.2 %** |
| Comma F1 | 14.1 % | **49.8 %** |

Question mark F1 is well above the earlier run (21.3 % and 25.6 %); the
rule for questions inside statements came in between the two runs, and so
did the list rule for commas. The audiobook text has few questions (15 in
the held-out half), so that number moves a lot from run to run.

### Wrong commas at pauses in spontaneous speech

In the earnings calls and the parliament speeches most wrong marks at a
pause of 0.3 s or more are commas where the reference has none (941 and 696
of them), and they follow nouns ("year", "quarter", "Europe", "country")
rather than words that cannot end a phrase ("the", "of"), which the model
already leaves alone: the speaker stops between the subject and its verb,
where writing puts no comma. Letting a pause add to the comma only where
the words alone already make one plausible (the model's own comma logit
above a floor) is a trade-off, not a gain (6 December, shipped weights,
comma F1 without a floor / floor −3 / floor −2): calls 34.2 / 33.8 / 32.2,
parliament 44.7 / 45.4 / 45.5, long read dictation 46.8 / 46.7 / 46.0;
sentence end F1 within a point. Not adopted.

### Leaning toward commas (6 December)

The opposite problem is the one people notice: commas missing where a
writer would put one. Too few rather than too many, on every set (English,
shipped weights: written right / found, 58.9 / 41.5 on LibriSpeech, 46.2 /
47.4 on long dictation, 45.2 / 44.3 on parliament, 51.5 / 25.6 on earnings
calls). Lowering the comma threshold as a whole also turned sentence ends
into commas. Adding to the comma's logit only where no sentence end was
chosen leaves every sentence end as it was, and raises comma F1 on all
four sets:

| Comma lean | LibriSpeech | Long dictation | Parliament | Earnings calls |
|---|---|---|---|---|
| 0 | 48.7 | 46.8 | 44.7 | 34.2 |
| +0.5 | 51.7 | 48.8 | 45.4 | 38.1 |
| **+0.75** | **53.0** | **49.1** | **45.4** | **40.1** |
| +1 | 53.0 | 49.0 | 44.8 | 41.8 |
| +1.5 | 51.6 | 47.0 | 42.5 | 43.8 |

Comma F1 in %; sentence end F1 unchanged at every value (88.2, 69.1, 88.1,
55.9). +0.75 was the default for English (`Options::comma_lean`): about a
quarter more commas found, a few points fewer written right.

Fitted together with the pause weights and a bias on the sentence end
(`pauses --fit-all`, on the even clips of all four sets; every clip
scored), the built-in English model does better with a lean of 1, a
sentence end bias of −1 and the pause's share capped lower (end 1.25 s,
comma 0.5 s):

| All clips | LibriSpeech | Long dictation | Parliament | Earnings calls |
|---|---|---|---|---|
| Sentence end F1, before / after | 88.2 / **89.2** | 69.1 / 69.2 | 88.1 / **89.9** | 55.9 / 55.9 |
| Comma F1, before / after | 53.0 / 53.0 | 49.1 / 49.2 | 45.4 / **46.4** | 40.1 / **41.2** |

The end bias counts only where the pauses around a word are known
(`Options::timed_end_bias`), so text without timing is punctuated as
before. These are its settings since 6 December (`gtscribe_punct::english`),
on the preview relay.

### Recordings get the pauses too

At first a pause was given to the words on screen at the moment it ended,
which only works while audio is sent as it is spoken; a recording uploaded
faster than it plays got its punctuation from the text alone. But every
partial result says how far into the audio it reaches, and the service
sends the same partial results with the same positions at any sending
speed (27.9 per utterance at full speed and in real time, on the 400
utterances). So a pause is now matched to the words by its place in the
audio (`LivePunctuator::pause_at` and `partial_at`): it follows the last
word of the last partial that reaches no further than 0.2 s short of the
pause's end. The same 400 utterances sent at full speed (about four times
real time), held-out half:

| Sent at full speed | Text only | With pauses, by position in the audio |
|---|---|---|
| Exactly right | 24.0 % | **26.5 %** |
| Sentence end F1 | 73.0 % | **83.3 %** |
| Question mark F1 | 34.3 % | **46.2 %** |
| Comma F1 | 12.5 % | **47.2 %** |

That is what the command line (`--text-mode auto`), the relay
(`--punctuate`, on the WebSocket and on `POST /transcribe`) now do for
files and live speech alike. It also no longer depends on results arriving
promptly: a live test that expects the comma after "Americans" in the JFK
recording failed once on a GitHub runner when a partial result came late;
by position, the recording gives "And so my fellow Americans, ask not,
what your country can do for you. Ask what you can do for your country."
at full speed and at speaking speed.

How often each mark follows a pause of a given length (all 400): after
less than 0.1 s, 3 % of words take a comma; after 0.3–0.5 s, 44 %; after
0.5–0.8 s, 52 %. Giving the pause to the words shown when it ends worked
better than waiting 0.2 s for more partials. Reproduce with
`gtscribe-tools pause-clips` and `cargo run --release -p gtscribe-punct
--example pauses`; the workflow prints its data into the log.

The CLI uses it with `--text-mode auto`, for partials and the final text
(at first only when audio went out at speaking speed; see below). Live on JFK (platforms run 47425011889) it gave "And so my fellow
Americans, ask not, what your country can do for you? Ask what you can do
for your country.", where text alone gave "And so my fellow Americans ask
not. What your country can do for you? …". With the rule for questions
inside statements the question mark is gone as well: live at speaking
speed, "And so my fellow Americans, ask not, what your country can do for
you. Ask what you can do for your country."

The relay does the same for `--punctuate` whenever audio arrives as it is
spoken (it ignores pauses when a client uploads faster than 1.5 times real
time), and gave the same text live on JFK
(`live_punctuation_uses_pauses_when_audio_arrives_as_spoken`). In C and
Java, pass the captured audio to `gts_live_audio` /
`Gtscribe.LivePunctuation.audio` next to the session write; the Android
sample app does.

### The service's own pauses

Each result comes in segments, and the service closes a segment where the
speaker pauses (`Transcript::pauses()`), at any sending speed. Measured on
the 2,417 LibriSpeech test-clean utterances with punctuated references
(`gtscribe bench --segments`, `gtscribe-tools segment-clips`, the `pauses`
example): only 374 of 48,361 words are followed by such a gap. After one,
30 to 48 % of words take a comma and 9 to 16 % end a sentence, against 8 %
and 0.5 % elsewhere. Fitted on half and scored on the other half, sentence
end F1 goes from 73.3 to 75.6 % and comma F1 from 13.5 to 15.7 %, the share
exactly right from 22.6 to 22.8 %.

That is a small gain next to pauses heard in the audio (comma F1 11.7 to
41.3 % above), which catch many more and shorter pauses, and on the JFK
recording the segment gaps alone removed a correct sentence end. So the
formatter does not use them; the times are there for applications
(subtitles, karaoke-style display).

### Long dictation (6 December)

Everything above was measured on single utterances, and single utterances
hide the case that matters most in dictation. LibriSpeech and FLEURS
recordings are cut where sentences end, so inside one of them a pause is
almost never a sentence end: 6 % of the pauses of 0.5 to 1.5 s in the
2,017 recordings, against 47 % that are commas. Weights fitted on such
recordings learn that a pause means a comma and never a full stop, and the
sentence end F1 they are scored by is mostly the last mark of the
utterance, which is always there.

So long recordings were made: six utterances in a row, 299 from
LibriSpeech (consecutive utterances of one chapter, so one reader going
on; 118 words each on average) and 106 from FLEURS (sentences from
different speakers), recognized live with partial results like the
others. In them the pauses say something else:

| Pause after a word (299 long LibriSpeech recordings) | Words | Sentence end | Comma |
|---|---|---|---|
| under 0.15 s | 28,958 | 0.3 % | 4.0 % |
| 0.15–0.3 s | 1,635 | 1.8 % | 14.3 % |
| 0.3–0.5 s | 1,494 | 13.7 % | 38.5 % |
| 0.5–0.75 s | 1,165 | 31.6 % | 34.2 % |
| 0.75–1 s | 680 | 50.1 % | 21.6 % |
| 1–1.5 s | 591 | 62.3 % | 15.7 % |
| over 1.5 s | 355 | 53 % | 20 % |

(The references leave out the marks that were "!" or ";" in the books, so
the true share of sentence ends after long pauses is higher.)

With the weights as they were, pauses made a long dictation worse than
its text alone: the sentence ends of 71 seconds of read speech came out as
commas, every one ("...of the storm and whirlwind, Hester Prynne
nevertheless, the loving mother of this one child, ran little risk...",
one sentence of 179 words).

| Sentence end F1 (comma precision / recall) | Text only | Weights until now | Fitted on long and single together | **Now** |
|---|---|---|---|---|
| 299 long LibriSpeech recordings | 56.2 % (51 / 24) | 41.3 % (37 / 44) | 70.3 % (47 / 46) | **63.8 %** (44 / 48) |
| 106 long FLEURS recordings | 57.5 % (59 / 27) | 44.8 % (40 / 35) | | **61.1 %** (51 / 37) |
| 2,017 LibriSpeech utterances | 86.1 % (58 / 19) | 91.6 % (59 / 40) | 86.9 % (59 / 40) | **88.5 %** (59 / 42) |
| 647 FLEURS utterances | 86.9 % (62 / 27) | 88.1 % (56 / 35) | | **85.6 %** (56 / 34) |

The weights chosen then: a comma gains 6 per second of pause from 0.15 s,
up to 0.75 s; a sentence end gains 4 per second from 0.3 s, up to 2 s; no
pause after a word takes 3 off a sentence end there. (Since measured on
spontaneous speech, the sentence end gains 6 per second from 0.4 s to
1.35 s instead: "Pause weights measured on spontaneous speech" below.)
Fitting long and single recordings together (each set counting the same;
`pauses a.tsv,b.tsv`) gives the sentence end 6 per second up to 1.25 s
(the column in the table, with the shortest pause kept at 0.15 s), and
more sentence ends found in long read speech. The share was set lower
on purpose: until a pause is 1.2 s long the sentence end gains less from
it than the comma, so a speaker who stops for a second in the middle of a
sentence gets a comma at most, unless the words themselves end a sentence
there. Read speech has few such stops; dictation and speeches have many.
The JFK recording has two (1.16 s after "Americans", 1.12 s after "ask
not"): the fitted weights write "And so my fellow Americans. Ask not. What
your country can do for you.", the weights chosen then "And so my fellow
Americans, ask not what your country can do for you. Ask what you can do
for your country." (live, at speaking speed and at full speed; before the
change there was a comma after "ask not" as well). The weights now, set on
spontaneous speech, write it as the fitted ones did.

The 71 seconds from above, live at speaking speed, now have five of their
six sentence ends and three that the reader's long pauses put in the
middle of a sentence ("...a wild flow of spirits. That Hester could not
help questioning..."); single utterances lose three points of sentence
end F1, from sentence ends written at pauses inside them. As the live
punctuator returns it (`live_accuracy --clips`, each recording fed a word
at a time with its pauses): 67.0 % sentence end F1 on the long
LibriSpeech recordings, 88.4 % on the single ones.

**Tried: a model that reads the pauses itself.** Instead of adding the
same amount for a pause everywhere, the model can be given the pause
after each word as an input and learn what it means where (a table of
eight vectors added to the word's; model format `GTSPUNR3`, `nn
--pauses`). There is no punctuated text with pauses to train on, so the
pauses are drawn: for every word a length from the distribution measured
above for what follows it (nothing, a comma, a sentence end), in half of
the utterances; one more pass over the wider mix from the built-in
model's weights. On held-out text with pauses drawn the same way it
gets 41.2 % of utterances exactly right against 31.3 % without pauses.
On speech recognized live:

| Sentence end F1 (comma precision / recall) | Weights (built in) | Pauses as input | The same, long pauses that end nothing drawn four times as often |
|---|---|---|---|
| 299 long LibriSpeech recordings | 63.8 % (44 / 48) | 76.3 % (54 / 45) | 73.9 % (53 / 41) |
| 106 long FLEURS recordings | 61.1 % (51 / 37) | 61.9 % (56 / 37) | 60.1 % (57 / 33) |
| 2,017 LibriSpeech utterances | 88.5 % (59 / 42) | 83.4 % (62 / 36) | 84.3 % (63 / 33) |
| 647 FLEURS utterances | 85.6 % (56 / 34) | 85.8 % (60 / 34) | 86.3 % (61 / 33) |
| JFK | as above | "Americans. Ask not. What your country..." | "Americans. Ask not what your country..." |

It is the better punctuator of long read speech (twelve points of
sentence end F1 and ten of comma precision) and the worse one of single
utterances and of a speaker who stops for effect: it has learnt from
readers of books that a stop of a second ends a sentence. Drawing such
stops four times as often where nothing ends moves it back along the
same line, not off it. Not adopted: the weights stay, for the reason
they were set below their fit. The format and the trainer's options stay
in the code (unit tests), for when there are recordings of dictation
with punctuation to draw the pauses from.

**A correction to the figures above.** The files that the 2,017 and the
FLEURS utterances were scored from on 5 December had every pause placed by
a slack of +0.2 s instead of the −0.2 s that `LivePunctuator` uses
(`pause-clips ... 0.2 reach` for `-0.2`): one pause in six landed one word
late, behind a short word that follows it ("...punished, had | given
her"). The library itself was not affected, but the tables of 5 December
understate what pauses give: with the placement the library uses, the
weights of that day find 40 % of the commas of the 2,017 utterances, not
30 %, and get 31.8 % of them exactly right, not 31.2 % (sentence end F1
91.6 %, not 92.5 %). The table above and everything after it uses the
right placement; slacks of −0.2, −0.1 and 0 give the same scores, and
49 % of the pauses of 0.3 s and more then stand at a word that the
reference follows with a mark (33 % with the wrong sign).

## Capitals

The recognizer capitalizes ordinary words inside a sentence ("a cold Lucid
indifference", "the splendid Repose of classic art") far more often than it
leaves a capital out. `gtscribe_auto::fix_capitals` (part of `auto_format`
and `LivePunctuator`) lowers a capital on a word that edited English almost
never capitalizes there, unless the word starts a sentence or stands next
to another capitalized word (names and titles: "Will Smith", "The Matrix"),
and capitalizes words that are all but always capitalized ("americans",
"monday", "paris"). The word lists (`crates/gtscribe-auto/data`, 39,695 and
9,355 words) come from `gtscribe-tools case-words` over the training text; they
are packed at build time and searched in place.

Scored with `gtscribe-tools score-formatting` on the 2,417 recorded LibriSpeech
test-clean transcripts that have LibriSpeech-PC references: wrong capitals
inside a sentence fell from 6.01 % to 5.48 % of words (2,557 to 2,331),
missing ones stayed at 1.2 %. On correctly written held-out text it changes
0.38 % of words, mostly title-like capitals ("a Place of Worship", "Okay,
And who"). Between partial results a word's capital changed 149 times in
52,400 LibriSpeech partials (`flicker` example).

### A longer list of ordinary words (5 December)

The first list of words that are not capitalized inside a sentence came
from five text sources and held 21,346 words; common words such as
"beyond", "wildlife" and "escape" were not in it, and the recognizer's
"Beyond", "Wildlife" and "Escape" stayed. Made again from all eight
sources (`case-words lower 10 0.90 corpus/*.train.txt`: seen ten times,
lower case nine times in ten) it has 39,695. Wrong capitals inside
sentences on speech recognized live, against the references' own
capitals (647 FLEURS recordings, 12,082 words; 400 LibriSpeech
recordings with LibriSpeech-PC references, 7,235 words):

| List | FLEURS: stray / missing | LibriSpeech: stray / missing | Words changed in correctly written text |
|---|---|---|---|
| None (as recognized) | 266 / 195 | 187 / 95 | |
| 21,346 words (before) | 217 / 198 | 162 / 91 | 0.24 % |
| share 0.97: 34,512 | 192 / 205 | 133 / 92 | 0.34 % |
| share 0.95, seen five times: 47,732 | 177 / 205 | 125 / 94 | 0.42 % |
| **share 0.90: 39,695 (now)** | 148 / 210 | 108 / 97 | 0.50 % |
| share 0.85 | 139 / 213 | 101 / 100 | 0.56 % |
| share 0.80: 41,618 | 129 / 216 | 93 / 102 | 0.59 % |

Every step lowers more stray capitals than it takes away right ones, on
both sets; the steps get smaller below 0.90, and the changes to text that
was right to begin with keep growing, so it stops there: 358 wrong
capitals where there were 415 on FLEURS, 205 where there were 253 on
LibriSpeech. Months and days never go on the list (it had "may": "in
May" came out as "in may"). The library grew by 0.09 MB.

## Other languages

The trainer never looked at English in particular, so another language
is its text and a training run. Sixteen are in `models/` (0.61 MB each,
the size and shape of the English one, Hebrew 1.8 MB with a larger word
table, and 0.2 to 0.7 MB of words for
capitals, below): Spanish, German, French,
Italian, Portuguese, Dutch, Polish, Russian, Indonesian, Turkish,
Ukrainian, Vietnamese, Korean, Hindi, Hebrew and Arabic.
`scripts/prepare-text-other-language.sh` fetches and cleans the text
(Tatoeba sentences, the Wikipedia sentences collected for Common Voice,
and web pages from C4; inverted marks, guillemets and the French space
before "?" are taken out, so the model learns the same three marks as in
English); two passes take about half an hour on two cores.

Around the model, only the steps that are about English are left out
(`Language::from_model`): the word lists for capitals, the comma rules
and the interjections. Sentence starts are capitalized, and the
recognizer's own capitals stay (it writes German nouns with theirs).
Spanish questions get their opening mark ("¿Dónde está la estación de
tren? No lo sé."), French ones outside Canada the no-break space before
the question mark.

Held-out text (every mark of an utterance of one to eight sentences
right; sentence end F1; comma precision / recall):

| Held-out text | Exactly right | Sentence end F1 | Comma |
|---|---|---|---|
| Spanish | 27.8 % | 77.3 % | 66 % / 24 % |
| German | 48.2 % | 87.7 % | 68 % / 63 % |
| French | 41.3 % | 83.4 % | 70 % / 18 % |
| Italian | 30.7 % | 78.4 % | 70 % / 7 % |
| Portuguese | 25.2 % | 75.1 % | 67 % / 28 % |
| Dutch | 36.1 % | 81.2 % | 63 % / 21 % |
| Polish | 21.2 % | 70.8 % | 61 % / 49 % |
| Russian | 36.1 % | 78.4 % | 68 % / 59 % |
| Indonesian | 17.8 % | 67.9 % | 66 % / 18 % |
| Turkish | 49.3 % | 88.9 % | 67 % / 8 % |
| Ukrainian | 26.1 % | 73.2 % | 65 % / 59 % |
| Vietnamese | 14.4 % | 63.0 % | 66 % / 6 % |
| Korean | 23.4 % | 72.8 % | 70 % / 11 % |
| Hindi | 34.6 % | 83.7 % | 77 % / 17 % |
| Hebrew | 22.6 % | 72.1 % | 68 % / 10 % |
| Arabic | 19.9 % | 66.7 % | 67 % / 11 % |

German commas follow the grammar, and the model finds two thirds of
them from the words; Spanish and French commas are more a matter of
rhythm, as in English, and the models write few of them from the words
alone (the threshold is set where two in three of those written are
right).

On speech: every recording of the FLEURS dev sets of the thirteen languages
(none of it seen in training) was recognized live with partial results,
alone and six in a row as a long dictation, and scored as the live
punctuator returns it (`live_accuracy --clips FILE --model M --locale L`,
fed a word at a time with the pauses):

| Recognized live | Exactly right | Sentence end F1 | Comma | From the words alone |
|---|---|---|---|---|
| Spanish, 408 recordings | 34.8 % | 90.6 % | 73 % / 42 % | 27.0 %, 88.8 %, 86 % / 24 % |
| Spanish, 68 long (149 words) | | 89.1 % | 70 % / 39 % | 56.0 %, 77 % / 29 % |
| German, 363 recordings | 52.1 % | 93.5 % | 85 % / 60 % | 49.0 %, 91.7 %, 83 % / 61 % |
| German, 59 long | | 84.6 % | 76 % / 55 % | 74.6 %, 66 % / 62 % |
| French, 289 recordings | 37.4 % | 87.1 % | 71 % / 33 % | 33.6 %, 89.0 %, 89 % / 20 % |
| French, 48 long | | 82.4 % | 63 % / 32 % | 59.1 %, 74 % / 20 % |
| Italian, 391 recordings | 34.3 % | 85.7 % | 72 % / 38 % | 24.3 %, 86.8 %, 70 % / 5 % |
| Italian, 63 long | | 84.2 % | 66 % / 39 % | 60.0 %, 64 % / 8 % |
| Portuguese, 386 recordings | 41.2 % | 91.8 % | 66 % / 54 % | 36.5 %, 90.8 %, 74 % / 31 % |
| Portuguese, 64 long | | 85.4 % | 60 % / 55 % | 58.3 %, 65 % / 34 % |
| Dutch, 171 recordings | 43.3 % | 86.5 % | 77 % / 26 % | 46.8 %, 90.0 %, 77 % / 24 % |
| Dutch, 28 long | | 73.1 % | 68 % / 23 % | 61.8 %, 70 % / 26 % |
| Polish, 338 recordings | 51.5 % | 91.1 % | 84 % / 65 % | 51.8 %, 92.5 %, 85 % / 65 % |
| Polish, 55 long | | 83.1 % | 76 % / 65 % | 54.4 %, 75 % / 66 % |
| Russian, 356 recordings | 41.9 % | 88.7 % | 78 % / 62 % | 41.0 %, 87.1 %, 76 % / 60 % |
| Russian, 56 long | | 82.3 % | 72 % / 64 % | 47.1 %, 66 % / 67 % |
| Indonesian, 350 recordings | 34.9 % | 82.6 % | 77 % / 29 % | 31.7 %, 88.8 %, 82 % / 14 % |
| Indonesian, 58 long | | 74.4 % | 57 % / 23 % | 40.2 %, 62 % / 10 % |
| Turkish, 335 recordings | 34.0 % | 88.9 % | 36 % / 2 % | 33.1 %, 88.5 %, 29 % / 1 % |
| Turkish, 53 long | | 86.4 % | 67 % / 2 % | 85.2 %, 43 % / 1 % |
| Ukrainian, 325 recordings | 40.9 % | 91.7 % | 82 % / 65 % | 37.5 %, 87.9 %, 79 % / 63 % |
| Ukrainian, 53 long | | 77.4 % | 78 % / 68 % | 52.6 %, 72 % / 70 % |
| Vietnamese, 360 recordings | 35.3 % | 84.1 % | 79 % / 11 % | 35.8 %, 90.2 %, 75 % / 7 % |
| Vietnamese, 57 long | | 71.5 % | 77 % / 8 % | 33.2 %, 59 % / 8 % |
| Korean, 226 recordings | 45.1 % | 87.1 % | 43 % / 4 % | 46.9 %, 89.4 %, 20 % / 1 % |
| Korean, 37 long | | 89.7 % | 31 % / 4 % | 91.5 %, 36 % / 4 % |
| Hindi, 236 recordings | 37.3 % | 91.1 % | 76 % / 12 % | 38.6 %, 91.7 %, 87 % / 13 % |
| Hindi, 21 long | | 80.2 % | 77 % / 18 % | 73.1 %, 77 % / 18 % |
| Hebrew, 326 recordings | 32.2 % | 88.5 % | 54 % / 10 % | |
| Hebrew, 24 long | | 77.6 % | 40 % / 11 % | |
| Arabic, 294 recordings | 39.5 % | 85.3 % | 64 % / 13 % | 41.8 %, 90.9 %, 80 % / 10 % |
| Arabic, 24 long | | 79.0 % | 59 % / 17 % | 48.5 %, 59 % / 10 % |

**Capitals.** The recognizer writes a capital inside a sentence now and
then in these languages too ("po czym Rzucając się"): on 1.3 to 1.7 % of
the words in Italian, Portuguese, Dutch, Polish and Russian, in a
quarter of the recordings. The files in `models/` therefore carry, after
the model, the words their language all but never capitalizes inside a
sentence (20,000 to 39,000 of them, from the training text:
`gtscribe-tools case-words lower-any 20 0.90`, then `language-file`),
and a capital on such a word is undone unless it stands beside another
capitalized word, as in English:

| Capitals on words the reference writes small | Without the words | With them | Capitals of the reference lost |
|---|---|---|---|
| Spanish (10,135 words) | 42 | 36 | 1 more |
| French (6,564) | 15 | 13 | 1 more |
| Italian (8,748) | 126 | 63 | 6 more |
| Portuguese (8,411) | 135 | 82 | 8 more |
| Dutch (3,792) | 49 | 21 | none |
| Polish (5,945) | 87 | 33 | 3 more |
| Russian (6,432) | 111 | 46 | 1 more |
| Indonesian (6,509) | 106 | 52 | 3 more |
| Turkish (5,382) | 193 | 79 | 4 more |
| Ukrainian (5,797) | 73 | 39 | 2 more |
| Vietnamese (10,401) | 139 | 82 | 8 more |

German is left out: there the list undid nothing (14 of 14 remain) and
took nine capitals from nouns that are also verbs ("zum Essen"). Lists
twice as long gain little (Polish 26 instead of 33). A file with the
model alone is read as before.

Pauses are weighted as for English, except in German, where the words
say more about the commas than the pauses do: with the English weights
fewer German utterances come out exactly right than from the words alone
(46.3 % against 49.0 %), with its own (a third to a half of the English
ones, fitted on half of these recordings, `pauses de.tsv,delong.tsv
--model ... --other-language`) more do (52.1 %). Dutch has weights of
its own too: its recordings, the fewest of the six, stop for a second or
more inside a sentence once per recording on average, and with the
English weights 33.3 % of them come out exactly right; with gentler ones
43.3 %, which is still below the words alone, so on single Dutch
utterances pauses do not help yet. Polish and Russian put their commas
by the grammar as German does and get the gentler weights too (Polish
those of Dutch, Russian those of German; with the English ones 49.1 %
and 35.4 % of single utterances come out exactly right instead of 51.5 %
and 41.9 %). Indonesian is the weakest of the nine: there is the least
text for it (30,000 sentences beside the web pages), and on its single
recordings pauses cost sentence end precision (75 % against 87 % from
the words alone) while finding twice the commas. Turkish is the other
way round: the verb at the end of a sentence tells where it ends (85 %
on long dictations from the words alone), but the model writes almost
no commas, and pauses hardly help with either; it has the German
weights. Its sentence starts get the dotted capital ("istanbul" becomes
"İstanbul", "ılık" becomes "Ilık"). Ukrainian goes with Russian.
Vietnamese is the weakest in text (its speakers stop between syllables
more than between sentences: the English weights bring the sentence end
F1 of single recordings from 90 % down to 72 %; the German ones cost
six points there and still double it in long dictations). Korean, like
Turkish, ends its sentences with the verb: the words alone find nine in
ten sentence ends even in long dictations, pauses add nothing, and there
are next to no commas (its file has no words for capitals; the script
has none). A Swahili model was trained too and is not in `models/`:
with 25,000 sentences of text its sentence end F1 in long dictations is
58 % (54 % precision).

Hindi, Arabic and Hebrew write with marks or letters of their own, which
the preparation and the output take care of: the Hindi danda and the
Arabic comma, semicolon and question mark are read as the plain marks,
and written again as the last step ("आप कहाँ रहते हैं? मैं दिल्ली में
रहता हूँ।"); vowel signs of the Indic scripts count as part of the word,
Arabic vowel marks and Hebrew points are taken out; and spellings that
writers and the recognizer mix are one word to the model (Arabic alef
with or without hamza, "ة" and "ه", "ى" and "ي", the Hindi nukta). Web
text was scarce for the three in C4's held-out part, so eight files of
its training part were added. Hindi sentences end with the verb, as
Turkish and Korean ones do, and get the German weights. Arabic gets the
Dutch ones: its readers stop inside sentences, so the English weights
cost four points on single recordings, and without pauses the words
find fewer than a third of the sentence ends of a long dictation. Hebrew finds
nine in ten sentence ends of single recordings and next to no commas.
Its long recordings say little: a third of the Hebrew recordings are
45 dB quieter than the rest, and joined after a loud one they are
largely left out (docs/reliability.md), so the text that is punctuated
there is not the text that was read.

In the other eleven languages the long
dictations gain most: a sentence end F1 of 56 to 75 % from the words
alone (33 % in Vietnamese) becomes 72 to 77 % (Dutch, Indonesian,
Vietnamese, Ukrainian) and 82 to 89 %.

Use: `gtscribe transcribe --locale es_ES --text-mode auto
--punctuation-model models/punct-es.bin`; the relay with
`--punctuate --punctuation-model es=models/punct-es.bin` (repeatable)
punctuates a session that asks for that language and leaves other
languages capitalized only; `Language::from_model` with
`LivePunctuator::in_language` and `auto_format_in` in Rust,
`gts_live_new_with_model` in C, `new LivePunctuation(model, locale)` in
Java and .NET. Checked live through each: the CLI at speaking speed (a 98 second
Spanish dictation of nine sentences: six of the eight sentence ends
inside it, commas at the other two and one full stop in the middle of a
sentence, where the old pause weights had written a single sentence with
commas; a 64 second German one; French recordings), the relay
(`POST /transcribe?locale=es_ES` and `de_DE`; French without a model
comes back capitalized only), and the C and Java test programs with the
Spanish model. Grammar fixes stay English only.

### More commas (6 December)

The comma lean of English (see [Leaning toward
commas](#leaning-toward-commas-6-december)), measured on every language's
recordings recognized live, alone and in long dictation, with each
language's own pause weights. Comma F1 alone / long; sentence ends do not
change. The lean chosen gives the most F1 with about half or more of the
commas written right.

| Language | Lean | Comma F1 before | After |
|---|---|---|---|
| Arabic | 1 | 22.1 / 26.0 | 40.2 / 42.5 |
| French | 1 | 45.8 / 45.9 | 53.4 / 54.6 |
| Hindi | 1 | 20.2 / 31.2 | 33.6 / 43.7 |
| Indonesian | 1 | 43.0 / 37.1 | 51.7 / 49.5 |
| Korean | 1 | 7.7 / 9.3 | 18.2 / 24.0 |
| Vietnamese | 1 | 19.9 / 22.0 | 39.4 / 39.2 |
| Dutch | 0.75 | 38.7 / 44.9 | 47.4 / 46.5 |
| Hebrew | 0.75 | 16.8 / 17.7 | 26.3 / 33.1 |
| Italian | 0.75 | 48.7 / 53.4 | 54.4 / 56.2 |
| Spanish | 0.75 | 53.4 / 54.7 | 60.2 / 59.1 |
| Turkish | 0.75 | 3.2 / 4.6 | 12.0 / 13.4 |
| Polish | 0.5 | 73.6 / 70.7 | 74.8 / 70.1 |
| Portuguese | 0.5 | 59.2 / 59.1 | 60.3 / 58.5 |
| Russian | 0.5 | 68.9 / 69.5 | 69.4 / 69.4 |
| German | 0 | 70.7 / 66.4 | (0.5: 72.1 / 64.4) |
| Ukrainian | 0 | 72.4 / 72.9 | (0.5: 72.8 / 71.4) |

German, Polish, Russian and Ukrainian commas follow the grammar and the
models already find most of them; elsewhere they were too cautious.

## Partial results

Punctuating every partial result from scratch makes marks flicker: the
model has seen nothing after the newest words, so it ends each partial with
a period and then takes it back when the speaker goes on.
`gtscribe_auto::LivePunctuator` shows a mark only once two words follow it
(`LIVE_HOLD_WORDS`; four until 6 December, see below) and keeps it while the recognizer keeps the words around
it. The final result is punctuated as before. It is used by the relay with
`--punctuate`, by the CLI's partial lines with `--text-mode auto` and by the
Android sample app, and is available as `gts_live_*` in C,
`Gtscribe.LivePunctuation` in Java and `LivePunctuation` in .NET.

Measured with `cargo run --release -p gtscribe-auto --example flicker`. Real
partials come from the saved JFK response; the other sequences grow one
word at a time from the LibriSpeech transcripts and from the multi-sentence
punctuation cases. A retraction is a mark shown after a word that is still
there, unchanged and not last, in the next partial, without that mark.

| Sequences | Partials | Retractions, every partial punctuated | Retractions, live |
|---|---|---|---|
| JFK, real partials | 43 | 28 | 0 |
| LibriSpeech, one utterance each (2,620) | 52,400 | 51,182 | 0 |
| LibriSpeech, four utterances in a row (655) | 52,400 | 55,333 | 0 |
| Punctuation cases, several sentences (46) | 587 | 546 | 0 |

The cost is that marks appear a few words late. Of the marks shown in the
last partial, 13 % (LibriSpeech), 15 % (four in a row) and 4 % (cases)
differ in the final result, which sees the whole utterance (10 %, 12 % and
0 % with the previous model, which placed fewer commas). Holding two,
three, five or six words was also measured with the previous model
(`-- 2 3 4 5 6`): fewer words
gave more such disagreements (13 % with two), more words gave more
retractions on long dictation and no better marks.

**The end of a sentence at once.** The newest words of a partial result
get no mark, so a question used to wait for its "?" until the speaker went
on or stopped the session. The relay now watches the speaker's level: after
0.8 s of quiet following speech it sends the last partial result once more,
punctuated as if it were final (`LivePunctuator::at_rest`), so "What time is
it" becomes "What time is it?" while the speaker waits. Nothing is kept: if
the speaker goes on, the next partial result is shown as usual (relay test
`a_question_gets_its_mark_once_the_speaker_stops`).

**Two words since 6 December.** Measured again with the recurrent model
(`flicker -- 1 2 3 4`) on the 2,620 LibriSpeech utterances: no mark is taken
back whatever is held; what changes is how many of the marks shown differ
in the final text and how many of the final marks were on screen before the
end.

| Held words | Shown marks the final text differs from: one utterance / four in a row / punctuation cases | Final marks shown before the end: the same |
|---|---|---|
| 1 | 25.7 % / 16.6 % / 14.3 % | 53.4 % / 58.4 % / 57.1 % |
| 2 | 17.8 % / 12.5 % / 9.1 % | 59.8 % / 65.4 % / 79.4 % |
| 3 | 14.1 % / 12.2 % / 5.2 % | 67.4 % / 73.7 % / 87.3 % |
| 4 | 11.1 % / 11.4 % / 3.8 % | 73.1 % / 80.1 % / 81.0 % |

Two halves the wait for a mark at a cost of 6.7 points on single
utterances and 1.1 on four in a row; the final text is
the same whichever is held. On the JFK recording, all four settings show no
mark the final text differs from, except four (one of two).

**Long dictation.** Going through the whole text for every partial result
made each one cost more as the dictation grew: 1.6 ms at 500 words, 4.6 ms
at 1,000, 9.9 ms at 2,000, 19.7 ms at 4,000 and 66 ms at 8,000 (`cargo run --release -p
gtscribe-auto --example long`, on a machine busy with other work), several
times a second. `LivePunctuator` now leaves the beginning alone, up to a
sentence end at least 48 words behind the newest word: that part is shown
as it was and only compared, byte for byte, with what the recognizer sends.
The cost no longer grows: 0.4 to 1.1 ms at every length up to the 8,000
words tried, on the same busy machine: the 4,000 partial results of that
run took 2.6 s in all, against 158 s. If the recognizer changes
anything in the part left alone, everything is gone through again; the
final text always is. Nothing changes for the reader: no mark is taken
back in the simulated sequences, the same as before.

A number written as `3,000`, `3.50` or `6:00` is not punctuation: before
this was handled, such a transcript counted as already punctuated and was
only capitalized, and it caused all the remaining retractions (10 and 53 in
the LibriSpeech rows; 17 of the 2,620 transcripts contain one).
