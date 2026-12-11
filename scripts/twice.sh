#!/usr/bin/env bash
# Runs a live check, and once more if it fails: one network blip on a CI
# runner is not a broken build, a failure twice in a row is.
#   in a workflow step:  shell: bash scripts/twice.sh {0}
#   by hand:             scripts/twice.sh check.sh
set -uo pipefail
status=0
for try in 1 2; do
  bash -eo pipefail "$1" && exit 0
  status=$?
  if [ "$try" = 1 ]; then
    echo "::warning::live check failed (exit $status); trying it once more"
  fi
done
exit "$status"
