#!/usr/bin/env bash
# Builds the relay as one static binary (runs on any x86-64 Linux, whatever
# its C library) and puts it on a server where it runs as a systemd service.
# The binary it replaces is kept next to it as gtscribe-server.prev; if the
# service does not come back up, that one is put back.
#   scripts/deploy-relay.sh HOST
# HOST is anything ssh and scp accept (an alias from ~/.ssh/config works).
#   GTSCRIBE_DIR      where the binary lives on HOST (/opt/gtscribe)
#   GTSCRIBE_SERVICE  the systemd unit that runs it (gtscribe-relay)
set -euo pipefail
cd "$(dirname "$0")/.."
host=${1:?usage: scripts/deploy-relay.sh HOST}
dir=${GTSCRIBE_DIR:-/opt/gtscribe}
service=${GTSCRIBE_SERVICE:-gtscribe-relay}
target=x86_64-unknown-linux-musl

rustup target add "$target" >/dev/null
cargo build --release -p gtscribe-server --target "$target"
bin=target/$target/release/gtscribe-server
"$bin" --help >/dev/null

scp -q "$bin" "$host:$dir/gtscribe-server.new"
ssh "$host" "set -e
cd '$dir'
cp gtscribe-server gtscribe-server.prev
mv gtscribe-server.new gtscribe-server
systemctl restart '$service'
sleep 3
if ! systemctl is-active --quiet '$service'; then
  echo 'the new relay did not start; putting the previous one back' >&2
  journalctl -u '$service' -n 20 --no-pager >&2
  cp gtscribe-server.prev gtscribe-server
  systemctl restart '$service'
  exit 1
fi
echo \"$service: running $(git rev-parse --short HEAD)\""
