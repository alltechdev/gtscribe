# Languages

The recognition locale is a field in the request (`--locale` on the command
line, `locale` in the C and Java options, `Profile::locale` in Rust). The
default is `en_US`.

## Which locales does the service accept?

An unknown locale code falls back to US English. That gives a cheap test:
send the same English recording under each locale and see whether the result
differs from `en_US`. A different or empty result means the service loaded a
different language model for that code.

Probed live on 4 December 2026 with 112 locale codes
([raw results](evidence/locale-probe.tsv)):

- **103 codes select their own model.** 68 return text shaped by that
  language (for example Spanish words for `es_ES`), 35 return nothing for
  English audio (for example `fr_FR`, `ja_JP`, `ru_RU`, `ko_KR`, `pl_PL`).
- **9 codes behave exactly like `en_US`:** `en_US` itself, `en_CA`,
  `en_SG`, `cy_GB`, `ga_IE`, `yi_001`, `la_001`, `eo_001` and `haw_US`.
  For the two English ones that may simply be the same model; Welsh, Irish,
  Yiddish, Latin, Esperanto and Hawaiian appear unsupported.
  Yiddish was tried again on 6 December under seven more codes (`yi`,
  `yi_US`, `yi_IL`, `ji`, `ji_IL`, `yi_Hebr`, `yid`): each returned the
  `en_US` text word for word, while `he_IL` and `de_DE` loaded their own
  models for the same recording. There is no Yiddish here.

Locales that selected their own model:

Afrikaans, Albanian, Amharic, Arabic (AE, EG, SA), Armenian, Azerbaijani,
Basque, Bengali (BD, IN), Bosnian, Bulgarian, Burmese, Cantonese, Catalan,
Chinese (CN, HK, TW), Croatian, Czech, Danish, Dutch (BE, NL), English (AU,
GB, IE, IN, NZ, PH, ZA), Estonian, Filipino, Finnish, French (BE, CA, CH,
FR), Galician, Georgian, German (AT, CH, DE), Greek, Gujarati, Hebrew,
Hindi, Hungarian, Icelandic, Indonesian, Italian (CH, IT), Japanese,
Javanese, Kannada, Kazakh, Khmer, Korean, Lao, Latvian, Lithuanian,
Macedonian, Malay, Malayalam, Marathi, Mongolian, Nepali, Norwegian,
Persian, Polish, Portuguese (BR, PT), Punjabi, Romanian, Russian, Serbian,
Sinhala, Slovak, Slovenian, Spanish (AR, CO, ES, MX, US), Sundanese,
Swahili (KE, TZ), Swedish, Tamil (IN, LK), Telugu, Thai, Turkish,
Ukrainian, Urdu (IN, PK), Uzbek, Vietnamese, Zulu.

That is about 75 languages. The list of codes tried was not exhaustive, so
there may be more.

## What this does not show

Accepting a locale is not the same as recognizing it well; the next section
measures that for 20 of them.

## Accuracy with speech in that language

The first 120 clips of the FLEURS dev split of each language (people
reading Wikipedia sentences), sent at full speed with that locale, 4
December 2026. Raw results:
[evidence/fleurs-dev/](evidence/fleurs-dev/); `scripts/prepare-fleurs.sh`
converts the audio, `gtscribe bench --locale` runs it.

| Language (FLEURS) | Locale sent | Clips | Words | WER | WER, spelling folded | Character error rate | Exactly right |
|---|---|---|---|---|---|---|---|
| Spanish (Latin America) | es_ES | 120 | 2,802 | 4.7 % | 4.7 % | 1.7 % | 52.5 % |
| Italian | it_IT | 119 | 2,786 | 6.4 % | 6.4 % | 1.8 % | 36.1 % |
| Ukrainian | uk_UA | 120 | 2,211 | 6.7 % | 6.7 % | 2.5 % | 45.0 % |
| Vietnamese | vi_VN | 120 | 3,602 | 7.1 % | 7.1 % | 4.6 % | 29.2 % |
| Portuguese (Brazil) | pt_BR | 120 | 2,598 | 7.2 % | 7.2 % | 2.7 % | 32.5 % |
| Indonesian | id_ID | 120 | 2,342 | 7.9 % | 7.9 % | 2.4 % | 38.3 % |
| Russian | ru_RU | 120 | 2,116 | 8.2 % | 7.5 % | 2.3 % | 38.3 % |
| German | de_DE | 120 | 2,303 | 8.8 % | 8.8 % | 2.4 % | 24.2 % |
| Polish | pl_PL | 120 | 2,074 | 9.5 % | 9.5 % | 3.1 % | 30.0 % |
| Turkish | tr_TR | 120 | 1,962 | 10.2 % | 10.0 % | 3.2 % | 40.0 % |
| French | fr_FR | 120 | 2,866 | 15.2 % | 15.2 % | 7.1 % | 16.7 % |
| Korean | ko_KR | 120 | 1,982 | 16.0 % | 16.0 % | 5.6 % | 17.5 % |
| Hindi | hi_IN | 120 | 2,693 | 20.2 % | 19.0 % | 10.6 % | 10.8 % |
| Swahili | sw_KE | 120 | 2,374 | 21.6 % | 21.6 % | 11.6 % | 15.0 % |
| Dutch | nl_NL | 120 | 2,599 | 23.4 % | 23.4 % | 8.4 % | 5.8 % |
| Hebrew | he_IL | 120 | 2,053 | 30.8 % | 30.8 % | 17.0 % | 9.2 % |
| Arabic (Egypt) | ar_EG | 120 | 2,228 | 40.1 % | 10.3 % | 4.5 % | 0.0 % |

Languages written without spaces between words, by characters only:

| Language (FLEURS) | Locale sent | Clips | Characters | Character error rate |
|---|---|---|---|---|
| Thai | th_TH | 120 | 13,052 | 5.3 % |
| Japanese | ja_JP | 120 | 5,922 | 6.1 % |
| Cantonese | yue_HK | 120 | 4,345 | 10.6 % |
| Mandarin (simplified) | cmn_Hans_CN | 120 | 4,439 | 18.0 % |

Hebrew was added on 6 December and is the least accurate of them by
characters: one character in six is wrong or missing. Part of that is
not hearing: Hebrew spells many words with or without a vowel letter
("המילים", "המלים"), and eight of the 328 dev recordings are cut off
before their sentence ends. A third of its recordings are also far
quieter than the rest and are recognized worse (35.9 % against 25.4 %
by words), though not because they are quiet: raised to a normal level
they do hardly better (docs/reliability.md, "Speech that gets quieter
during a session"). Joined into long recordings, the quiet ones after
loud ones are largely left out, and the service then says nothing for 8
to 15 s at a time ("Nothing said for longer than the read timeout").
There is no Yiddish (above).

English on the same kind of material (FLEURS en_us test, 647 clips) is
9.9 % by words. One Italian clip failed (119 of 120); none in the other
languages.

The error columns all come from the same results
(`gtscribe score --plain`, with `--fold`, with `--fold --chars`):

- **WER**: words, with case and punctuation removed. `--plain` switches off
  what the scorer does for English only (reading "2" as "two", "Dr." as
  "doctor"). Marks that belong to a word stay inside it: the joining sign
  in "हिन्दी", Arabic vowel marks, accents written as separate characters.
- **Spelling folded** (`--fold`): differences in writing that are not
  differences in hearing are removed on both sides. For Arabic the
  recognizer writes ه where the references have ة, and ا for أ and إ
  ("الترعه المائيه" for "الترعة المائية"); with those treated as the same
  letter the error rate falls from 40.1 % to 10.3 % and a third of the
  sentences are exactly right instead of none. Russian ё and е are one
  letter (8.2 → 7.5 %), and so are Hindi letters with and without the dot
  for borrowed sounds ("ज़्यादा", "ज्यादा": 20.2 → 19.0 %).
- **Character error rate** (`--chars`): characters compared, spaces
  ignored. This leaves out where words are divided (Dutch and German
  compounds, Korean spacing) and counts a wrong ending as one or two
  characters, not as a whole word.

What is still in these numbers besides hearing:

- Numbers: the references spell them out ("dertiende", "treizième"), the
  recognizer writes digits ("13", "13e"). `score --numbers LANG` counts
  every number as one token however it is written (it does not check the
  value), for the nine languages whose number words it knows:

  | | WER, spelling folded | With numbers set aside |
  |---|---|---|
  | Spanish | 4.7 % | 4.5 % |
  | Italian | 6.4 % | 5.9 % |
  | Portuguese | 7.2 % | 6.6 % |
  | Indonesian | 7.9 % | 6.6 % |
  | German | 8.8 % | 8.3 % |
  | Turkish | 10.0 % | 8.5 % |
  | French | 15.2 % | 14.1 % |
  | Swahili | 21.6 % | 20.4 % |
  | Dutch | 23.4 % | 22.2 % |

  So the way numbers are written explains about one point, not the
  distance between languages. What is left in Dutch are misheard words
  ("skiër maciej krezel" as "skiën maat Secret del").
- French: endings that sound the same ("géographiques" / "géographique",
  "n'étaient" / "n'était") count as errors.
- Chinese: words that sound the same ("它" and "他"), and the Mandarin
  references carry names again in Latin letters in brackets
  ("柏崎刈羽 (kashiwazaki kariwa)"), which nobody reads out: Latin letters
  missing from the result are the most common Mandarin "error". Without
  the bracketed parts (`score --no-brackets`) Mandarin is 15.6 %. In the
  Thai and Cantonese references the brackets hold words that are read
  out, so there the option makes the numbers worse (6.2 % and 11.8 %) and
  the table does not use it.
- Names and foreign words, as in English.

So every one of these twenty languages is recognized, and for those at the
top of the first table about as well as English.

## Punctuation and formatting

- Capitalization and spoken-command formatting (`gtscribe-text`) are written
  for English.
- Automatic punctuation is built in for English and comes as a model
  file for Spanish, German, French, Italian, Portuguese, Dutch, Polish,
  Russian, Indonesian, Turkish, Ukrainian, Vietnamese, Korean, Hindi,
  Hebrew and Arabic
  (`models/punct-es.bin`, `-de`, `-fr`, `-it`, `-pt`, `-nl`, `-pl`, `-ru`,
  `-id`, `-tr`, `-uk`, `-vi`, `-ko`, `-hi`, `-he`, `-ar`): `--punctuation-model` in the CLI and
  on the relay, `Language::from_model` in Rust, `gts_live_new_with_model`
  in C, `new LivePunctuation(model, locale)` in Java and .NET. Spanish questions
  get their opening mark, French ones outside Canada the no-break space
  before the question mark; the recognizer's own capitals stay (German
  nouns arrive capitalized). Measured on every FLEURS dev recording of
  the thirteen languages recognized live: [text-quality.md](text-quality.md),
  "Other languages".
- A further language is its text and a training run of half an hour:
  `scripts/prepare-text-other-language.sh` fetches Tatoeba sentences, the
  Wikipedia sentences of Common Voice and web text, and prints nothing
  language-specific into the model.
- Grammar fixes are English only.
