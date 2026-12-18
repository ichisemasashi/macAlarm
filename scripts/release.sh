#!/bin/bash
# .app を作り、notarization を通して、.dmg にする（SPEC 8）。
#
# 使い方: scripts/release.sh
# 前提: 署名用の証明書と、notarytool の認証情報（プロファイル名 macAlarm-notary）。docs/SIGNING.md を参照。
# 出力: dist/macAlarm-<version>.dmg
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

IDENTITY="${SIGN_IDENTITY:-Developer ID Application: Masashi Ichise (DGGN7U8332)}"
PROFILE="${NOTARY_PROFILE:-macAlarm-notary}"
DIST_DIR="${DIST_DIR:-$ROOT/dist}"
APP="$DIST_DIR/macAlarm.app"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
DMG="$DIST_DIR/macAlarm-$VERSION.dmg"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

scripts/build-app.sh

echo "== .app の notarization"
ditto -c -k --keepParent "$APP" "$WORK/macAlarm.zip"
xcrun notarytool submit "$WORK/macAlarm.zip" --keychain-profile "$PROFILE" --wait
xcrun stapler staple "$APP"

echo "== .dmg の作成"
rm -f "$DMG"
mkdir "$WORK/dmg"
ditto "$APP" "$WORK/dmg/macAlarm.app"
ln -s /Applications "$WORK/dmg/Applications"
hdiutil create -volname "macAlarm" -srcfolder "$WORK/dmg" -ov -format UDZO "$DMG" >/dev/null
codesign --force --timestamp --sign "$IDENTITY" "$DMG"

echo "== .dmg の notarization"
xcrun notarytool submit "$DMG" --keychain-profile "$PROFILE" --wait
xcrun stapler staple "$DMG"

echo "== 確認"
scripts/verify-release.sh "$APP" --notarized
xcrun stapler validate "$DMG"
spctl --assess --type open --context context:primary-signature -vv "$DMG"
echo "完成: $DMG"
