#!/bin/bash
# Builds build/native/release/run-native: the native reference driver linking
# the same opencdi-guest crate without miniBox.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/.." && pwd)"
jobs="${1:-$(nproc)}"

sh "$here/apply-patches.sh"
export CARGO_TARGET_DIR="$root/build/native"
( cd "$here/native-runner" && cargo +nightly build --release -j "$jobs" )
echo "built: $root/build/native/release/run-native"
