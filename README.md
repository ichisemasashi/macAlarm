# macAlarm

macOS向けアラームアプリ（Rust）。

仕様整理と実装はこのリポジトリで進めます。

- 仕様書: [docs/SPEC.md](docs/SPEC.md)
- テスト仕様書: [docs/TEST_SPEC.md](docs/TEST_SPEC.md)
- 署名・notarization の準備: [docs/SIGNING.md](docs/SIGNING.md)
- 作業報告書: [reports/](reports/)

## 開発の準備

クローンしたあとに、1 回だけ実行する。

```bash
sh scripts/setup-hooks.sh
```

exFAT などの上で macOS が作る `._*` ファイル（AppleDouble）を、コミットの前に自動で削除し、ステージされていればコミットを止める。`._*` は `.gitignore` にも入れてある。

## ビルドとテスト

```bash
cargo build --release          # 実行ファイル
cargo test                     # 通常のテスト
cargo test --features e2e --test e2e -- --ignored   # 実際のアプリを動かすシステムテスト（要: アクセシビリティ、マイク、BlackHole 2ch）
scripts/release.sh             # .app の署名、notarization、.dmg の作成と確認（docs/SIGNING.md）
```

動作環境は、Apple シリコンの macOS 13 以降。結果のまとめは [reports/2026-12-19-最終.md](reports/2026-12-19-最終.md)。
