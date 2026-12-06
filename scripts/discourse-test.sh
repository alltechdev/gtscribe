#!/usr/bin/env bash
# Starts a development Discourse in Docker, installs the theme component from
# discourse-gtscribe/, and runs crates/gtscribe-server/tests/discourse.rs
# against it in Chrome (both of the composer's editors, live against Google).
#
#   scripts/discourse-test.sh [WORK_DIR]
#
# WORK_DIR (default /tmp/discourse-test) holds the Discourse checkout and its
# database; a second run reuses them. Needs Docker, git, Chrome and cargo.
# DISCOURSE_IMAGE picks the container image (default
# discourse/discourse_dev:release); DISCOURSE_REF the Discourse branch or tag
# (default main). DISCOURSE_PLUGINS adds plugins (git URLs, space-separated);
# DISCOURSE_SETUP is Ruby run once they are in (rails runner), for example to
# switch a plugin on; DISCOURSE_PARENT_THEME names the theme the component is
# added to and made the default (default: the site's default theme). The
# proxy variables of this shell, if any, are passed into the container.
set -euo pipefail

work="${1:-/tmp/discourse-test}"
image="${DISCOURSE_IMAGE:-discourse/discourse_dev:release}"
ref="${DISCOURSE_REF:-main}"
repo="$(cd "$(dirname "$0")/.." && pwd)"
src="$work/src"
name=gtscribe_discourse
password="gtscribe-test-$(date +%s)"

step() { printf '\n== %s\n' "$*"; }
# The checkout belongs to the container's user (uid 1000), not to whoever
# runs this script.
as_root() { if [ "$(id -u)" = 0 ]; then "$@"; else sudo "$@"; fi; }
in_container() { docker exec -u discourse:discourse -w /src "$name" "$@"; }

mkdir -p "$work"
if [ ! -d "$src/.git" ]; then
  step "Discourse source ($ref)"
  git clone --quiet --depth 1 --branch "$ref" https://github.com/discourse/discourse.git "$src"
fi
for plugin in ${DISCOURSE_PLUGINS:-}; do
  dir="$src/plugins/$(basename "$plugin" .git)"
  if [ ! -d "$dir/.git" ]; then
    step "plugin $plugin"
    as_root git clone --quiet --depth 1 "$plugin" "$dir"
  fi
done
# The container's discourse user is uid 1000; the database folder is
# Postgres's own, inside the container.
as_root mkdir -p "$src/tmp" "$src/data/postgres"
as_root find "$src" -path "$src/data" -prune -o ! -user 1000 -exec chown 1000:1000 {} +

step "container ($image)"
docker rm -f "$name" >/dev/null 2>&1 || true
proxy=()
for v in HTTPS_PROXY https_proxy HTTP_PROXY http_proxy NO_PROXY no_proxy SSL_CERT_FILE NODE_EXTRA_CA_CERTS; do
  if [ -n "${!v:-}" ]; then proxy+=(-e "$v=${!v}"); fi
done
extra=()
if [ -n "${SSL_CERT_FILE:-}" ]; then extra+=(-v "$SSL_CERT_FILE:$SSL_CERT_FILE:ro"); fi
docker run -d --network host --name "$name" \
  -v "$src/data/postgres:/shared/postgres_data" -v "$src:/src" \
  -e UNICORN_BIND_ALL=true "${proxy[@]}" "${extra[@]}" \
  "$image" /sbin/boot >/dev/null
# Its services come up a few seconds after the container starts.
for _ in $(seq 120); do
  docker exec "$name" sv status postgres >/dev/null 2>&1 && break
  sleep 1
done
docker exec "$name" bash -c 'chown -R postgres:postgres /shared/postgres_data && sv restart postgres'
for i in $(seq 120); do
  docker exec -u postgres "$name" psql -Atqc 'select 1' >/dev/null 2>&1 && break
  if [ "$i" = 120 ]; then docker logs "$name" | tail -30; echo "Postgres did not start" >&2; exit 1; fi
  sleep 1
done

step "gems and packages"
in_container bundle install --quiet
in_container pnpm install --frozen-lockfile --reporter=silent

step "database"
in_container bin/rake db:create db:migrate >/dev/null

step "admin account and the component"
as_root rm -rf "$src/tmp/discourse-gtscribe"
as_root cp -r "$repo/discourse-gtscribe" "$src/tmp/discourse-gtscribe"
as_root chown -R 1000:1000 "$src/tmp/discourse-gtscribe"
if [ -n "${DISCOURSE_SETUP:-}" ]; then
  step "setup"
  in_container bin/rails runner "$DISCOURSE_SETUP"
fi
in_container env GTSCRIBE_PASSWORD="$password" DISCOURSE_PARENT_THEME="${DISCOURSE_PARENT_THEME:-}" bin/rails runner '
  u = User.find_by(username: "admin") || User.new(username: "admin", email: "admin@example.com")
  u.password = ENV["GTSCRIBE_PASSWORD"]
  u.active = true; u.approved = true; u.admin = true; u.trust_level = 4
  u.save!
  u.activate
  u.email_tokens.update_all(confirmed: true)
  Theme.where(name: "gtscribe dictation").destroy_all
  theme = RemoteTheme.import_theme_from_directory("/src/tmp/discourse-gtscribe")
  errors = theme.theme_fields.map(&:error).compact
  abort("component errors: #{errors}") if errors.any?
  wanted = ENV["DISCOURSE_PARENT_THEME"].presence
  parent =
    if wanted
      Theme.find_by(name: wanted) || abort("no theme named #{wanted}")
    else
      Theme.find_by(id: SiteSetting.default_theme_id) || Theme.where(component: false).first
    end
  parent.add_relative_theme!(:child, theme)
  parent.set_default!
  puts "component #{theme.id} in #{parent.name} (the default theme)"
'

step "Discourse server"
in_container bash -c 'nohup bin/dev > /src/tmp/gtscribe-dev.log 2>&1 &'
for i in $(seq 600); do
  if grep -q "Finished initial compilation of plugins" "$src/tmp/gtscribe-dev.log" 2>/dev/null &&
     grep -q "Initial build complete" "$src/tmp/gtscribe-dev.log" 2>/dev/null &&
     curl -fs -o /dev/null --noproxy '*' http://127.0.0.1:3000/srv/status; then
    echo "ready after ${i} s"
    break
  fi
  if [ "$i" = 600 ]; then
    tail -40 "$src/tmp/gtscribe-dev.log"
    echo "Discourse did not start" >&2
    exit 1
  fi
  sleep 1
done
docker exec "$name" bash -c 'cd /src && grep -m1 STRING lib/version.rb'

step "live: dictation in the Discourse composer"
cd "$repo"
GTSCRIBE_LIVE=1 GTSCRIBE_DISCOURSE_URL=http://127.0.0.1:3000 \
  GTSCRIBE_DISCOURSE_USER=admin GTSCRIBE_DISCOURSE_PASSWORD="$password" \
  cargo test -p gtscribe-server --test discourse -- --nocapture --test-threads=1
