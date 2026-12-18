# 署名・notarization の準備手順

macAlarm を `.app` / `.dmg` として配布するために必要な、Apple Developer Program 側とこの Mac 側の準備をまとめる。

認証情報（パスワード、証明書の秘密鍵、API キー）はリポジトリに含めない。すべてキーチェーンに保存する。

## 0. 現状（2026-12-18 時点の確認結果）

| 項目 | 状態 |
|------|------|
| Xcode | 27.3 がインストール済み |
| `notarytool` / `stapler` | 利用可能 |
| コード署名用の証明書 | 作成済み。`Developer ID Application: Masashi Ichise (DGGN7U8332)`、有効期限 2028-01-17。署名テストに成功 |
| 中間証明書（Developer ID G2 CA） | 取り込み済み |
| 秘密鍵の `.p12` バックアップ | 取得済み（リポジトリの外に保管）。作業用の平文の秘密鍵は削除済み |
| notarization 用の認証情報 | 設定済み。キーチェーンのプロファイル名は `macAlarm-notary`。`notarytool history` で接続を確認済み |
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

| Xcode で「This operation can only be performed by the Account Holder」が出る | Account Holder でも、Xcode が古いチーム情報を持っていると出ることがある | Xcode を使わず、下の「Web から作る方法」で作る |
| `codesign` が `errSecInternalComponent` で失敗し、`unable to build chain to self-signed root` と出る | 中間証明書（Developer ID G2 CA）がこの Mac にない | 下の「中間証明書」の手順で取り込む |

notarization（手順 3）にも、証明書を作ったのと同じ Apple ID と Team ID を使う。

### Web から作る方法（Xcode を使わない）

1. 秘密鍵と CSR（証明書署名要求）を作る。作業用フォルダはリポジトリの外に置く。

   ```bash
   mkdir -p ~/Documents/macAlarm-signing && cd ~/Documents/macAlarm-signing
   umask 077
   openssl genrsa -out macAlarm-devid.key 2048
   openssl req -new -key macAlarm-devid.key -out macAlarm-devid.certSigningRequest \
     -subj "/CN=<氏名>/O=<氏名>/C=JP"
   ```

2. [証明書の一覧ページ](https://developer.apple.com/account/resources/certificates/list)で、Account Holder の Apple ID でサインインし、「+」を押す。
3. 「Developer ID Application」を選び（Developer ID G2 Sub-CA）、CSR をアップロードして、`.cer` をダウンロードする。
4. 秘密鍵と証明書をキーチェーンに取り込む。

   ```bash
   KC=~/Library/Keychains/login.keychain-db
   security import macAlarm-devid.key -k "$KC" -t priv -T /usr/bin/codesign
   security import developerID_application.cer -k "$KC" -T /usr/bin/codesign
   ```

5. 秘密鍵を `.p12` に書き出してバックアップしたあと、作業用フォルダの `macAlarm-devid.key` は削除する。

### 中間証明書（Developer ID G2 CA）

Xcode を使わずに作った場合は、中間証明書が入っていないことがある。Apple の公式配布元から取得して取り込む。

```bash
curl -fsSL -o DeveloperIDG2CA.cer https://www.apple.com/certificateauthority/DeveloperIDG2CA.cer
security import DeveloperIDG2CA.cer -k ~/Library/Keychains/login.keychain-db
```

取り込んだあと、`security find-identity -v -p codesigning` に `Developer ID Application` が出れば完了。

### 署名テスト

```bash
cp /bin/echo ./testbin
codesign --force --options runtime --timestamp --sign "<証明書の SHA-1 または名前>" ./testbin
codesign -dvv ./testbin   # Authority に Developer ID Application、TeamIdentifier が出る
```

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
