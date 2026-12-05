#!/usr/bin/env bash
# The daily check that the service still answers as this client expects,
# for a scheduler of your own (cron, a systemd timer, Task Scheduler with
# Git Bash) where the GitHub workflow cannot run.
#
#   scripts/canary.sh [directory for evidence]
#
# Exit 0: as expected. 3: the service appears to have changed (the record
# on stdout says how; request and responses are kept in the directory for
# `gtscribe decode`). 4: a network problem, which says nothing about the
# service. A cron line that mails only on a change:
#
#   17 6 * * *  cd /path/to/gtscribe && scripts/canary.sh /var/tmp/gtscribe-canary >canary.out 2>&1; [ $? -eq 3 ] && cat canary.out
set -uo pipefail
cd "$(dirname "$0")/.."
evidence=${1:-canary-evidence}
bin=target/release/gtscribe
[ -x "$bin" ] || cargo build --release -p gtscribe-cli --quiet || exit 2
"$bin" canary tests/fixtures/public-jfk.pcm \
  --expect "and so my fellow Americans ask not what your country can do for you ask what you can do for your country" \
  --known docs/evidence/known-response-fields.txt --evidence "$evidence" --timeout 60
status=$?
# A network problem once is noise: try again before reporting it.
if [ $status -eq 4 ]; then
  "$bin" canary tests/fixtures/public-jfk.pcm \
    --expect "and so my fellow Americans ask not what your country can do for you ask what you can do for your country" \
    --known docs/evidence/known-response-fields.txt --evidence "$evidence" --timeout 60
  status=$?
fi
exit $status
