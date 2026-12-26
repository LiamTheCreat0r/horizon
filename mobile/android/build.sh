#!/bin/sh
# Builds the launcher's APK, signed with a debug key: mobile/target/android/horizon-mobile.apk.
# No Gradle project. Needs the Android SDK (ANDROID_HOME, with build-tools and a platform), the NDK
# (ANDROID_NDK_HOME), a JDK, and `rustup target add aarch64-linux-android`.
#   mobile/android/build.sh                          # phones and tablets
#   mobile/android/build.sh x86_64-linux-android     # an emulator on an Intel or AMD computer
# With GAME=path/to/libhorizon_android.so (built for the same target) the app has the game in it.
set -eu
cd "$(dirname "$0")/.."
target=${1:-aarch64-linux-android}
case $target in
    aarch64-linux-android) abi=arm64-v8a ;;
    x86_64-linux-android) abi=x86_64 ;;
    *) echo "unknown target $target" >&2; exit 2 ;;
esac
api=29
tools=$(ls -d "$ANDROID_HOME"/build-tools/* | sort -V | tail -1)
platform=$(ls -d "$ANDROID_HOME"/platforms/* | sort -V | tail -1)
bin=$(ls -d "$ANDROID_NDK_HOME"/toolchains/llvm/prebuilt/*/bin)

name=$(echo "$target" | tr - _)
upper=$(echo "$name" | tr '[:lower:]' '[:upper:]')
export "CC_$name=$bin/$target$api-clang" "AR_$name=$bin/llvm-ar"
export "CARGO_TARGET_${upper}_LINKER=$bin/$target$api-clang"
cargo rustc --release --lib --crate-type cdylib --target "$target" --target-dir target

out=target/android
rm -rf "$out/apk"
mkdir -p "$out/apk/lib/$abi" "$out/apk/res/drawable"
cp "target/$target/release/libhorizon_mobile.so" "$out/apk/lib/$abi/"
cp ../crates/horizon-theme/icons/horizon-64.png "$out/apk/res/drawable/icon.png"
cp android/AndroidManifest.xml "$out/AndroidManifest.xml"
if [ -n "${GAME:-}" ]; then
    cp "$GAME" "$out/apk/lib/$abi/libhorizon_android.so"
    awk '/<\/application>/ { while ((getline line < "android/game-activity.xml") > 0) print line }
        { print }' android/AndroidManifest.xml > "$out/AndroidManifest.xml"
fi
javac --release 11 -cp "$platform/android.jar" -d "$out/classes" android/GameActivity.java
"$tools/d8" --release --min-api "$api" --lib "$platform/android.jar" --output "$out/apk" \
    "$out/classes/dev/horizon/GameActivity.class"
"$tools/aapt2" compile --dir "$out/apk/res" -o "$out/res.zip"
"$tools/aapt2" link -I "$platform/android.jar" --manifest "$out/AndroidManifest.xml" \
    -o "$out/unsigned.apk" "$out/res.zip"
(cd "$out/apk" && zip -q -0 -r ../unsigned.apk lib classes.dex)
"$tools/zipalign" -f -P 16 4 "$out/unsigned.apk" "$out/horizon-mobile.apk"
key=$out/debug.keystore
[ -f "$key" ] || keytool -genkeypair -keystore "$key" -storepass android -alias debug \
    -dname CN=Debug -keyalg RSA -validity 10000 2>/dev/null
"$tools/apksigner" sign --ks "$key" --ks-pass pass:android "$out/horizon-mobile.apk"
echo "mobile/$out/horizon-mobile.apk"
