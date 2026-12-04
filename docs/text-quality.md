# Punctuation quality

The endpoint returns words without punctuation. `crates/gtscribe-punct` adds
sentence ends, question marks and commas with a small built-in English
model (0.79 MB, three hashed linear classifiers, no runtime dependencies).
`gtscribe-auto` then capitalizes, and falls back to plain capitalization if
the result would change any word.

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
