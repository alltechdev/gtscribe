#!/usr/bin/env bash
# Convert LibriSpeech FLAC files to raw 16 kHz mono s16le PCM and write a
# bench manifest (id<TAB>pcm<TAB>reference).
# usage: prepare-librispeech.sh <LibriSpeech/test-clean dir> <output dir>
set -euo pipefail
src=$1; out=$2
mkdir -p "$out/pcm"
: > "$out/manifest.tsv"
find "$src" -name '*.trans.txt' | sort | while read -r trans; do
  dir=$(dirname "$trans")
  while read -r id ref; do
    [ -f "$out/pcm/$id.pcm" ] || ffmpeg -nostdin -loglevel error -y -i "$dir/$id.flac" \
      -ar 16000 -ac 1 -acodec pcm_s16le -f s16le "$out/pcm/$id.pcm"
    printf '%s\tpcm/%s.pcm\t%s\n' "$id" "$id" "$ref" >> "$out/manifest.tsv"
  done < "$trans"
done
wc -l < "$out/manifest.tsv"
