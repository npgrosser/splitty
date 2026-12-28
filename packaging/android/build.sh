#!/usr/bin/env bash
# Builds the Android preview as an APK, without Gradle.
#
#   packaging/android/build.sh --debug-key|--unsigned|--check [cargo arguments]
#
# --debug-key signs with a key made here on the first run, --unsigned leaves that
# to sign.sh, and --check only lints the Rust code for Android and compiles the
# Java code.
#
# GHOSTTY_VT_DIR is libghostty-vt for the target
# (scripts/bootstrap-libghostty-vt.py --target aarch64-linux-android).
# Needs the Rust target, an NDK, build-tools and a platform under ANDROID_HOME,
# and a JDK. ANDROID_ABI is arm64-v8a (default) or x86_64 for an emulator.
set -euo pipefail
cd "$(dirname "$0")/../.."
mode="${1:-}"
case "$mode" in
    --debug-key | --unsigned | --check) shift ;;
    *) echo "say what to build: --debug-key, --unsigned or --check" >&2; exit 1 ;;
esac
sdk="${ANDROID_HOME:-$HOME/Android/Sdk}"
abi="${ANDROID_ABI:-arm64-v8a}"
case "$abi" in
    arm64-v8a) arch=aarch64 ;;
    x86_64) arch=x86_64 ;;
    *) echo "unknown ANDROID_ABI $abi" >&2; exit 1 ;;
esac
: "${GHOSTTY_VT_DIR:?set it to libghostty-vt built for $arch-linux-android}"
newest() { find "$1" -mindepth 1 -maxdepth 1 | sort -V | tail -n 1; }
ndk="${ANDROID_NDK_HOME:-$(newest "$sdk/ndk")}"
tools="$(newest "$sdk/build-tools")"
platform="$(newest "$sdk/platforms")/android.jar"
bin="$ndk/toolchains/llvm/prebuilt/linux-x86_64/bin"
triple="$arch-linux-android"
under="${triple//-/_}"
upper="${under^^}"
export "CC_$under=$bin/${triple}28-clang" "CXX_$under=$bin/${triple}28-clang++" "AR_$under=$bin/llvm-ar"
export "CARGO_TARGET_${upper}_LINKER=$bin/${triple}28-clang"
# Newer devices use memory pages of 16 KB.
export "CARGO_TARGET_${upper}_RUSTFLAGS=-Clink-arg=-Wl,-z,max-page-size=16384"

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/lib/$abi" "$work/classes"
javac --release 11 -Xlint:-options -classpath "$platform" -d "$work/classes" \
    vendor/gpui_platform_android/java/dev/zed/gpui/GpuiActivity.java \
    packaging/android/java/dev/splitty/SplittyActivity.java
if [[ "$mode" == --check ]]; then
    # The backend in vendor/ stays close to its source, also in its style.
    cargo clippy --no-deps -p splitty-mobile --lib --target "$triple" "$@" -- -D warnings
    exit
fi

# 0.7.13 becomes 7013: Android installs no lower number over a higher one.
version="$(sed -n '/^\[workspace\.package\]/,/^\[/ s/^version = "\(.*\)"$/\1/p' Cargo.toml)"
IFS=. read -r major minor patch <<<"${version%%-*}"
code=$((major * 1000000 + minor * 1000 + patch))

profile=debug
for argument in "$@"; do [[ "$argument" == --release ]] && profile=release; done
cargo build -p splitty-mobile --lib --target "$triple" "$@"

target="${CARGO_TARGET_DIR:-target}"
out="$PWD/$target/android-package"
[[ "$target" == /* ]] && out="$target/android-package"
mkdir -p "$out"
"$bin/llvm-strip" --strip-debug -o "$work/lib/$abi/libsplitty_mobile.so" "$target/$triple/$profile/libsplitty_mobile.so"
mapfile -t classes < <(find "$work/classes" -name '*.class')
"$tools/d8" --min-api 28 --lib "$platform" --output "$work" "${classes[@]}"
"$tools/aapt2" link -o "$work/base.apk" --manifest packaging/android/AndroidManifest.xml -I "$platform" \
    --version-code "$code" --version-name "$version"
(cd "$work" && python3 - base.apk "$abi" <<'PY'
import sys, zipfile
with zipfile.ZipFile(sys.argv[1], "a") as apk:
    apk.write("classes.dex", compress_type=zipfile.ZIP_DEFLATED)
    apk.write(f"lib/{sys.argv[2]}/libsplitty_mobile.so", compress_type=zipfile.ZIP_STORED)
PY
)
"$tools/zipalign" -f -P 16 4 "$work/base.apk" "$work/aligned.apk"
if [[ "$mode" == --unsigned ]]; then
    apk="$out/splitty-preview-$abi-unsigned.apk"
    cp "$work/aligned.apk" "$apk"
else
    apk="$out/splitty-preview-$abi.apk"
    key="$out/debug.keystore"
    [[ -f "$key" ]] || keytool -genkeypair -keystore "$key" \
        -storepass android -keypass android -alias androiddebugkey -keyalg RSA -keysize 2048 \
        -validity 10000 -dname "CN=Android Debug,O=Android,C=US" >/dev/null 2>&1
    ANDROID_KEYSTORE="$key" ANDROID_KEYSTORE_PASSWORD=android \
        packaging/android/sign.sh "$work/aligned.apk" "$apk"
fi
echo "$apk"
