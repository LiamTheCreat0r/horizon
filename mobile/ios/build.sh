#!/bin/sh
# Builds the launcher for the iOS Simulator: mobile/target/ios-sim/HorizonMobile.app. No Xcode
# project, signing or team needed. Install and start it with
#   xcrun simctl install booted mobile/target/ios-sim/HorizonMobile.app
#   xcrun simctl launch booted dev.horizon.mobile
# With GAME=path/to/libhorizon_ios.dylib (built for the simulator) the app has the game in it.
set -eu
cd "$(dirname "$0")/.."
[ -n "${DEVELOPER_DIR:-}" ] || export DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer
export IPHONEOS_DEPLOYMENT_TARGET=17.0
target=aarch64-apple-ios-sim
cargo rustc --release --lib --crate-type staticlib --target "$target" --target-dir target

app=target/ios-sim/HorizonMobile.app
rm -rf "$app"
mkdir -p "$app/Frameworks"
cp ios/Info.plist "$app/Info.plist"
if [ -n "${GAME:-}" ]; then
    cp "$GAME" "$app/Frameworks/libhorizon_ios.dylib"
    codesign --force --sign - "$app/Frameworks/libhorizon_ios.dylib"
fi
# The game runs on the main thread, whose stack iOS makes 1 MiB unless the app asks for more.
xcrun --sdk iphonesimulator swiftc -parse-as-library -O -target arm64-apple-ios17.0-simulator \
    -import-objc-header ios/horizon_mobile.h ios/Host.swift \
    "target/$target/release/libhorizon_mobile.a" -o "$app/HorizonMobile" \
    -framework UIKit -framework Metal -framework QuartzCore -framework Security -lc++ \
    -Xlinker -stack_size -Xlinker 0x4000000
codesign --force --sign - "$app"
echo "mobile/$app"
