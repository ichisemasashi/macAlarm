#!/bin/bash
# macAlarm.app を作り、署名する。
#
# 使い方:
#   scripts/build-app.sh            Developer ID で署名する（既定）
#   SIGN_IDENTITY=- scripts/build-app.sh   署名せず、アドホック署名にする（動作確認用）
#
# 出力: $DIST_DIR/macAlarm.app（既定は dist/）
# 前提: assets/icons/AppIcon.icns がある（scripts/build-icons.py で作る）。
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

IDENTITY="${SIGN_IDENTITY:-Developer ID Application: Masashi Ichise (DGGN7U8332)}"
DIST_DIR="${DIST_DIR:-$ROOT/dist}"
APP="$DIST_DIR/macAlarm.app"
BUNDLE_ID="com.ichisemasashi.macalarm"
MIN_OS="13.0"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"

# Apple silicon だけを対象にする（SPEC 11）。
cargo build --release
# 出力先は、環境変数（CARGO_TARGET_DIR）で変わることがあるため、cargo に尋ねる。
TARGET_DIR="$(cargo metadata --format-version 1 --no-deps | python3 -c 'import sys,json;print(json.load(sys.stdin)["target_directory"])')"
BIN="$TARGET_DIR/release/macalarm"
[ "$(lipo -archs "$BIN")" = "arm64" ] || { echo "arm64 のビルドではありません" >&2; exit 1; }

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BIN" "$APP/Contents/MacOS/macAlarm"
cp assets/icons/AppIcon.icns "$APP/Contents/Resources/AppIcon.icns"

cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleDevelopmentRegion</key><string>ja</string>
	<key>CFBundleExecutable</key><string>macAlarm</string>
	<key>CFBundleIconFile</key><string>AppIcon</string>
	<key>CFBundleIdentifier</key><string>${BUNDLE_ID}</string>
	<key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
	<key>CFBundleName</key><string>macAlarm</string>
	<key>CFBundlePackageType</key><string>APPL</string>
	<key>CFBundleShortVersionString</key><string>${VERSION}</string>
	<key>CFBundleVersion</key><string>${VERSION}</string>
	<key>LSApplicationCategoryType</key><string>public.app-category.utilities</string>
	<key>LSMinimumSystemVersion</key><string>${MIN_OS}</string>
	<key>LSUIElement</key><true/>
	<key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST

# exFAT などに残る `._*` や拡張属性は、署名を壊す。
find "$APP" -name '._*' -delete
xattr -cr "$APP" 2>/dev/null || true

if [ "$IDENTITY" = "-" ]; then
  codesign --force --sign - "$APP"
else
  codesign --force --options runtime --timestamp --sign "$IDENTITY" "$APP"
fi
echo "作成しました: $APP"
