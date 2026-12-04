#!/usr/bin/env bash
# Convert part of the Speech Commands v0.02 test set (Google, CC BY 4.0: one
# second clips of single command words, thousands of speakers, recorded on
# their own devices) to raw 16 kHz mono s16le PCM and write two manifests:
#   manifest.tsv  the ten command words: id<TAB>pcm/<id>.pcm<TAB>word<TAB>word
#   silence.tsv   background-noise clips with no speech (empty reference),
#                 to count words recognized where nothing was said
# The _unknown_ clips are skipped (they carry no transcript).
#
# Source: https://storage.googleapis.com/download.tensorflow.org/data/speech_commands_test_set_v0.02.tar.gz
# usage: prepare-speech-commands.sh <unpacked test set dir> <output dir> [every Nth clip=4]
set -euo pipefail
src=$1; out=$2; step=${3:-4}
mkdir -p "$out/pcm"
: > "$out/manifest.tsv"
: > "$out/silence.tsv"
for dir in "$src"/*/; do
  word=$(basename "$dir")
  [ "$word" = _unknown_ ] && continue
  n=0
  for wav in "$dir"*.wav; do
    n=$((n + 1))
    [ $(((n - 1) % step)) -eq 0 ] || continue
    id=${word//_/}-$(basename "$wav" .wav)
    [ -s "$out/pcm/$id.pcm" ] || ffmpeg -nostdin -loglevel error -y -i "$wav" \
      -ar 16000 -ac 1 -acodec pcm_s16le -f s16le "$out/pcm/$id.pcm"
    if [ "$word" = _silence_ ]; then
      printf '%s\tpcm/%s.pcm\t\tno speech\n' "$id" "$id" >> "$out/silence.tsv"
    else
      printf '%s\tpcm/%s.pcm\t%s\t%s\n' "$id" "$id" "${word^^}" "$word" >> "$out/manifest.tsv"
    fi
  done
done
wc -l "$out/manifest.tsv" "$out/silence.tsv"
