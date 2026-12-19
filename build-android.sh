#!/usr/bin/env bash
# Build AegisMenu for arm64-v8a (aarch64-linux-android) and package .hnmod.
# Requires: rustup + Android NDK (ANDROID_NDK_HOME or NDK_HOME set),
# e.g. via Android Studio's SDK manager or `sdkmanager "ndk;27.x"`.
set -euo pipefail
cd "$(dirname "$0")"

NDK="${ANDROID_NDK_HOME:-${NDK_HOME:-}}"
API="${API:-26}"   # android-26 == Android 8.0, matches manifest min_android_api

if [ -z "$NDK" ]; then
  echo "error: set ANDROID_NDK_HOME (path to your NDK)." >&2
  echo "  e.g. export ANDROID_NDK_HOME=\$HOME/Android/Sdk/ndk/27.2.12479018" >&2
  exit 1
fi
TOOLBIN="$NDK/toolchains/llvm/prebuilt/linux-x86_64/bin"
# macOS hosts use darwin-x86_64; pick whichever exists.
[ -d "$TOOLBIN" ] || TOOLBIN="$NDK/toolchains/llvm/prebuilt/darwin-x86_64/bin"

command -v cargo >/dev/null || { echo "error: cargo not found (install via rustup)"; exit 1; }
rustup target add aarch64-linux-android

export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$TOOLBIN/aarch64-linux-android${API}-clang"
# Rust 1.74+ accepts --target directly; cargo-ndk is NOT required.
cargo build --target aarch64-linux-android --release --lib

SO="target/aarch64-linux-android/release/libaegis_menu.so"
file "$SO" || true
python3 tools/package_hnmod.py --so "$SO" --zip
echo
echo "Done: dist/aegis-menu.hnmod/ (+ .zip). Install per README.md."
