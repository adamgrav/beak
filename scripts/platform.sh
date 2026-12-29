#!/bin/sh
# Build the two CryptoKit adapters as separate object files. The app links the
# verifier, the release tool links both. No signing key is needed to build.
set -eu
cd "$(dirname "$0")/../packages/repo/platform"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export ZERO_AR_DATE=1
/usr/bin/xcrun swiftc -emit-library -static -parse-as-library -Osize \
    -target arm64-apple-macosx15.0 -module-name BeakTrust \
    Verify.swift Sign.swift -o "$work/libbeaktrust.a"
mv -f "$work/libbeaktrust.a" ./libbeaktrust.a
