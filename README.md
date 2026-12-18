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
