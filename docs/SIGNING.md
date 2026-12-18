# 署名・notarization の準備手順

macAlarm を `.app` / `.dmg` として配布するために必要な、Apple Developer Program 側とこの Mac 側の準備をまとめる。

認証情報（パスワード、証明書の秘密鍵、API キー）はリポジトリに含めない。すべてキーチェーンに保存する。

## 0. 現状（2026-12-18 時点の確認結果）

| 項目 | 状態 |
|------|------|
| Xcode | 27.3 がインストール済み |
| `notarytool` / `stapler` | 利用可能 |
| コード署名用の証明書 | なし（`security find-identity -v -p codesigning` が 0 件） |
| notarization 用の認証情報 | 未確認 |
| Rust | Homebrew 版 1.99.1。`rustup` はなし（Universal ビルドをする場合は必要） |

次の 1〜4 を順に行う。

## 1. メンバーシップと Team ID を確認する

1. [Apple Developer のアカウントページ](https://developer.apple.com/account) にサインインする。
2. 「メンバーシップの詳細」で、次を確認する。
   - メンバーシップが有効で、期限が切れていないこと
   - **Team ID**（10 桁の英数字）。以降の手順で使う
   - 自分の役割。Developer ID 証明書を作れるのは **Account Holder** のみ（個人加入なら本人が Account Holder）

## 2. Developer ID Application 証明書を作る

`.app` と `.dmg` の署名には **Developer ID Application** 証明書を使う。`.pkg` で配布しないため、Developer ID Installer 証明書は不要。

Xcode から作るのがいちばん簡単。

1. Xcode を開き、「Xcode」→「設定…」→「アカウント」を開く。
2. Apple ID が未登録なら「+」から追加してサインインする。
3. 該当するチームを選び、「証明書を管理…」を開く。
4. 左下の「+」から「Developer ID Application」を選ぶ。
5. 作成後、ターミナルで確認する。

```bash
security find-identity -v -p codesigning
```

次のような行が出れば完了。

```text
1) XXXXXXXX... "Developer ID Application: 氏名 (TEAMID)"
```

### うまくいかないとき

| 症状 | 原因 | 対処 |
|------|------|------|
| 「+」の一覧に「Apple Development」しか出ない | 選んでいるチームが無料の Personal Team。または有料メンバーシップが別の Apple ID に紐づいている | 有料メンバーシップの Apple ID を Xcode に追加し、そのチームを選んでから「証明書を管理…」を開く |
| 「Unable to process request - PLA Update available」 | Program License Agreement（PLA）が更新され、未同意 | Account Holder が [Apple Developer のアカウントページ](https://developer.apple.com/account) で新しい契約に同意してから、再度作る |
| Developer ID Application が選べない（灰色） | Account Holder ではない | Account Holder に作ってもらう |

notarization（手順 3）にも、証明書を作ったのと同じ Apple ID と Team ID を使う。

### 証明書のバックアップ

秘密鍵はこの Mac のキーチェーンにしかない。紛失すると作り直しになるため、キーチェーンアクセスで証明書を秘密鍵ごと `.p12` に書き出し、パスワードを付けてリポジトリ外の安全な場所に保管する。

## 3. notarization 用の認証情報を保存する

App 用パスワードを使う方法で準備する。

1. [Apple アカウント](https://account.apple.com) にサインインし、「サインインとセキュリティ」→「App 用パスワード」で新しく作る（名前の例: `macAlarm notarytool`）。
2. ターミナルで次を実行し、キーチェーンに保存する。パスワードは対話形式で入力を求められる。

```bash
xcrun notarytool store-credentials "macAlarm-notary" \
  --apple-id "<Apple ID のメールアドレス>" \
  --team-id "<Team ID>"
```

3. 保存できたか確認する。

```bash
xcrun notarytool history --keychain-profile "macAlarm-notary"
```

エラーにならず、履歴（初回は空）が表示されれば完了。

以降のビルドでは、プロファイル名 `macAlarm-notary` だけを使う。Apple ID やパスワードはスクリプトに書かない。

## 4. 準備完了の確認

次の 2 つが通れば、署名と notarization を行える。

```bash
security find-identity -v -p codesigning | grep "Developer ID Application"
xcrun notarytool history --keychain-profile "macAlarm-notary"
```

## 5. 配布時の流れ（実装段階で自動化する）

実装が進んだら、次の流れをスクリプトにまとめる。

1. `.app` をビルドする（`Info.plist` に `LSUIElement` を設定）。
2. Hardened Runtime を有効にし、タイムスタンプ付きで署名する。

   ```bash
   codesign --force --options runtime --timestamp \
     --sign "Developer ID Application: 氏名 (TEAMID)" macAlarm.app
   ```

3. `.dmg` を作り、同じ証明書で署名する。
4. notarization に提出し、完了まで待つ。

   ```bash
   xcrun notarytool submit macAlarm.dmg --keychain-profile "macAlarm-notary" --wait
   ```

5. 結果を添付する。

   ```bash
   xcrun stapler staple macAlarm.dmg
   ```

6. Gatekeeper で確認する。

   ```bash
   spctl --assess --type open --context context:primary-signature -vvv macAlarm.dmg
   ```

notarization が失敗した場合は、`xcrun notarytool log <提出ID> --keychain-profile "macAlarm-notary"` で原因を確認する。
