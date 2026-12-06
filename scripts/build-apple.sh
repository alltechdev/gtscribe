#!/usr/bin/env bash
# Builds GtscribeFFI.xcframework for the Swift package in bindings/swift:
# the C library (static) for iPhone, the iPhone simulator (arm64 and x86_64)
# and macOS (arm64 and x86_64), with its header as a module. Needs a Mac with
# Xcode and rustup. Also copies the test recording into the package's tests.
#
#   scripts/build-apple.sh
set -euo pipefail
cd "$(dirname "$0")/.."

out=bindings/swift/GtscribeFFI.xcframework
targets=(aarch64-apple-ios aarch64-apple-ios-sim x86_64-apple-ios aarch64-apple-darwin x86_64-apple-darwin)
rustup target add "${targets[@]}" >/dev/null

export IPHONEOS_DEPLOYMENT_TARGET=13.0 MACOSX_DEPLOYMENT_TARGET=11.0
for t in "${targets[@]}"; do
  echo "== $t"
  cargo rustc --quiet --release -p gtscribe-ffi --target "$t" --crate-type staticlib
done

work=target/apple
rm -rf "$work" "$out"
mkdir -p "$work/headers" "$work/ios-simulator" "$work/macos"
cp crates/gtscribe-ffi/include/gtscribe.h "$work/headers/"
cat > "$work/headers/module.modulemap" <<'EOF'
module GtscribeFFI {
  header "gtscribe.h"
  export *
}
EOF
lipo -create target/aarch64-apple-ios-sim/release/libgtscribe.a target/x86_64-apple-ios/release/libgtscribe.a \
  -output "$work/ios-simulator/libgtscribe.a"
lipo -create target/aarch64-apple-darwin/release/libgtscribe.a target/x86_64-apple-darwin/release/libgtscribe.a \
  -output "$work/macos/libgtscribe.a"
xcodebuild -create-xcframework \
  -library target/aarch64-apple-ios/release/libgtscribe.a -headers "$work/headers" \
  -library "$work/ios-simulator/libgtscribe.a" -headers "$work/headers" \
  -library "$work/macos/libgtscribe.a" -headers "$work/headers" \
  -output "$out"

mkdir -p bindings/swift/Tests/GtscribeTests/Resources
cp tests/fixtures/public-jfk.pcm bindings/swift/Tests/GtscribeTests/Resources/
ls -la "$out"/*/libgtscribe.a
