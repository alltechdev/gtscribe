#!/usr/bin/env python3
"""Word lists for fixing the recognizer's capitals.

usage: case-words.py lower|upper <min count> <min share> <text files...> > words.txt

lower: words that written English almost never capitalizes inside a
sentence, for undoing stray capitals ("a cold Lucid indifference").
upper: words it almost always capitalizes there ("Americans", "Monday"),
for capitals the recognizer left out. Use edited text for this one: people
chatting often type names and days in lower case.

Counts every word that does not start a sentence (the first word of a line
or the word after . ? ! : ; or a quotation mark) by how it is written, and
prints, sorted, the words seen at least <min count> times written that way
at least <min share> of the time. For lower, a capitalized word next to
another capitalized word (part of a name or a title: "Yellow River") is not
counted, as gtscribe-auto leaves those alone. Only plain ASCII words of two
letters or more, written as a capital and then lower case; never "I" or its
contractions.
"""
import re
import sys
from collections import defaultdict

TOKEN = re.compile(r"[A-Za-z][A-Za-z']*|[.?!:;\"“”]")


def main():
    mode, min_count, share = sys.argv[1], int(sys.argv[2]), float(sys.argv[3])
    assert mode in ("lower", "upper"), "lower or upper"
    counts = defaultdict(lambda: [0, 0, 0])  # lower, capitalized alone, capitalized next to another
    for path in sys.argv[4:]:
        with open(path, encoding="utf-8") as f:
            for line in f:
                # (word, starts a sentence) for the words of the line.
                words, start = [], True
                for m in TOKEN.finditer(line):
                    w = m.group()
                    if not w[0].isalpha():
                        start = True
                        continue
                    words.append((w, start))
                    start = False

                def capital(k):
                    w, at_start = words[k]
                    return w[0].isupper() and not at_start and w != "I" and not w.startswith("I'")

                for k, (w, at_start) in enumerate(words):
                    if at_start:
                        continue
                    if w.islower():
                        counts[w.lower()][0] += 1
                    elif w[1:].islower() or len(w) == 1:
                        alone = not ((k > 0 and capital(k - 1)) or (k + 1 < len(words) and words[k + 1][0][0].isupper()))
                        counts[w.lower()][1 if alone else 2] += 1

    def wanted(low, alone, beside):
        if mode == "lower":
            return low + alone >= min_count and low >= share * (low + alone)
        return low + alone + beside >= min_count and alone + beside >= share * (low + alone + beside)

    words = sorted(
        w for w, c in counts.items() if len(w) > 1 and w.isascii() and wanted(*c) and w != "i" and not w.startswith("i'")
    )
    sys.stdout.write("".join(w + "\n" for w in words))
    print(f"{len(words)} words", file=sys.stderr)


if __name__ == "__main__":
    main()
