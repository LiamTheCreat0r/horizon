#!/bin/sh
# Builds the game into the smallest Android app that starts it (AndroidManifest.xml):
# target/android/Horizon.apk, signed with a debug key made on first use. No Gradle or Java code.
# Needs ANDROID_HOME (a platform and build-tools), ANDROID_NDK_HOME, a JDK, and Rust's rust-src component.
#   android/app/build.sh [aarch64|x86_64]
# Install it, copy a prepared resources folder over and start it with
#   adb install -r target/android/Horizon.apk
#   adb push DIR /sdcard/Android/data/dev.horizon.game/files/resources
#   adb shell am start -n dev.horizon.game/android.app.NativeActivity
# `--esa dev.horizon.ARGS a,b,c` on the last line replaces the game's arguments.
set -eu
root=$(cd "$(dirname "$0")/../.." && pwd)
cd "$root"
arch=${1:-aarch64}
case $arch in
    aarch64) abi=arm64-v8a ;;
    x86_64) abi=x86_64 ;;
    *) echo "unknown architecture: $arch" >&2; exit 2 ;;
esac
api=29 # Android 10
target=$arch-linux-android
sdk=${ANDROID_HOME:?the Android SDK folder}
tools=$(ls -d "$sdk"/build-tools/* | sort -V | tail -n 1)
platform=$(ls -d "$sdk"/platforms/android-* | sort -V | tail -n 1)
ndk=$(ls -d "${ANDROID_NDK_HOME:?the Android NDK folder}"/toolchains/llvm/prebuilt/*/bin | head -n 1)

# cargo and the cc crate read these by target name.
lower=$(echo "$target" | tr - _)
upper=$(echo "$lower" | tr '[:lower:]' '[:upper:]')
export "CC_$lower=$ndk/$target$api-clang" "CXX_$lower=$ndk/$target$api-clang++"
export "AR_$lower=$ndk/llvm-ar" "CARGO_TARGET_${upper}_LINKER=$ndk/$target$api-clang"
# Rust's own Android build takes one of the 128 pthread keys a process has for each `thread_local!`, and
# the game has more: a world stopped it with "out of TLS keys". Android 10's linker has native
# thread-locals, so the game and the standard library are built with those. Both need unstable flags.
export RUSTC_BOOTSTRAP=1
export "CARGO_TARGET_${upper}_RUSTFLAGS=-Zthreads=8 -Zhas-thread-local=yes -Ztls-model=global-dynamic"
# Cargo's own build of the standard library lacks the C runtime's atomics helpers (`__aarch64_cas8_acq_rel`),
# which the C code calls: they come from the NDK. `-z defs` fails the build, not the start, on a missing symbol.
runtime=$("$ndk/$target$api-clang" -print-libgcc-file-name)
cargo rustc --locked --profile fast -p horizon-android --target "$target" --target-dir "$root/target" \
    -Zbuild-std=std,panic_unwind -- -Clink-arg="$runtime" -Clink-arg=-Wl,-z,defs

out=$root/target/android
rm -rf "$out/stage" "$out/Horizon.apk" "$out/unsigned.apk"
if "$ndk/llvm-readelf" -d "$root/target/$target/fast/libhorizon_android.so" | grep -q STATIC_TLS; then
    echo "libhorizon_android.so has initial-exec thread-locals: Android won't load it" >&2
    exit 1
fi
mkdir -p "$out/stage/lib/$abi"
"$ndk/llvm-strip" --strip-debug -o "$out/stage/lib/$abi/libhorizon_android.so" \
    "$root/target/$target/fast/libhorizon_android.so"
"$tools/aapt2" link -o "$out/unsigned.apk" --manifest android/app/AndroidManifest.xml \
    -I "$platform/android.jar" --min-sdk-version $api --target-sdk-version 36
# Stored, not compressed: Android maps the library from the package, on 16 KiB pages.
(cd "$out/stage" && zip -q -0 -r "$out/unsigned.apk" lib)
"$tools/zipalign" -P 16 -f 4 "$out/unsigned.apk" "$out/Horizon.apk"
key=$out/debug.keystore
[ -f "$key" ] || keytool -genkeypair -keystore "$key" -storepass android -keypass android \
    -alias debug -keyalg RSA -keysize 2048 -validity 10000 -dname "CN=Android Debug" >/dev/null 2>&1
"$tools/apksigner" sign --ks "$key" --ks-pass pass:android "$out/Horizon.apk"
rm -rf "$out/stage" "$out/unsigned.apk"
echo "$out/Horizon.apk"
