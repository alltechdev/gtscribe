#!/usr/bin/env bash
# Build the JNI library for Android and lay it out as jniLibs/.
#   ANDROID_NDK_HOME=/path/to/ndk scripts/build-android.sh [out-dir]
# Output: <out-dir>/jniLibs/{arm64-v8a,armeabi-v7a,x86_64}/libgtscribe_jni.so
# Copy that folder and bindings/java/dev into an Android module's src/main.
set -euo pipefail
cd "$(dirname "$0")/.."
ndk=${ANDROID_NDK_HOME:-${ANDROID_NDK_LATEST_HOME:-}}
[ -n "$ndk" ] || { echo "set ANDROID_NDK_HOME" >&2; exit 2; }
out=${1:-target/android}
tc="$ndk/toolchains/llvm/prebuilt/linux-x86_64/bin"
api=21
build() { # rust-target abi clang-prefix
  local target=$1 abi=$2 clang=$3
  rustup target add "$target" >/dev/null
  local upper=${target//-/_}; upper=${upper^^}
  env "CC_${target//-/_}=$tc/$clang$api-clang" "AR_${target//-/_}=$tc/llvm-ar" \
      "CARGO_TARGET_${upper}_LINKER=$tc/$clang$api-clang" \
      cargo build --release -p gtscribe-jni --target "$target"
  mkdir -p "$out/jniLibs/$abi"
  cp "target/$target/release/libgtscribe_jni.so" "$out/jniLibs/$abi/"
  "$tc/llvm-strip" "$out/jniLibs/$abi/libgtscribe_jni.so"
}
build aarch64-linux-android arm64-v8a aarch64-linux-android
build armv7-linux-androideabi armeabi-v7a armv7a-linux-androideabi
build x86_64-linux-android x86_64 x86_64-linux-android
ls -la "$out"/jniLibs/*/libgtscribe_jni.so | awk '{print $5, $9}'
