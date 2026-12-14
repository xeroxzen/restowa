#!/usr/bin/env bash
# Builds a universal (arm64 + x86_64) build/Restowa.app from the SwiftPM
# package with the Xcode Command Line Tools alone.
#
# Signing:
#   default                  ad-hoc (local use only; Gatekeeper rejects it elsewhere)
#   CODESIGN_IDENTITY="Developer ID Application: Name (TEAMID)"
#                            hardened runtime + entitlements + secure timestamp,
#                            ready for notarize.sh
set -euo pipefail

cd "$(dirname "$0")"

# Own scratch path: single-arch builds in .build write the same product path
# and would leave a one-arch binary there.
universal=(-c release --arch arm64 --arch x86_64 --scratch-path .build-universal)
swift build "${universal[@]}" --product Restowa
bin_dir="$(swift build "${universal[@]}" --show-bin-path)"
for arch in arm64 x86_64; do lipo "$bin_dir/Restowa" -verify_arch "$arch"; done

app="build/Restowa.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$bin_dir/Restowa" "$app/Contents/MacOS/Restowa"
cp Resources/Info.plist "$app/Contents/Info.plist"
plutil -lint "$app/Contents/Info.plist" >/dev/null

identity="${CODESIGN_IDENTITY:--}"
if [[ "$identity" == "-" ]]; then
    codesign --force --sign - "$app"
else
    codesign --force --sign "$identity" --options runtime --timestamp \
        --entitlements Resources/Restowa.entitlements "$app"
fi
codesign --verify --strict --verbose=1 "$app"

echo "$app"
