#!/bin/bash
# 配布物の確認（TEST_SPEC の IT-8-01〜IT-8-07）。
#
# 使い方:
#   scripts/verify-release.sh [APP のパス] [--notarized]
#   既定の APP は dist/macAlarm.app。--notarized を付けると、
#   notarization の添付（stapler）と Gatekeeper の判定（IT-8-05、IT-8-06）も確かめる。
set -uo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
APP="$ROOT/dist/macAlarm.app"
NOTARIZED=0
for a in "$@"; do
  case "$a" in
    --notarized) NOTARIZED=1 ;;
    *) APP="$a" ;;
  esac
done

SIGNER="Developer ID Application: Masashi Ichise (DGGN7U8332)"
PLIST="$APP/Contents/Info.plist"
EXE="$APP/Contents/MacOS/macAlarm"
fail=0

check() { # 名前, 条件のコマンド...
  local name="$1"; shift
  if "$@" >/dev/null 2>&1; then echo "OK   $name"; else echo "NG   $name"; fail=1; fi
}
plist_is() { [ "$(/usr/libexec/PlistBuddy -c "Print :$1" "$PLIST" 2>/dev/null)" = "$2" ]; }
has() { grep -q -- "$2" <<<"$1"; }

[ -d "$APP" ] || { echo "$APP がありません"; exit 2; }

check "IT-8-01 LSUIElement が true"            plist_is LSUIElement true
check "IT-8-02 LSMinimumSystemVersion が 13.0"  plist_is LSMinimumSystemVersion 13.0
check "IT-8-03 arm64 だけ"                      test "$(lipo -archs "$EXE")" = "arm64"
check "IT-8-04 署名の検証"                      codesign --verify --deep --strict "$APP"

info="$(codesign -dvv "$APP" 2>&1)"
check "IT-8-04 署名者"                          has "$info" "Authority=$SIGNER"
check "IT-8-04 Hardened Runtime"                has "$info" "flags=0x10000(runtime)"

ents="$(codesign -d --entitlements - "$APP" 2>&1)"
if has "$ents" "com.apple.security.app-sandbox"; then
  echo "NG   IT-8-07 App Sandbox を使わない"; fail=1
else
  echo "OK   IT-8-07 App Sandbox を使わない"
fi

if [ "$NOTARIZED" = 1 ]; then
  check "IT-8-05 notarization の添付"           xcrun stapler validate "$APP"
  spctl_out="$(spctl --assess --type execute -vv "$APP" 2>&1)"
  check "IT-8-06 Gatekeeper が accepted"        has "$spctl_out" "accepted"
  check "IT-8-06 提供元が Notarized Developer ID" has "$spctl_out" "Notarized Developer ID"
fi

exit $fail
