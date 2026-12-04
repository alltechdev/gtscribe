#!/usr/bin/env bash
# Turn the text downloaded by prepare-text-download.sh into training,
# tuning and held-out files for the punctuation model.
#
# usage: prepare-text-corpus.sh <download output dir> <corpus dir>
#
# For every source, <corpus>/<source>.{train,dev,test}.txt: one sentence per
# line, in the original order. The last 5 % of each source (at most 40,000
# lines) is the held-out test set and the 5 % before it the tuning set, so
# no dialogue, story or book is split across train and test except at the
# boundary.
set -euo pipefail
raw=$1/raw; out=$2
here=$(cd "$(dirname "$0")/.." && pwd)
mkdir -p "$out"
CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$here/target} cargo build -q --release --manifest-path "$here/Cargo.toml" -p gtscribe-punct --example prepare
prepare=${CARGO_TARGET_DIR:-$here/target}/release/examples/prepare
for spec in tatoeba: sgd:--strict taskmaster:--strict topical:--strict tinystories:--quotes commonvoice: c4: gutenberg:--quotes; do
  name=${spec%%:*}; flags=${spec#*:}
  [ -s "$raw/$name.txt" ] || { echo "missing $raw/$name.txt" >&2; continue; }
  # shellcheck disable=SC2086
  "$prepare" $flags < "$raw/$name.txt" > "$out/$name.all.txt"
  n=$(wc -l < "$out/$name.all.txt")
  k=$(( n / 20 < 40000 ? n / 20 : 40000 ))
  head -n $(( n - 2 * k )) "$out/$name.all.txt" > "$out/$name.train.txt"
  sed -n "$(( n - 2 * k + 1 )),$(( n - k ))p" "$out/$name.all.txt" > "$out/$name.dev.txt"
  tail -n "$k" "$out/$name.all.txt" > "$out/$name.test.txt"
  rm "$out/$name.all.txt"
  echo "$name: $(( n - 2 * k )) train, $k dev, $k test"
done
