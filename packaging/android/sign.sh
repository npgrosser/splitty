#!/usr/bin/env bash
# Signs the APK that `build.sh --unsigned` made, and writes it to <signed>.
#
#   ANDROID_KEYSTORE=<PKCS #12 file> ANDROID_KEYSTORE_PASSWORD=<password> \
#       packaging/android/sign.sh <unsigned> <signed>
#
# A step of its own, so that the key is never within reach of a build and its
# dependencies. A device updates an app only to one with the same key.
set -euo pipefail
if [[ $# -ne 2 || ! -s "${ANDROID_KEYSTORE:-}" || -z "${ANDROID_KEYSTORE_PASSWORD:-}" ]]; then
    echo "usage: ANDROID_KEYSTORE=... ANDROID_KEYSTORE_PASSWORD=... $0 <unsigned> <signed>" >&2
    exit 1
fi
export ANDROID_KEYSTORE_PASSWORD
tools="$(find "${ANDROID_HOME:-$HOME/Android/Sdk}/build-tools" -mindepth 1 -maxdepth 1 | sort -V | tail -n 1)"
"$tools/apksigner" sign --ks "$ANDROID_KEYSTORE" --ks-pass env:ANDROID_KEYSTORE_PASSWORD --out "$2" "$1"
"$tools/apksigner" verify "$2"
