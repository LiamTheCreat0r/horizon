#!/bin/sh
# Puts the game (libhorizon_ios.dylib, built for the same device from this checkout) in a launcher
# app that isn't signed yet: add-game.sh APP LIBRARY. launcher/src/ios.rs reads what it writes.
# HORIZON_IOS_FACTS is the version's facts archive (horizon-prepare pack-facts), with which the app
# prepares the game on the phone; docs/prepare-without-java.md says what may be done with it.
set -eu
app=$1
root=$(cd "$(dirname "$0")/../.." && pwd)
offline=false
[ "${HORIZON_LAUNCHER_DEVELOPER_OFFLINE:-}" != 1 ] || offline=true
mkdir -p "$app/Frameworks"
cp "$2" "$app/Frameworks/libhorizon_ios.dylib"
install_name_tool -id @rpath/libhorizon_ios.dylib "$app/Frameworks/libhorizon_ios.dylib"
printf '{"revision":"%s","offline":%s}\n' "$(git -C "$root" rev-parse HEAD)" "$offline" \
    > "$app/horizon-game.json"
if [ -n "${HORIZON_IOS_FACTS:-}" ]; then
    version=$(sed -n 's/^ *"version": "\(.*\)",*$/\1/p' "$root/research-lock.json" | head -1)
    cp "$HORIZON_IOS_FACTS" "$app/horizon-facts-$version.zip"
fi
