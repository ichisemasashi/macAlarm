#!/usr/bin/env python3
"""macAlarm のアイコンを assets/icons/source/emblem.svg から生成する。

出力:
  assets/icons/app-icon.svg            アプリアイコン（1024x1024）
  assets/icons/app-icon-1024.png       同 PNG
  assets/icons/AppIcon.iconset/        iconutil 用の各サイズ PNG
  assets/icons/AppIcon.icns            アプリアイコン本体
  assets/icons/menubar/*.svg           メニューバー用（テンプレート画像、黒一色＋透明）
  assets/icons/menubar/*.png           同 PNG（18px と 36px(@2x)）

必要なもの: rsvg-convert（brew install librsvg）、iconutil（macOS 標準）
"""
import re
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
ICONS = ROOT / "assets" / "icons"
SOURCE = ICONS / "source" / "emblem.svg"

PINK = "#D6195A"
CREAM = "#F7F7EF"

# emblem.svg（potrace 出力）の座標系: 1272x1272 px。紋章の外接円は直径 1021、中心は (635.5, 633.5)
EMBLEM_CENTER = (635.5, 633.5)
EMBLEM_DIAMETER = 1021.0


def load_emblem_path() -> str:
    text = SOURCE.read_text(encoding="utf-8")
    paths = re.findall(r'<path d="([^"]+)"', text, re.S)
    if len(paths) != 1:
        sys.exit(f"emblem.svg のパス数が想定外です: {len(paths)}")
    return re.sub(r"\s+", " ", paths[0]).strip()


def emblem_group(path_d: str, size: float, cx: float, cy: float, fill: str, extra: str = "") -> str:
    """紋章を、中心 (cx, cy)・直径 size で配置したグループを返す。"""
    s = size / EMBLEM_DIAMETER
    ex, ey = EMBLEM_CENTER
    return (
        f'<g transform="translate({cx} {cy}) scale({s:.6f}) translate({-ex} {-ey})" {extra}>'
        f'<g transform="translate(0 1272) scale(0.1 -0.1)">'
        f'<path d="{path_d}" fill="{fill}" fill-rule="evenodd"/>'
        f"</g></g>"
    )


def app_icon_svg(path_d: str) -> str:
    # macOS アイコングリッド: 1024 の中に 824 の本体を中央配置、角丸は約 22.4%
    body, x, r = 824, 100, 184.5
    return (
        '<svg xmlns="http://www.w3.org/2000/svg" width="1024" height="1024" viewBox="0 0 1024 1024">'
        f'<rect x="{x}" y="{x}" width="{body}" height="{body}" rx="{r}" ry="{r}" fill="{CREAM}"/>'
        + emblem_group(path_d, 640, 512, 512, PINK)
        + "</svg>"
    )


def menubar_svg(path_d: str, state: str) -> str:
    """36x36 の論理キャンバス（2x）。テンプレート画像のため黒一色＋透明。"""
    size = 36
    diameter = 32
    cx = cy = size / 2
    opacity = {"stopped": 0.45, "running": 1.0, "error": 1.0}[state]

    defs = ""
    emblem_extra = f'opacity="{opacity}"'
    wrap_open = wrap_close = ""
    badge = ""
    if state == "error":
        # 右下にバッジ。紋章側は円形に切り抜き、バッジ内の「!」は透明に抜く
        bx, by, br = 28.0, 28.0, 7.0
        defs = (
            "<defs>"
            '<mask id="cut" maskUnits="userSpaceOnUse" x="0" y="0" width="36" height="36">'
            '<rect width="36" height="36" fill="white"/>'
            f'<circle cx="{bx}" cy="{by}" r="{br + 2}" fill="black"/>'
            "</mask>"
            '<mask id="mark" maskUnits="userSpaceOnUse" x="0" y="0" width="36" height="36">'
            '<rect width="36" height="36" fill="white"/>'
            f'<rect x="{bx - 1}" y="{by - 4.2}" width="2" height="5" rx="1" fill="black"/>'
            f'<circle cx="{bx}" cy="{by + 3}" r="1.1" fill="black"/>'
            "</mask>"
            "</defs>"
        )
        # マスクは拡大・移動を含まない外側のグループに付ける（座標系を 36x36 に保つため）
        wrap_open, wrap_close = '<g mask="url(#cut)">', "</g>"
        badge = f'<circle cx="{bx}" cy="{by}" r="{br}" fill="#000" mask="url(#mark)"/>'

    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" width="{size}" height="{size}" viewBox="0 0 {size} {size}">'
        + defs
        + wrap_open
        + emblem_group(path_d, diameter, cx, cy, "#000", emblem_extra)
        + wrap_close
        + badge
        + "</svg>"
    )


def render(svg: Path, png: Path, px: int) -> None:
    subprocess.run(
        ["rsvg-convert", "-w", str(px), "-h", str(px), "-o", str(png), str(svg)],
        check=True,
    )


def main() -> None:
    for tool in ("rsvg-convert", "iconutil"):
        if shutil.which(tool) is None:
            sys.exit(f"{tool} が見つかりません")

    path_d = load_emblem_path()

    # アプリアイコン
    app_svg = ICONS / "app-icon.svg"
    app_svg.write_text(app_icon_svg(path_d), encoding="utf-8")
    render(app_svg, ICONS / "app-icon-1024.png", 1024)

    iconset = ICONS / "AppIcon.iconset"
    if iconset.exists():
        shutil.rmtree(iconset)
    iconset.mkdir(parents=True)
    for base in (16, 32, 128, 256, 512):
        render(app_svg, iconset / f"icon_{base}x{base}.png", base)
        render(app_svg, iconset / f"icon_{base}x{base}@2x.png", base * 2)
    subprocess.run(
        ["iconutil", "-c", "icns", str(iconset), "-o", str(ICONS / "AppIcon.icns")],
        check=True,
    )

    # メニューバーアイコン
    menubar = ICONS / "menubar"
    menubar.mkdir(parents=True, exist_ok=True)
    for state in ("stopped", "running", "error"):
        svg = menubar / f"menubar-{state}.svg"
        svg.write_text(menubar_svg(path_d, state), encoding="utf-8")
        render(svg, menubar / f"menubar-{state}.png", 18)
        render(svg, menubar / f"menubar-{state}@2x.png", 36)

    print("生成しました:", ICONS)


if __name__ == "__main__":
    main()
