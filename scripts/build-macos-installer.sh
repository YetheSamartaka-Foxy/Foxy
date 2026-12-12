#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"

cd "$REPO_ROOT"

if ! command -v cargo >/dev/null 2>&1; then
    echo "Error: cargo was not found in PATH." >&2
    exit 1
fi

if ! command -v hdiutil >/dev/null 2>&1; then
    echo "Error: hdiutil was not found in PATH. Build this installer on macOS." >&2
    exit 1
fi

APP_VERSION="$(sed -n 's/^# \([0-9.]*\)[[:space:]]*$/\1/p' CHANGELOG.md | head -n 1)"
if [ -z "$APP_VERSION" ]; then
    echo "Error: Could not read release version from CHANGELOG.md." >&2
    exit 1
fi
APP_NAME="Foxy"
OUTPUT_DIR="dist/macos"
mkdir -p "$OUTPUT_DIR"

TMPDIR="$(mktemp -d)"
trap 'rm -rf "$TMPDIR"' EXIT

DMG_ROOT="$TMPDIR/dmg-root"
APP_BUNDLE="$DMG_ROOT/$APP_NAME.app"
CONTENTS="$APP_BUNDLE/Contents"
ICONSET="$TMPDIR/Foxy.iconset"

mkdir -p "$CONTENTS/MacOS" "$CONTENTS/Resources" "$ICONSET"
for size in 16 32 128 256 512; do
    sips -z "$size" "$size" src/ui/icons/foxy_256.png --out "$ICONSET/icon_${size}x${size}.png" >/dev/null
    double_size=$((size * 2))
    sips -z "$double_size" "$double_size" src/ui/icons/foxy_256.png --out "$ICONSET/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$ICONSET" -o "$CONTENTS/Resources/Foxy.icns"

cat > "$CONTENTS/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDevelopmentRegion</key>
    <string>en</string>
    <key>CFBundleExecutable</key>
    <string>$APP_NAME</string>
    <key>CFBundleIconFile</key>
    <string>Foxy.icns</string>
    <key>CFBundleIdentifier</key>
    <string>community.foxy.Foxy</string>
    <key>CFBundleInfoDictionaryVersion</key>
    <string>6.0</string>
    <key>CFBundleName</key>
    <string>$APP_NAME</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleShortVersionString</key>
    <string>$APP_VERSION</string>
    <key>CFBundleVersion</key>
    <string>$APP_VERSION</string>
    <key>LSMinimumSystemVersion</key>
    <string>11.0</string>
    <key>LSRequiresNativeExecution</key>
    <true/>
</dict>
</plist>
EOF

ln -s /Applications "$DMG_ROOT/Applications"
for arch in arm64 x86_64; do
    target="${arch/arm64/aarch64}-apple-darwin"
    release_dir="${CARGO_TARGET_DIR:-target}/$target/release"
    asset="Foxy-${APP_VERSION}-macos-${arch}.dmg"

    echo "Building macOS release for $target..."
    cargo build --release --locked --bin Foxy --target "$target"
    cp "$release_dir/Foxy" "$CONTENTS/MacOS/$APP_NAME"
    cp "$release_dir/libsteam_api.dylib" "$CONTENTS/MacOS/"
    codesign --force --sign - "$CONTENTS/MacOS/libsteam_api.dylib"
    codesign --force --sign - "$APP_BUNDLE"
    codesign --verify --deep --strict "$APP_BUNDLE"

    hdiutil create \
        -volname "$APP_NAME $APP_VERSION" \
        -srcfolder "$DMG_ROOT" \
        -ov \
        -format UDZO \
        "$OUTPUT_DIR/$asset"
    (
        cd "$OUTPUT_DIR"
        shasum -a 256 "$asset" > "$asset.sha256"
        shasum -a 256 -c "$asset.sha256"
    )
    echo "Built installer: $OUTPUT_DIR/$asset"
done
