#!/usr/bin/env bash
# Text for a punctuation model in another language than English:
# sentences from Tatoeba (CC BY 2.0 FR), from the Common Voice sentence
# collection (CC0) and web text from C4 (ODC-BY), cleaned and split into
# training, tuning and held-out files as prepare-text-corpus.sh does.
#
#   scripts/prepare-text-other-language.sh <language> <Tatoeba code> <Common Voice file> <work dir> <corpus dir> [C4 shards] [more C4 files] [of]
#   scripts/prepare-text-other-language.sh es spa wiki.es.txt work corpus-ml
#   scripts/prepare-text-other-language.sh de deu wiki.de.txt work corpus-ml
#   scripts/prepare-text-other-language.sh fr fra wiki-1.fr.txt work corpus-ml
#   scripts/prepare-text-other-language.sh it ita wiki.it.txt work corpus-ml 8
#   scripts/prepare-text-other-language.sh pt por sentence-collector.txt work corpus-ml 4
#   scripts/prepare-text-other-language.sh nl nld sentence-collector.txt work corpus-ml 4
#   scripts/prepare-text-other-language.sh uk ukr sentence-collector.txt work corpus-ml 2
#   scripts/prepare-text-other-language.sh hi hin sentence-collector.txt work corpus-ml 2 8
#   scripts/prepare-text-other-language.sh ar ara sentence-collector.txt work corpus-ml 4 8
#   scripts/prepare-text-other-language.sh he heb sentence-collector.txt work corpus-ml 1 8
#
# The Common Voice file is one of those under server/data/<language>/ in
# its repository; C4 has its held-out web text of a language in 16 files
# or fewer (the sixth argument; the first three are used), and far more
# in its training part (the seventh argument takes that many files of it).
#
# Then train (two passes take a quarter of an hour):
#
#   cargo run --release -p gtscribe-punct --example nn -- \
#     corpus-ml/es-tatoeba:1,corpus-ml/es-wiki:0.4,corpus-ml/es-c4:1 \
#     corpus-ml/es-tatoeba.test.txt,corpus-ml/es-wiki.test.txt,corpus-ml/es-c4.test.txt \
#     --epochs 2 --hidden 128 --dim 24 --vocab-bits 14 --threads 2 --cut 0.25 \
#     --comma-precision 0.65 --model models/punct-es.bin
#
# Needs curl, bzcat, zcat and jq.
set -euo pipefail
lang=$1; tatoeba=$2; cv=$3; work=$4; out=$5; shards=$(printf '%05d' "${6:-16}")
here=$(cd "$(dirname "$0")/.." && pwd)
mkdir -p "$work" "$out"
dl() { [ -s "$work/$2" ] || { curl -sSfL --retry 3 -o "$work/$2.part" "$1" && mv "$work/$2.part" "$work/$2"; }; }
CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$here/target} cargo build -q --release --manifest-path "$here/Cargo.toml" -p gtscribe-punct --example prepare
prepare=${CARGO_TARGET_DIR:-$here/target}/release/examples/prepare

dl "https://downloads.tatoeba.org/exports/per_language/$tatoeba/${tatoeba}_sentences.tsv.bz2" "$tatoeba.tsv.bz2"
bzcat "$work/$tatoeba.tsv.bz2" | cut -f3 | "$prepare" > "$out/$lang-tatoeba.all.txt"
dl "https://raw.githubusercontent.com/common-voice/common-voice/main/server/data/$lang/$cv" "cv-$lang.txt"
"$prepare" < "$work/cv-$lang.txt" > "$out/$lang-wiki.all.txt"
# (C4 files Hebrew under its old code.)
c4=$lang; [ "$lang" = he ] && c4=iw
for k in 0 1 2; do
  [ "$k" -lt "${6:-16}" ] || break
  dl "https://huggingface.co/datasets/allenai/c4/resolve/main/multilingual/c4-$c4-validation.tfrecord-0000$k-of-$shards.json.gz" "c4-$lang-$k.json.gz"
done
# (The Hindi, Arabic and Hebrew web text has pages in other scripts among it.)
case $lang in
  hi) own() { LC_ALL=C.UTF-8 grep -aP '\p{Devanagari}' | LC_ALL=C.UTF-8 grep -avP '[\p{Hangul}\p{Han}\p{Cyrillic}\p{Arabic}]'; } ;;
  ar) own() { LC_ALL=C.UTF-8 grep -aP '\p{Arabic}' | LC_ALL=C.UTF-8 grep -avP '[\p{Hangul}\p{Han}\p{Cyrillic}\p{Devanagari}]'; } ;;
  he) own() { LC_ALL=C.UTF-8 grep -aP '\p{Hebrew}' | LC_ALL=C.UTF-8 grep -avP '[\p{Hangul}\p{Han}\p{Cyrillic}\p{Arabic}]'; } ;;
  *) own() { cat; } ;;
esac
# More web text where a language has little: the first files of C4's
# training part (1024 files for most languages).
for k in $(seq 0 $(( ${7:-0} - 1 ))); do
  dl "https://huggingface.co/datasets/allenai/c4/resolve/main/multilingual/c4-$c4.tfrecord-$(printf '%05d' "$k")-of-${8:-01024}.json.gz" "c4-$lang-more-$k.json.gz"
done
zcat "$work"/c4-"$lang"-[012].json.gz $(ls "$work"/c4-"$lang"-more-*.json.gz 2>/dev/null | head -n "${7:-0}") | jq -r '.text' | own | "$prepare" > "$out/$lang-c4.all.txt"

for source in tatoeba wiki c4; do
  f=$out/$lang-$source
  n=$(wc -l < "$f.all.txt")
  k=$(( n / 20 < 40000 ? n / 20 : 40000 ))
  head -n $(( n - 2 * k )) "$f.all.txt" > "$f.train.txt"
  sed -n "$(( n - 2 * k + 1 )),$(( n - k ))p" "$f.all.txt" > "$f.dev.txt"
  tail -n "$k" "$f.all.txt" > "$f.test.txt"
  rm "$f.all.txt"
  echo "$lang $source: $(( n - 2 * k )) train, $k dev, $k test"
done
