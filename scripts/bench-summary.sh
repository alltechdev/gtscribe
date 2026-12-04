#!/usr/bin/env bash
# Summarize a `gtscribe bench` results file: sessions, failures by class,
# sessions that needed a retry and why, and time to first partial.
# usage: bench-summary.sh <results.jsonl> [label]
set -euo pipefail
f=$1; label=${2:-$1}
jq -rs --arg label "$label" '
  def pct(p): (sort | if length == 0 then null else .[((length - 1) * p | floor)] end);
  (map(select(.first_partial_s != null) | .first_partial_s)) as $fp
  | "\($label): \(length) sessions, \(map(select(.error)) | length) failed, \(map(select((.attempts // 1) > 1)) | length) needed a retry"
  + "\n  failures by class: \(map(select(.error) | .class // "?") | group_by(.) | map("\(.[0]) \(length)") | join(", ") | if . == "" then "none" else . end)"
  + "\n  retried after: \(map(.retried_after // [] | .[] | split(":")[0]) | group_by(.) | map("\(.[0]) \(length)") | join(", ") | if . == "" then "nothing" else . end)"
  + "\n  first partial: median \($fp | pct(0.5)) s, 90th percentile \($fp | pct(0.9)) s, max \($fp | pct(1)) s"
' "$f"
