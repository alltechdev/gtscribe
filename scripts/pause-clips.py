#!/usr/bin/env python3
"""Turn the pause workflow's data into lines for the punctuation `pauses`
example: the recognizer's words, the silence after each word, and the
reference mark after each word.

usage: pause-clips.py <results.jsonl> <manifest.tsv> <levels.jsonl> [lag seconds] > clips.tsv

A pause is a run of quiet 20 ms frames between stretches of speech, as
gtscribe_core::PauseDetector finds it in live audio. It is
given to the last word of the last partial result that arrived before the
pause ended plus `lag` (default 0), which is what a live client knows at
that moment. Words are lined up with the reference text to read the mark
after each one.
"""
import difflib
import json
import re
import sys

FRAME_S = 0.02


def norm(token):
    word = "".join(c for c in token.strip() if c.isalnum() or c in "'-’")
    return word.strip("'-’").lower().replace("’", "'")


def labelled(text):
    words, marks = [], []
    for token in text.split():
        trailing = token.rstrip("\"')]”’")
        last = trailing[-1:] if trailing else ""
        mark = {".": ".", "!": ".", ";": ".", ":": ".", "?": "?", ",": ","}.get(last, "_")
        word = norm(token)
        if not word:
            if marks and mark != "_":
                marks[-1] = mark
            continue
        words.append(word)
        marks.append(mark)
    return words, marks


def pauses(rms):
    """(start, end) in seconds of every quiet run between speech, found as
    gtscribe_core::PauseDetector finds them."""
    out, noise, heard, quiet_from = [], 160.0, False, None
    for i, v in enumerate(rms):
        if v > max(noise * 3.0, 160.0):
            if heard and quiet_from is not None:
                out.append((quiet_from * FRAME_S, i * FRAME_S))
            quiet_from = None
            heard = True
        else:
            noise += (max(v, 1.0) - noise) * 0.05
            if quiet_from is None:
                quiet_from = i
    return out


def gold_marks(final, ref_words, ref_marks):
    gold = ["_"] * len(final)
    sm = difflib.SequenceMatcher(a=final, b=ref_words, autojunk=False)
    for op, a0, a1, b0, b1 in sm.get_opcodes():
        if op == "equal" or (op == "replace" and a1 - a0 == b1 - b0):
            for k in range(a1 - a0):
                gold[a0 + k] = ref_marks[b0 + k]
        elif op == "replace" and a1 > a0:
            gold[a1 - 1] = ref_marks[b1 - 1]
        elif op == "delete" and a0 > 0:
            pass
        elif op == "insert" and a0 > 0 and ref_marks[b1 - 1] != "_":
            gold[a0 - 1] = ref_marks[b1 - 1]
    if gold and gold[-1] in ("_", ","):
        gold[-1] = "."
    return gold


def main():
    results, manifest, levels = sys.argv[1:4]
    lag = float(sys.argv[4]) if len(sys.argv) > 4 else 0.0
    refs = {}
    with open(manifest, encoding="utf-8") as f:
        for line in f:
            parts = line.rstrip("\n").split("\t")
            if len(parts) >= 3:
                refs[parts[0]] = parts[2]
    rms = {}
    with open(levels, encoding="utf-8") as f:
        for line in f:
            rec = json.loads(line)
            rms[rec["id"]] = rec["rms"]
    used = skipped = attached = lost = 0
    with open(results, encoding="utf-8") as f:
        for line in f:
            rec = json.loads(line)
            clip = rec["id"]
            if "text" not in rec or "audio_start_s" not in rec or clip not in refs or clip not in rms:
                skipped += 1
                continue
            final = [w for w in (norm(t) for t in rec["text"].split()) if w]
            if not final:
                skipped += 1
                continue
            start = rec["audio_start_s"]
            partials = [(t - start, [w for w in (norm(x) for x in text.split()) if w]) for t, text in rec.get("partial_times", [])]
            after = [0.0] * len(final)
            for s, e in pauses(rms[clip]):
                seen = [p for t, p in partials if t <= e + lag]
                if not seen or not seen[-1]:
                    lost += 1
                    continue
                words = seen[-1]
                k = len(words) - 1
                # The partial's last word, found at or near the same place in
                # the final text.
                hit = next((j for j in (k, k - 1, k + 1, k - 2, k + 2) if 0 <= j < len(final) and final[j] == words[-1]), None)
                if hit is None:
                    lost += 1
                    continue
                after[hit] = max(after[hit], e - s)
                attached += 1
            ref_words, ref_marks = labelled(refs[clip])
            gold = gold_marks(final, ref_words, ref_marks)
            print("\t".join([clip, " ".join(final), " ".join(f"{p:.2f}" for p in after), " ".join(gold)]))
            used += 1
    print(f"{used} clips, {skipped} skipped, {attached} pauses attached, {lost} not attached", file=sys.stderr)


if __name__ == "__main__":
    main()
