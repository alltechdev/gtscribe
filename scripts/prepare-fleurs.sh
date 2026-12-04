#!/usr/bin/env bash
# Convert the FLEURS en_us test split (Google, CC BY 4.0: Wikipedia sentences
# read by US English speakers) to raw 16 kHz mono s16le PCM and write a bench
# manifest: id<TAB>pcm/<id>.pcm<TAB>reference<TAB>gender
# The reference is the raw transcription (with digits and punctuation;
# `gtscribe score` normalizes both sides). Ids are <sentence>-<file>, so
# `score --by speaker` groups readings of the same sentence.
#
# Source, from https://huggingface.co/datasets/google/fleurs/tree/main/data/en_us:
#   test.tsv and audio/test.tar.gz (unpacked: test/*.wav)
# Other languages and splits have the same layout (data/<language>/dev.tsv,
# audio/dev.tar.gz).
# usage: prepare-fleurs.sh <dir with test.tsv and test/> <output dir> [split=test] [first N clips]
set -euo pipefail
src=$1; out=$2; split=${3:-test}; limit=${4:-0}
mkdir -p "$out/pcm"
: > "$out/manifest.tsv"
while IFS=$'\t' read -r sentence file raw _norm _chars _samples gender; do
  id=$sentence-${file%.wav}
  [ -s "$out/pcm/$id.pcm" ] || ffmpeg -nostdin -loglevel error -y -i "$src/$split/$file" \
    -ar 16000 -ac 1 -acodec pcm_s16le -f s16le "$out/pcm/$id.pcm"
  printf '%s\tpcm/%s.pcm\t%s\t%s\n' "$id" "$id" "$raw" "${gender,,}" >> "$out/manifest.tsv"
done < <(if [ "$limit" -gt 0 ]; then head -n "$limit" "$src/$split.tsv"; else cat "$src/$split.tsv"; fi)
wc -l < "$out/manifest.tsv"
