#!/bin/sh
# Puts the game (libhorizon_ios.dylib, built for the same device from this checkout) in a launcher
# app that isn't signed yet: add-game.sh APP LIBRARY. launcher/src/ios.rs reads what it writes.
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
