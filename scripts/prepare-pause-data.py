#!/usr/bin/env python3
"""Pick LibriSpeech utterances that have punctuated references
(LibriSpeech-PC), convert them to 16 kHz PCM, and record the audio level of
every 20 ms frame, for measuring pauses as a punctuation signal.

usage: prepare-pause-data.py <LibriSpeech-PC manifests dir> <LibriSpeech dir> <out dir> <count>

Writes <out>/manifest.tsv (id, pcm path, punctuated reference) for
`gtscribe bench`, and <out>/levels.jsonl with one record per clip:
{"id": ..., "rms": [one integer RMS per 20 ms frame]}.
"""
import json
import math
import os
import random
import subprocess
import sys
from array import array

FRAME_BYTES = 640  # 20 ms at 16 kHz, 16-bit mono


def manifest_entries(root):
    entries = {}
    for dirpath, _, files in os.walk(root):
        for name in files:
            if "test-clean" not in name or not name.endswith(".json"):
                continue
            with open(os.path.join(dirpath, name), encoding="utf-8") as f:
                for line in f:
                    line = line.strip()
                    if not line:
                        continue
                    rec = json.loads(line)
                    clip = os.path.splitext(os.path.basename(rec["audio_filepath"]))[0]
                    entries[clip] = rec["text"]
    return entries


def flac_paths(root):
    paths = {}
    for dirpath, _, files in os.walk(root):
        for name in files:
            if name.endswith(".flac"):
                paths[name[:-5]] = os.path.join(dirpath, name)
    return paths


def levels(pcm):
    samples = array("h")
    samples.frombytes(pcm[: len(pcm) // 2 * 2])
    if sys.byteorder == "big":
        samples.byteswap()
    per = FRAME_BYTES // 2
    out = []
    for i in range(0, len(samples) - per + 1, per):
        frame = samples[i : i + per]
        out.append(int(math.sqrt(sum(v * v for v in frame) / per)))
    return out


def main():
    pc_dir, ls_dir, out, count = sys.argv[1], sys.argv[2], sys.argv[3], int(sys.argv[4])
    refs = manifest_entries(pc_dir)
    flacs = flac_paths(ls_dir)
    ids = sorted(i for i in refs if i in flacs)
    print(f"{len(refs)} punctuated references, {len(flacs)} recordings, {len(ids)} in both")
    chosen = sorted(random.Random(1).sample(ids, min(count, len(ids))))
    os.makedirs(os.path.join(out, "pcm"), exist_ok=True)
    with open(os.path.join(out, "manifest.tsv"), "w", encoding="utf-8") as man, open(
        os.path.join(out, "levels.jsonl"), "w", encoding="utf-8"
    ) as lev:
        for clip in chosen:
            pcm_path = os.path.join(out, "pcm", clip + ".pcm")
            subprocess.run(
                ["ffmpeg", "-nostdin", "-loglevel", "error", "-y", "-i", flacs[clip],
                 "-ar", "16000", "-ac", "1", "-acodec", "pcm_s16le", "-f", "s16le", pcm_path],
                check=True,
            )
            with open(pcm_path, "rb") as f:
                rms = levels(f.read())
            ref = " ".join(refs[clip].split())
            man.write(f"{clip}\tpcm/{clip}.pcm\t{ref}\n")
            lev.write(json.dumps({"id": clip, "rms": rms}) + "\n")
    print(f"{len(chosen)} clips written to {out}")


if __name__ == "__main__":
    main()
