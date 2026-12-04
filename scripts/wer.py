#!/usr/bin/env python3
"""Score `gtscribe bench` results against reference transcripts.

usage: wer.py <manifest.tsv> <results.jsonl> [--by speaker|length] [--worst N]

Manifest lines: id<TAB>pcm<TAB>reference[<TAB>tag]. Both sides are
normalized before comparison (case, punctuation, numbers written as digits,
a few spelling variants), because the recognizer formats text differently
from read-speech references. The raw recognized text is never modified.
"""
import argparse
import collections
import json
import re
import statistics

ONES = ("zero one two three four five six seven eight nine ten eleven twelve "
        "thirteen fourteen fifteen sixteen seventeen eighteen nineteen").split()
TENS = "twenty thirty forty fifty sixty seventy eighty ninety".split()
ORDINALS = {"1st": "first", "2nd": "second", "3rd": "third", "4th": "fourth",
            "5th": "fifth", "6th": "sixth", "7th": "seventh", "8th": "eighth",
            "9th": "ninth", "10th": "tenth", "11th": "eleventh", "12th": "twelfth",
            "20th": "twentieth"}
VARIANTS = {"ok": "okay", "mr": "mister", "mrs": "missus", "dr": "doctor",
            "st": "saint", "&": "and", "%": "percent"}


def number_words(n):
    if n < 20:
        return [ONES[n]]
    if n < 100:
        return [TENS[n // 10 - 2]] + ([ONES[n % 10]] if n % 10 else [])
    if n < 1000:
        return [ONES[n // 100], "hundred"] + (number_words(n % 100) if n % 100 else [])
    if n < 1_000_000:
        return number_words(n // 1000) + ["thousand"] + (number_words(n % 1000) if n % 1000 else [])
    return [str(n)]


def normalize(text):
    text = text.lower().replace("’", "'").replace("-", " ")
    text = re.sub(r"(\d),(\d{3})", r"\1\2", text)
    words = []
    for token in re.findall(r"[a-z0-9']+|[&%]", text):
        token = token.strip("'")
        if not token:
            continue
        if token in ORDINALS:
            words.append(ORDINALS[token])
        elif token.isdigit():
            words.extend(number_words(int(token)))
        else:
            words.append(VARIANTS.get(token, token))
    return words


def align(ref, hyp):
    """Return (substitutions, deletions, insertions, list of error pairs)."""
    n, m = len(ref), len(hyp)
    cost = [[0] * (m + 1) for _ in range(n + 1)]
    for i in range(n + 1):
        cost[i][0] = i
    for j in range(m + 1):
        cost[0][j] = j
    for i in range(1, n + 1):
        row, prev, r = cost[i], cost[i - 1], ref[i - 1]
        for j in range(1, m + 1):
            row[j] = min(prev[j - 1] + (r != hyp[j - 1]), prev[j] + 1, row[j - 1] + 1)
    i, j, subs, dels, ins, pairs = n, m, 0, 0, 0, []
    while i or j:
        if i and j and cost[i][j] == cost[i - 1][j - 1] + (ref[i - 1] != hyp[j - 1]):
            if ref[i - 1] != hyp[j - 1]:
                subs += 1
                pairs.append((ref[i - 1], hyp[j - 1]))
            i, j = i - 1, j - 1
        elif i and cost[i][j] == cost[i - 1][j] + 1:
            dels += 1
            pairs.append((ref[i - 1], ""))
            i -= 1
        else:
            ins += 1
            pairs.append(("", hyp[j - 1]))
            j -= 1
    return subs, dels, ins, pairs


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("manifest")
    ap.add_argument("results")
    ap.add_argument("--by", choices=("speaker", "length", "tag"))
    ap.add_argument("--worst", type=int, default=0)
    ap.add_argument("--confusions", type=int, default=0)
    args = ap.parse_args()

    refs, tags = {}, {}
    for line in open(args.manifest, encoding="utf-8"):
        parts = line.rstrip("\n").split("\t")
        if len(parts) >= 3:
            refs[parts[0]] = parts[2]
            tags[parts[0]] = parts[3] if len(parts) > 3 else ""
    results = {}
    for line in open(args.results, encoding="utf-8"):
        record = json.loads(line)
        results[record["id"]] = record  # the latest run of a clip wins

    groups = collections.defaultdict(lambda: [0, 0, 0, 0, 0, 0])  # words S D I clips exact
    confusions = collections.Counter()
    rows, failed = [], []
    for clip, record in results.items():
        if clip not in refs:
            continue
        if "error" in record:
            failed.append((clip, record["error"]))
            continue
        ref, hyp = normalize(refs[clip]), normalize(record["text"])
        s, d, i, pairs = align(ref, hyp)
        confusions.update(pairs)
        seconds = record["audio_s"]
        key = {"speaker": clip.split("-")[0], "tag": tags[clip],
               "length": "<5s" if seconds < 5 else "5-15s" if seconds < 15 else ">15s",
               None: "all"}[args.by]
        for name in {key, "all"}:
            g = groups[name]
            g[0] += len(ref); g[1] += s; g[2] += d; g[3] += i; g[4] += 1; g[5] += (s + d + i == 0)
        rows.append(((s + d + i) / max(1, len(ref)), clip, refs[clip], record["text"]))

    print(f"{'group':<12} {'clips':>6} {'words':>8} {'WER%':>7} {'sub':>6} {'del':>6} {'ins':>6} {'exact%':>7}")
    for name in sorted(groups, key=lambda k: (k == "all", k)):
        w, s, d, i, c, e = groups[name]
        print(f"{name:<12} {c:>6} {w:>8} {100 * (s + d + i) / max(1, w):>7.2f} {s:>6} {d:>6} {i:>6} {100 * e / c:>7.1f}")
    ok = [r for r in results.values() if "error" not in r]
    if ok:
        speed = [r["audio_s"] / r["took_s"] for r in ok if r["took_s"] > 0]
        print(f"\nclips ok {len(ok)}, failed {len(failed)}, missing {len(set(refs) - set(results))}; "
              f"audio {sum(r['audio_s'] for r in ok) / 3600:.2f} h; "
              f"median speed {statistics.median(speed):.1f}x realtime")
    for clip, error in failed[:20]:
        print(f"FAILED {clip}: {error}")
    if args.confusions:
        print("\nmost common differences (reference -> recognized):")
        for (a, b), count in confusions.most_common(args.confusions):
            print(f"{count:>5}  {a or '(nothing)'} -> {b or '(nothing)'}")
    for wer, clip, ref, hyp in sorted(rows, reverse=True)[:args.worst]:
        print(f"\n{clip}  WER {100 * wer:.0f}%\n  ref: {ref.lower()}\n  got: {hyp}")


if __name__ == "__main__":
    main()
