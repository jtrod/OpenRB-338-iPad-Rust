#!/usr/bin/env bash
# Builds crates/orb-ios for the iPad (device and simulator) and packages it with its header as
# target/ios/OrbIOS.xcframework, which the Xcode project in ios/ links.
#
#   scripts/build-ios.sh          release build (the default)
#   scripts/build-ios.sh debug    debug build
set -euo pipefail

cd "$(dirname "$0")/.."
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"

profile=${1:-release}
case "$profile" in
    release) flag=--release ;;
    debug) flag= ;;
    *) echo "usage: $0 [release|debug]" >&2; exit 2 ;;
esac

targets=(aarch64-apple-ios aarch64-apple-ios-sim)
args=()
for t in "${targets[@]}"; do
    cargo build -p orb-ios $flag --target "$t"
    args+=(-library "target/$t/$profile/liborb_ios.a" -headers crates/orb-ios/include)
done

out=target/ios/OrbIOS.xcframework
rm -rf "$out"
mkdir -p target/ios
xcodebuild -create-xcframework "${args[@]}" -output "$out" >/dev/null
echo "$out"
