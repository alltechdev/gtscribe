# Recognition accuracy

Recognition is done by Google's servers; these numbers measure it and are
not something the client can tune. They are word error rates (WER) after
normalizing case, punctuation and number formatting on both sides.

Reproduce with `gtscribe bench` and `gtscribe score`
(`scripts/prepare-librispeech.sh` converts the audio).

## LibriSpeech test-clean (read audiobooks)

Full set: 2,620 clips, 40 speakers, 5.4 hours, sent at full speed,
4 December 2026. Every clip returned a result (0 failures).
Raw results: [evidence/librispeech-test-clean.jsonl](evidence/librispeech-test-clean.jsonl).

| Group | Clips | Words | WER | Exactly right |
|---|---|---|---|---|
| under 5 s | 1,089 | 10,117 | 7.98 % | 57.6 % |
| 5–15 s | 1,292 | 30,521 | 6.16 % | 36.1 % |
| over 15 s | 239 | 11,938 | 5.56 % | 20.1 % |
| **all** | **2,620** | **52,576** | **6.37 %** | **43.6 %** |

By speaker: best 2.1 %, median 6.2 %, worst 11.0 %.

What the differences are:

- Short function words heard as another (`in`/`and`, `a`/`the`, `an`/`and`).
- Homophones and contractions that are arguably correct (`its`/`it's`,
  `am`/`I'm`, `round`/`around`, `were`/`where`).
- Nineteenth-century vocabulary and proper names in the books
  (`counselled`, `Dedalus`, `woodbegirt`).

The corpus is literary prose read aloud, which is harder for a
voice-search recognizer than dictation or commands, so this is a
conservative baseline rather than a best case.

## Not measured yet

- Real-time (paced) sending compared with full speed
- Accents, noise, phone-quality audio, fast and slow speech
- Conversational speech, numbers, dates, names, commands
- Other locales
