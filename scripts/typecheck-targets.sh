#!/usr/bin/env bash
# Type-check the whole workspace, tests included, for other platforms on a
# machine that has no C compiler for them: `cargo check` links nothing, so
# a stand-in that writes empty object files is enough for the one
# dependency with C code. This finds code that does not compile there; it
# does not run anything. Targets: the arguments, or every installed Rust
# target other than the host.
set -euo pipefail
cd "$(dirname "$0")/.."
host=$(rustc -vV | sed -n 's/^host: //p')
if [ $# -gt 0 ]; then targets=("$@"); else mapfile -t targets < <(rustup target list --installed | grep -v "^$host$"); fi
standin=$(mktemp -d)/cc
cat > "$standin" <<'CC'
#!/usr/bin/env bash
out=""
while [ $# -gt 0 ]; do
  case "$1" in
    -o) out="$2"; shift ;;
    -o*) out="${1#-o}" ;;
    --version|-v|-dumpversion|-dumpmachine) echo "clang version 18.0.0"; exit 0 ;;
    -E) exit 1 ;;
  esac
  shift
done
[ -n "$out" ] && : > "$out"
exit 0
CC
chmod +x "$standin"
failed=0
for target in "${targets[@]}"; do
  name=${target//-/_}
  if env "CC_$name=$standin" "AR_$name=ar" CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-target}/typecheck" \
      cargo check -q --workspace --all-targets --target "$target"; then
    echo "$target: compiles"
  else
    echo "$target: FAILED"; failed=1
  fi
done
exit $failed
