# アイコン

macAlarm のアイコンは、提供された紋章（`assets/icons/source/Kamon-original.png`）をベクター化して作っている。アラームを示す要素（時計やベルなど）は加えていない。

## 種類

| 種類 | ファイル | 用途 |
|------|----------|------|
| アプリアイコン | `assets/icons/AppIcon.icns` | Finder、`.dmg`、通知、ログイン項目の一覧 |
| メニューバー（停止中） | `assets/icons/menubar/menubar-stopped*.png` | タイマー停止中。薄く表示する |
| メニューバー（稼働中） | `assets/icons/menubar/menubar-running*.png` | タイマー稼働中。濃く表示する |
| メニューバー（エラー） | `assets/icons/menubar/menubar-error*.png` | エラーで停止中。右下に「!」のバッジ |

- メニューバー用は、黒一色＋透明の **テンプレート画像** である。ライト／ダークの色は macOS が自動で切り替える。
- メニューバー用の PNG は、`@2x` なしが 18 px、`@2x` が 36 px。

## 元データと生成

| ファイル | 内容 |
|----------|------|
| `assets/icons/source/Kamon-original.png` | 提供された元画像（318×318 px） |
| `assets/icons/source/emblem.svg` | 元画像を `potrace` でベクター化したもの |
| `scripts/build-icons.py` | `emblem.svg` から、すべてのアイコンを生成するスクリプト |

色は、元画像から取った次の 2 色である。

| 色 | 値 |
|----|----|
| ピンク | `#D6195A` |
| クリーム | `#F7F7EF` |

## 再生成

```bash
brew install librsvg potrace   # 初回のみ（potrace は emblem.svg を作り直すときだけ必要）
python3 scripts/build-icons.py
```

## 注意

- 18 px のメニューバーアイコンでは、細かい部分（ペンギンの輪郭線や小さな点）が潰れる。実機で見づらければ、メニューバー用だけ単純な形に作り直す。
- アプリアイコンの角丸は、Apple のグリッドに近い角丸の長方形で近似している。
