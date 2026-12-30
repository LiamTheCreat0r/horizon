#!/bin/sh
# Builds the launcher for the iOS Simulator: target/ios-sim/HorizonLauncher.app. No Xcode project,
# signing or team needed. Install and start it with
#   xcrun simctl install booted target/ios-sim/HorizonLauncher.app
#   xcrun simctl launch --console-pty booted dev.horizon.launcher.sim
# It is the desktop launcher's own program: GPUI starts UIKit, so there is no Swift in it.
set -eu
root=$(cd "$(dirname "$0")/../.." && pwd)
[ -n "${DEVELOPER_DIR:-}" ] || export DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer
export IPHONEOS_DEPLOYMENT_TARGET=17.0
target=aarch64-apple-ios-sim
cd "$root/launcher"
# The game runs on the main thread, whose stack iOS makes 1 MiB unless the app asks for more.
export CARGO_TARGET_AARCH64_APPLE_IOS_SIM_RUSTFLAGS="-Clink-arg=-Wl,-stack_size,0x4000000"
cargo build --bin horizon-launcher --target "$target" --target-dir "$root/launcher/target"

app="$root/target/ios-sim/HorizonLauncher.app"
rm -rf "$app"
mkdir -p "$app"
cp "$root/ios/launcher/Info.plist" "$app/Info.plist"
cp "target/$target/debug/horizon-launcher" "$app/HorizonLauncher"
# The game to put in it, if any: HORIZON_IOS_GAME is libhorizon_ios.dylib as ios/sim/build.sh makes
# it. HORIZON_LAUNCHER_DEVELOPER_OFFLINE=1 makes a developer's app: single-player, no account.
if [ -n "${HORIZON_IOS_GAME:-}" ]; then
    "$root/ios/launcher/add-game.sh" "$app" "$HORIZON_IOS_GAME"
    codesign --force --sign - "$app/Frameworks/libhorizon_ios.dylib"
fi
codesign --force --sign - "$app"
echo "$app"
