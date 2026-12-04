#!/usr/bin/env bash
# Download part of EdAcc (Edinburgh International Accents of English Corpus,
# CC BY-SA 4.0: conversations between speakers of about 40 accents of
# English) through the Hugging Face dataset viewer API, convert it to raw
# 16 kHz mono s16le PCM and write a bench manifest:
#   id<TAB>pcm/<id>.pcm<TAB>reference<TAB>accent
# Ids are <conversation><side>-<row>, so `score --by speaker` groups by
# speaker and `--by tag` by accent. meta.tsv adds speaker, gender and L1.
#
# References: annotation tags (<LAUGH>, <OVERLAP>, ...) and hesitations
# (uh, um, mm, hmm, mhm, erm) are removed, since the recognizer does not
# write hesitations. Segments marked <FOREIGN> or
# IGNORE_TIME_SEGMENT_IN_SCORING, and segments with no words left, are
# skipped.
#
# usage: prepare-edacc.sh <output dir> [every Nth segment=4] [split=test]
# needs: curl, jq, ffmpeg
set -euo pipefail
out=$1; step=${2:-4}; split=${3:-test}
api="https://datasets-server.huggingface.co/rows?dataset=edinburghcstr/edacc&config=default&split=$split"
get() { curl -fsS --retry 8 --retry-delay 5 "$@"; }
mkdir -p "$out/pcm" "$out/wav"
total=$(get "$api&offset=0&length=1" | jq .num_rows_total)
: > "$out/manifest.tsv"
: > "$out/meta.tsv"
for ((off = 0; off < total; off += 100)); do
  get "$api&offset=$off&length=100" | jq -r --argjson step "$step" '
    .rows[] | select(.row_idx % $step == 0) | .row as $r
    | [.row_idx, $r.speaker, $r.accent, $r.gender, $r.l1, $r.text, $r.audio[0].src] | @tsv' > "$out/page.tsv"
  : > "$out/curl.cfg"
  while IFS=$'\t' read -r row spk accent gender l1 text url; do
    case $text in *'<FOREIGN>'* | *IGNORE_TIME_SEGMENT_IN_SCORING*) continue ;; esac
    ref=$(sed -E 's/<[^>]*>/ /g; s/\b(UH|UM|UHM|ERM|MM|MMM|MHM|HMM|HM)\b/ /g; s/ +/ /g; s/^ //; s/ $//' <<< "$text")
    [ -n "$ref" ] || continue
    s=${spk#EDACC-}
    id=$(printf '%s-%05d' "${s//-/}" "$row")
    [ -s "$out/pcm/$id.pcm" ] || printf 'url = "%s"\noutput = "%s"\n' "$url" "$out/wav/$id.wav" >> "$out/curl.cfg"
    printf '%s\tpcm/%s.pcm\t%s\t%s\n' "$id" "$id" "$ref" "$accent" >> "$out/manifest.tsv"
    printf '%s\t%s\t%s\t%s\t%s\n' "$id" "$spk" "$accent" "$gender" "$l1" >> "$out/meta.tsv"
  done < "$out/page.tsv"
  [ -s "$out/curl.cfg" ] && { get -Z --parallel-max 4 -K "$out/curl.cfg" || echo "some downloads failed at offset $off" >&2; }
  for w in "$out"/wav/*.wav; do
    [ -e "$w" ] || continue
    id=$(basename "$w" .wav)
    ffmpeg -nostdin -loglevel error -y -i "$w" -ar 16000 -ac 1 -acodec pcm_s16le -f s16le "$out/pcm/$id.pcm" && rm "$w"
  done
  echo "$((off + 100))/$total rows, $(wc -l < "$out/manifest.tsv") segments" >&2
done
rm -f "$out/page.tsv" "$out/curl.cfg"
# Keep only segments whose audio arrived.
while IFS=$'\t' read -r id path rest; do
  [ -s "$out/$path" ] && printf '%s\t%s\t%s\n' "$id" "$path" "$rest"
done < "$out/manifest.tsv" > "$out/manifest.ok"
mv "$out/manifest.ok" "$out/manifest.tsv"
wc -l < "$out/manifest.tsv"
