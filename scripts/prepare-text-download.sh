#!/usr/bin/env bash
# Download the public, freely licensed English text used to train the
# punctuation model (crates/gtscribe-punct) and extract it to plain text,
# one turn, sentence or paragraph per line. Licences: see docs/text-quality.md.
#
# usage: prepare-text-download.sh <output dir>
#
# Writes <out>/raw/<source>.txt; turn them into training lines with
# scripts/prepare-text-corpus.sh. Already downloaded files are kept.
set -euo pipefail
out=$1
mkdir -p "$out/download" "$out/raw"
dl() { # url file
  [ -s "$out/download/$2" ] && return 0
  curl -sSfL --retry 3 -o "$out/download/$2.part" "$1" || { echo "skipped $1" >&2; rm -f "$out/download/$2.part"; return 1; }
  mv "$out/download/$2.part" "$out/download/$2"
}

# Tatoeba (CC BY 2.0 FR): short everyday sentences.
src_tatoeba() {
  dl https://downloads.tatoeba.org/exports/per_language/eng/eng_sentences.tsv.bz2 tatoeba.tsv.bz2
  bzcat "$out/download/tatoeba.tsv.bz2" | cut -f3 > "$out/raw/tatoeba.txt"
}

# Schema-Guided Dialogue (CC BY-SA 4.0): requests to a virtual assistant.
src_sgd() {
  sgd=https://raw.githubusercontent.com/google-research-datasets/dstc8-schema-guided-dialogue/master
  : > "$out/raw/sgd.txt"
  for split in train:127 dev:20 test:34; do
    for k in $(seq -f %03g 1 "${split#*:}"); do
      dl "$sgd/${split%%:*}/dialogues_$k.json" "sgd-${split%%:*}-$k.json"
      jq -r '.[].turns[].utterance' "$out/download/sgd-${split%%:*}-$k.json" >> "$out/raw/sgd.txt"
    done
  done
}

# Taskmaster-1 and -2 (CC BY 4.0): spoken and typed task dialogues.
src_taskmaster() {
  tm=https://raw.githubusercontent.com/google-research-datasets/Taskmaster/master
  : > "$out/raw/taskmaster.txt"
  for f in TM-1-2019/self-dialogs.json TM-1-2019/woz-dialogs.json TM-2-2020/data/flights.json TM-2-2020/data/food-ordering.json \
    TM-2-2020/data/hotels.json TM-2-2020/data/movies.json TM-2-2020/data/music.json TM-2-2020/data/restaurant-search.json TM-2-2020/data/sports.json; do
    name=tm-$(basename "$f")
    dl "$tm/$f" "$name" || continue
    jq -r '.[].utterances[].text' "$out/download/$name" >> "$out/raw/taskmaster.txt"
  done
}

# Topical-Chat (CDLA-Sharing 1.0): casual chat between two people.
src_topical() {
  : > "$out/raw/topical.txt"
  for split in train valid_freq test_freq; do
    dl "https://raw.githubusercontent.com/alexa/Topical-Chat/master/conversations/$split.json" "topical-$split.json"
    jq -r '.[].content[].message' "$out/download/topical-$split.json" >> "$out/raw/topical.txt"
  done
}

# TinyStories (CDLA-Sharing 1.0): simple narrative with dialogue.
# The first 200 MB of the GPT-4 training split and the whole validation split.
src_tinystories() {
  ts=https://huggingface.co/datasets/roneneldan/TinyStories/resolve/main
  dl "$ts/TinyStoriesV2-GPT4-valid.txt" tinystories-valid.txt
  [ -s "$out/download/tinystories-train-200m.txt" ] || curl -sSfL -r 0-209715199 -o "$out/download/tinystories-train-200m.txt" "$ts/TinyStoriesV2-GPT4-train.txt"
  cat "$out/download/tinystories-valid.txt" "$out/download/tinystories-train-200m.txt" | grep -v '^<|endoftext|>' > "$out/raw/tinystories.txt"
}

# Common Voice sentence collection (CC0): sentences written to be read aloud.
src_commonvoice() {
  dl https://raw.githubusercontent.com/common-voice/common-voice/main/server/data/en/wiki.en.txt cv-wiki.txt
  cp "$out/download/cv-wiki.txt" "$out/raw/commonvoice.txt"
}

# C4 validation shards (ODC-BY): modern web prose, messages, emails, blogs.
src_c4() {
  : > "$out/raw/c4.txt"
  for k in 0 1; do
    dl "https://huggingface.co/datasets/allenai/c4/resolve/main/en/c4-validation.0000$k-of-00008.json.gz" "c4-val-$k.json.gz"
    zcat "$out/download/c4-val-$k.json.gz" | jq -r '.text' >> "$out/raw/c4.txt"
  done
}

# Project Gutenberg (public domain in the US): novels with plenty of
# dialogue. Wrapped lines are joined into one paragraph per line.
src_gutenberg() {
  : > "$out/raw/gutenberg.txt"
  for id in 1342 11 1661 98 74 345 174 1400 158 161 105 121 215 910 120 43 35 36 5230 16 55 113 45 514 2097 244 2852 834 108 1260 768 25344 236 219 2814 160 829 730 46 766 1023 2148 271 3176 4276 1259 2166 2833 28054 30254 3268 155 583 1155 863 2701; do
    dl "https://www.gutenberg.org/cache/epub/$id/pg$id.txt" "pg$id.txt" || continue
    tr -d '\r' < "$out/download/pg$id.txt" \
      | sed -n '/^\*\*\* *START OF/,/^\*\*\* *END OF/p' | sed '1d;$d' \
      | awk 'BEGIN{p=""} /^[[:space:]]*$/ {if (p!="") print p; p=""; next} {sub(/^[[:space:]]+/, ""); p = (p=="" ? $0 : p " " $0)} END{if (p!="") print p}' \
      >> "$out/raw/gutenberg.txt"
  done
}

# Fallback when gutenberg.org cannot be reached: the 18 public-domain books
# of NLTK's Gutenberg selection, from GitHub.
src_gutenberg_nltk() {
  dl https://raw.githubusercontent.com/nltk/nltk_data/gh-pages/packages/corpora/gutenberg.zip gutenberg-nltk.zip
  rm -rf "$out/download/gutenberg-nltk" && mkdir -p "$out/download/gutenberg-nltk"
  unzip -q -o "$out/download/gutenberg-nltk.zip" -d "$out/download/gutenberg-nltk"
  for f in "$out"/download/gutenberg-nltk/gutenberg/*.txt; do
    tr -d '\r' < "$f" \
      | awk 'BEGIN{p=""} /^[[:space:]]*$/ {if (p!="") print p; p=""; next} {sub(/^[[:space:]]+/, ""); p = (p=="" ? $0 : p " " $0)} END{if (p!="") print p}'
  done > "$out/raw/gutenberg.txt"
}

# A source whose host cannot be reached is skipped (its raw file removed),
# so the others can still be used.
for name in tatoeba sgd taskmaster topical tinystories commonvoice c4 gutenberg; do
  if ! (set -e; "src_$name") || [ ! -s "$out/raw/$name.txt" ]; then
    echo "source $name: not available" >&2
    rm -f "$out/raw/$name.txt"
    if [ "$name" = gutenberg ]; then
      (set -e; src_gutenberg_nltk) || { echo "source gutenberg (NLTK): not available" >&2; rm -f "$out/raw/gutenberg.txt"; }
    fi
  fi
done

wc -l "$out"/raw/*.txt
