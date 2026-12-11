#!/usr/bin/env bash
# Everything that can be verified on a Linux machine. Run before each push.
#   scripts/ci-local.sh          offline only
#   scripts/ci-local.sh --live   also the live checks (sends the public JFK
#                                fixture to Google)
set -euo pipefail
cd "$(dirname "$0")/.."
live=${1:-}
step() { printf '\n== %s\n' "$*"; }

step "offline tests (debug)"
cargo test --workspace --quiet

if cargo clippy --version >/dev/null 2>&1; then
  step "lints"
  # A newer toolchain than the one this was written with brings new lints:
  # on CI they are reported, not fatal.
  if ! cargo clippy --workspace --all-targets --quiet -- -D warnings -A deprecated; then
    [ -n "${CI:-}" ] || exit 1
    echo "::warning::clippy reports lints with this toolchain ($(rustc --version))"
  fi
fi

# Does it still compile for the other platforms? Only where their Rust
# targets are installed, and only on the development machine: CI builds
# and runs them for real.
if [ -z "${CI:-}" ] && [ "$(rustup target list --installed 2>/dev/null | wc -l)" -gt 1 ]; then
  step "other platforms compile (type-check only)"
  scripts/typecheck-targets.sh
fi

step "release build"
cargo build --release --workspace --quiet

step "CLI offline"
out=$(target/release/gtscribe decode tests/fixtures/public-jfk-response.bin 2>/dev/null)
grep -q 'ask what you can do for your country' <<<"$out"
tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
target/release/gtscribe build-request tests/fixtures/public-jfk.pcm "$tmp/req.bin"
[ "$(stat -c %s "$tmp/req.bin")" = 353897 ]

step "C header compiles as C and C++"
gcc -std=c99 -Wall -Wextra -Werror -pedantic -fsyntax-only -x c crates/gtscribe-ffi/include/gtscribe.h
g++ -Wall -Wextra -Werror -fsyntax-only -x c++ crates/gtscribe-ffi/include/gtscribe.h

step "C test builds (shared and static)"
gcc -O2 -Wall -Wextra -Werror -Icrates/gtscribe-ffi/include bindings/c/live_test.c \
  -Ltarget/release -lgtscribe -Wl,-rpath,"$PWD/target/release" -o "$tmp/c_live"
gcc -O2 -Icrates/gtscribe-ffi/include bindings/c/live_test.c target/release/libgtscribe.a \
  -lpthread -ldl -lm -o "$tmp/c_live_static"

if command -v javac >/dev/null 2>&1; then
  step "Java binding and its test compile"
  mkdir -p "$tmp/java"
  javac -d "$tmp/java" bindings/java/dev/alltech/gtscribe/*.java bindings/java/LiveTest.java
fi

if command -v dotnet >/dev/null 2>&1; then
  step ".NET binding and its test compile"
  DOTNET_CLI_TELEMETRY_OPTOUT=1 DOTNET_NOLOGO=1 dotnet build -c Release -v quiet \
    -o "$tmp/dotnet" bindings/dotnet/LiveTest >/dev/null
fi

# A live check runs once more if it fails: one network blip is not a broken
# build, a failure twice in a row is.
again() {
  "$@" && return 0
  echo "::warning::live check failed: $*; trying it once more"
  "$@"
}

if [ "$live" = "--live" ]; then
  step "live: core"
  GTSCRIBE_LIVE=1 again cargo test -p gtscribe-core --test live --quiet -- --test-threads=1 --nocapture
  step "live: relay"
  GTSCRIBE_LIVE=1 again cargo test -p gtscribe-server --test relay --quiet -- --test-threads=1
  step "live: browser (real Chrome, skipped where there is none)"
  GTSCRIBE_LIVE=1 again cargo test -p gtscribe-server --test browser --quiet -- --test-threads=1
  step "live: Discourse (skipped without GTSCRIBE_DISCOURSE_URL)"
  GTSCRIBE_LIVE=1 again cargo test -p gtscribe-server --test discourse --quiet -- --test-threads=1
  step "live: CLI"
  again bash -c "target/release/gtscribe transcribe tests/fixtures/public-jfk.pcm --no-partials | grep -q 'for your country'"
  again bash -c "target/release/gtscribe transcribe - --no-partials < tests/fixtures/public-jfk.pcm | grep -q 'for your country'"
  step "live: C (shared, static)"
  again "$tmp/c_live" tests/fixtures/public-jfk.pcm models/punct-es.bin   # every check, as evidence in the log
  again "$tmp/c_live_static" tests/fixtures/public-jfk.pcm
  if [ -d "$tmp/java" ]; then
    step "live: Java (-Xcheck:jni)"
    again java -Xcheck:jni -Djava.library.path=target/release -cp "$tmp/java" \
      LiveTest tests/fixtures/public-jfk.pcm models/punct-es.bin
  fi
  if [ -d "$tmp/dotnet" ]; then
    step "live: .NET"
    LD_LIBRARY_PATH=target/release DOTNET_CLI_TELEMETRY_OPTOUT=1 \
      again dotnet "$tmp/dotnet/LiveTest.dll" tests/fixtures/public-jfk.pcm models/punct-es.bin
  fi
fi
printf '\nALL CHECKS PASSED\n'
