#!/usr/bin/env python3
"""Score formatted transcripts against punctuated, cased references
(LibriSpeech-PC): capitals and punctuation as a reader sees them.

usage: score-formatting.py <references.jsonl> <formatted.tsv> [more formatted.tsv ...]

references.jsonl: LibriSpeech-PC manifest lines ({"audio_filepath", "text"}).
formatted.tsv: id<TAB>text, one line per utterance, e.g. recognizer output
run through gtscribe_auto::auto_format. Several files are scored on the
utterances they all have, side by side.

Words are lined up ignoring case and punctuation; only words the
recognizer got right count. For each: is its capital right (counted
separately inside a sentence and at its start), and is the mark after it
right (sentence end . ! ? ; : as one, question mark, comma).
"""
import difflib
import json
import os
import re
import sys
from collections import Counter

END = re.compile(r"[.?!;:][\"')”’]*$")


def tokens(text):
    """(word, capitalized, mark after it, starts a sentence)."""
    out, start = [], True
    for tok in text.split():
        word = re.sub(r"^[^\w']+|[^\w']+$", "", tok)
        mark = ""
        if END.search(tok):
            mark = "?" if "?" in tok[-3:] else "."
        elif tok.rstrip("\"')”’").endswith(","):
            mark = ","
        if not word:
            if out and mark:
                out[-1] = out[-1][:2] + (mark, out[-1][3])
            if mark in ".?":
                start = True
            continue
        out.append((word, word[0].isupper(), mark, start))
        start = mark in (".", "?")
    return out


def load_refs(path):
    refs = {}
    with open(path, encoding="utf-8") as f:
        for line in f:
            line = line.strip()
            if line:
                rec = json.loads(line)
                refs[os.path.splitext(os.path.basename(rec["audio_filepath"]))[0]] = rec["text"]
    return refs


def load(path):
    out = {}
    with open(path, encoding="utf-8") as f:
        for line in f:
            if "\t" in line:
                k, v = line.rstrip("\n").split("\t", 1)
                out[k] = v
    return out


def score(ref, hyp, c):
    r, h = tokens(ref), tokens(hyp)
    norm = lambda t: [w.lower().replace("’", "'") for w, *_ in t]
    sm = difflib.SequenceMatcher(a=norm(h), b=norm(r), autojunk=False)
    for op, a0, a1, b0, b1 in sm.get_opcodes():
        if op != "equal":
            continue
        for k in range(a1 - a0):
            hw, hcap, hmark, _ = h[a0 + k]
            rw, rcap, rmark, rstart = r[b0 + k]
            if rw in ("I",) or rw.startswith("I'"):
                continue
            where = "start" if rstart else "inside"
            c[f"{where} words"] += 1
            if hcap != rcap:
                c[f"{where} {'stray' if hcap else 'missing'} capital"] += 1
            last = b0 + k == len(r) - 1
            if last:
                continue
            c["gaps"] += 1
            for mark in (".", "?", ","):
                kind = {".": "end", "?": "question", ",": "comma"}[mark]
                is_r = rmark in ".?" if mark == "." else rmark == mark
                is_h = hmark in ".?" if mark == "." else hmark == mark
                if is_r and is_h:
                    c[f"{kind} tp"] += 1
                elif is_h:
                    c[f"{kind} fp"] += 1
                elif is_r:
                    c[f"{kind} fn"] += 1


def f1(c, kind):
    tp, fp, fn = c[f"{kind} tp"], c[f"{kind} fp"], c[f"{kind} fn"]
    p, r = tp / max(tp + fp, 1), tp / max(tp + fn, 1)
    return f"{100 * p:5.1f} / {100 * r:5.1f} / {100 * 2 * p * r / max(p + r, 1e-9):5.1f}"


def main():
    refs = load_refs(sys.argv[1])
    runs = [(p, load(p)) for p in sys.argv[2:]]
    ids = sorted(set(refs).intersection(*[set(d) for _, d in runs]))
    print(f"{len(ids)} utterances")
    for path, d in runs:
        c = Counter()
        for i in ids:
            score(refs[i], d[i], c)
        inside, start = c["inside words"], c["start words"]
        print(f"== {path}")
        print(f"  inside a sentence: {inside} words, stray capitals {c['inside stray capital']} ({100 * c['inside stray capital'] / max(inside, 1):.2f} %), missing capitals {c['inside missing capital']} ({100 * c['inside missing capital'] / max(inside, 1):.2f} %)")
        print(f"  sentence starts:   {start} words, not capitalized {c['start missing capital']}")
        print(f"  P / R / F1  sentence end {f1(c, 'end')}   question {f1(c, 'question')}   comma {f1(c, 'comma')}")


if __name__ == "__main__":
    main()
