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

Accepting a locale is not the same as recognizing it well. Accuracy has only
been measured for US English ([accuracy.md](accuracy.md)). Each other
language needs a run with real speech in that language before any claim
about quality.

## Punctuation and formatting

- Capitalization and spoken-command formatting (`gtscribe-text`) are written
  for English.
- The small automatic punctuation model is English only. Its trainer is
  language-neutral and the sentence corpus it used exists for hundreds of
  languages, so another language is a retraining job plus an evaluation.
