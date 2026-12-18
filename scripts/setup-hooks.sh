#!/bin/sh
# このリポジトリの Git フックを有効にする。クローンしたあとに 1 回実行する。
set -e
cd "$(git rev-parse --show-toplevel)"
chmod +x .githooks/pre-commit
git config core.hooksPath .githooks
echo "有効にしました: core.hooksPath = $(git config core.hooksPath)"
