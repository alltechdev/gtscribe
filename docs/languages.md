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
measures that for 16 of them.

## Accuracy with speech in that language

The first 120 clips of the FLEURS dev split of each language (people
reading Wikipedia sentences), sent at full speed with that locale, 4
December 2026. Word error rate after the same normalization as for English
(case and punctuation removed). Raw results:
[evidence/fleurs-dev/](evidence/fleurs-dev/); `scripts/prepare-fleurs.sh`
converts the audio, `gtscribe bench --locale` runs it.

| Language (FLEURS) | Locale sent | Clips | Words | WER | WER, spelling folded | Character error rate | Exactly right |
|---|---|---|---|---|---|---|---|
| Spanish (Latin America) | es_ES | 120 | 2,827 | 4.7 % | 4.7 % | 1.8 % | 52.5 % |
| Italian | it_IT | 119 | 2,845 | 6.2 % | 6.2 % | 2.0 % | 36.1 % |
| Ukrainian | uk_UA | 120 | 2,303 | 6.5 % | 6.5 % | 2.5 % | 45.0 % |
| Vietnamese | vi_VN | 120 | 3,630 | 7.0 % | 7.0 % | 4.6 % | 29.2 % |
| Portuguese (Brazil) | pt_BR | 120 | 2,616 | 7.5 % | 7.5 % | 3.2 % | 32.5 % |
| Indonesian | id_ID | 120 | 2,412 | 7.9 % | 7.9 % | 3.0 % | 38.3 % |
| Russian | ru_RU | 120 | 2,143 | 7.9 % | 7.2 % | 2.5 % | 38.3 % |
| German | de_DE | 120 | 2,310 | 8.8 % | 8.8 % | 2.3 % | 24.2 % |
| Polish | pl_PL | 120 | 2,105 | 9.3 % | 9.3 % | 3.1 % | 30.0 % |
| Turkish | tr_TR | 120 | 1,978 | 10.5 % | 10.2 % | 4.1 % | 40.0 % |
| French | fr_FR | 120 | 2,934 | 14.8 % | 14.8 % | 7.1 % | 16.7 % |
| Korean | ko_KR | 120 | 1,988 | 16.0 % | 16.0 % | 5.7 % | 17.5 % |
| Hindi | hi_IN | 120 | 2,714 | 20.2 % | 20.2 % | 11.2 % | 10.8 % |
| Swahili | sw_KE | 120 | 2,402 | 21.4 % | 21.4 % | 11.5 % | 15.0 % |
| Dutch | nl_NL | 120 | 2,645 | 23.1 % | 23.1 % | 8.1 % | 5.8 % |
| Arabic (Egypt) | ar_EG | 120 | 2,253 | 39.7 % | 10.2 % | 4.6 % | 0.0 % |

English on the same kind of material (FLEURS en_us test, 647 clips) is
9.9 %. One Italian clip failed (119 of 120).

The three error columns, all from the same results
(`gtscribe score`, `--fold`, `--fold --chars`):

- **WER**: words, after the normalization used for English (case and
  punctuation removed). Marks that belong to a word stay inside it: the
  joining sign in "हिन्दी", Arabic vowel marks, accents written as separate
  characters.
- **Spelling folded** (`--fold`): differences in writing that are not
  differences in hearing are removed on both sides. For Arabic the
  recognizer writes ه where the references have ة, and ا for أ and إ
  ("الترعه المائيه" for "الترعة المائية"); with those treated as the same
  letter the error rate falls from 39.7 % to 10.2 % and a third of the
  sentences are exactly right instead of none. Russian ё and е are one
  letter (7.9 → 7.2 %).
- **Character error rate** (`--chars`): characters compared, spaces
  ignored. This leaves out where words are divided (Dutch and German
  compounds, Korean spacing) and counts a wrong ending as one or two
  characters, not as a whole word.

What is still in these numbers besides hearing:

- Numbers: the references spell them out ("dertiende", "treizième"), the
  recognizer writes digits ("13", "13e"). The scorer only knows English
  number words.
- French: endings that sound the same ("géographiques" / "géographique",
  "n'étaient" / "n'était") count as errors.
- Names and foreign words, as in English.

So every one of these languages is recognized, and for those at the top of
the table about as well as English.

## Punctuation and formatting

- Capitalization and spoken-command formatting (`gtscribe-text`) are written
  for English.
- The small automatic punctuation model is English only. Its trainer is
  language-neutral and the sentence corpus it used exists for hundreds of
  languages, so another language is a retraining job plus an evaluation.
