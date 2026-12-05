#!/usr/bin/env bash
# Score a punctuation model file every way there is: the category set, the
# held-out text of each source, and (when a file of live pause data is
# given) with pauses.
#
#   scripts/eval-punctuation.sh <model.bin | builtin> <corpus dir> [pause clips.tsv]
#
# The corpus directory holds <source>.test.txt files as written by
# scripts/prepare-text-corpus.sh; pause clips come from
# `gtscribe-tools pause-clips`.
set -euo pipefail
cd "$(dirname "$0")/.."
model=$1; corpus=$2; clips=${3:-}
arg=(); [ "$model" = builtin ] || arg=("$model")
echo "== category set"
cargo run -q --release -p gtscribe-punct --example eval -- tests/fixtures/punctuation-cases.tsv "${arg[@]}" | tail -n 25
echo "== held-out text"
cargo run -q --release -p gtscribe-punct --example eval -- "$corpus"/{sgd,taskmaster,topical,commonvoice,gutenberg}.test.txt "${arg[@]}"
if [ -n "$clips" ]; then
  echo "== with pauses ($clips)"
  if [ "$model" = builtin ]; then
    cargo run -q --release -p gtscribe-punct --example pauses -- "$clips"
  else
    cargo run -q --release -p gtscribe-punct --example pauses -- "$clips" --model "$model"
  fi
fi
