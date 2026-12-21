<p align="center"><img src="assets/icon.png" alt="SobaPad のアイコン" width="96"></p>
<h1 align="center">SobaPad</h1>
<p align="center">いつもそばに置いておける、軽くて痒い所に手が届く Windows 用テキストエディタ。</p>

<p align="center"><img src="assets/screenshot.png" alt="SobaPad の画面" width="860"></p>

Rust と Win32・Direct2D・DirectWrite で作った、WebView を使わないネイティブアプリです。アプリ自身がネットワークと通信することはありません。

## 特長

- **軽い**: 空の状態で約 23MB、100MB のファイルを開いて約 140MB のメモリで動作(開発環境での実測)
- **データを失わない**: 未保存の内容も含めたセッションの復元、クラッシュからの復旧、保存ごとの履歴(差分の表示・復元)
- **検索と編集**: 正規表現、フォルダ内検索、複数カーソル、矩形選択、行の並べ替えや複製
- **コードを読みやすく**: 色付け・折りたたみ・アウトライン・単語補完(JavaScript / TypeScript / Python / Rust / C・C++ / HTML / CSS / JSON / Markdown / XML / SQL / YAML / TOML / PowerShell / Bash)
- **Markdown の閲覧ビュー**: 表・画像・コードの色付けに対応し、編集ビューとすぐに切り替え
- **日本語の文書に強い**: UTF-8 / UTF-16 / Shift_JIS / EUC-JP などの自動判定と変換、文字化けの警告、全角空白・改行コードの可視化、全角/半角の変換
- **好みに合わせる**: 配色テーマ(JSON で自作可)、フォント、ショートカットの変更

## ダウンロード

[Releases](https://github.com/Banana-pico/soba-pad/releases) から入手してください。対応環境は Windows 10 / 11(64 ビット)です。

| ファイル | 内容 |
|---|---|
| `SobaPad_X.Y.Z_x64-setup.exe` | インストーラ。ユーザー単位で入り、管理者権限は不要 |
| `SobaPad_X.Y.Z_x64-portable.zip` | 展開して `sobapad.exe` を実行するだけで使える版 |
| `SHA256SUMS.txt` | 上の 2 つのハッシュ値 |

> [!NOTE]
> 配布物にはコード署名をしていないため、初回の実行時に Windows SmartScreen の警告が出ることがあります。気になる場合は、`Get-FileHash <ファイル>` の結果を `SHA256SUMS.txt` と見比べてください。

## データの保存先

設定・セッション・保存の履歴は `%APPDATA%\SobaPad` に置きます(ポータブル版も同じ)。アンインストールしても残るので、完全に消すときはこのフォルダを削除してください。環境変数 `SOBAPAD_DATA_DIR` で場所を変えられます。

保存の履歴には、**保存したファイルの過去の内容がそのまま入ります**。機密の文書を扱うときはご注意ください。

## ソースからビルドする

Windows と Rust(stable・MSVC)が必要です。

```powershell
git clone https://github.com/Banana-pico/soba-pad.git
cd soba-pad\crates\sobapad-win
cargo run --release
cargo test
```

配布物を作るには [NSIS](https://nsis.sourceforge.io/) を入れて、`powershell -ExecutionPolicy Bypass -File scripts\build-installer.ps1` を実行します(出力先は `installer\out\`)。

| ディレクトリ | 内容 |
|---|---|
| `crates/sobapad-win/` | アプリ本体(画面・描画・編集・Markdown の閲覧ビュー) |
| `crates/sobapad-core/` | 画面に依存しない処理(ファイル・文字コード・検索・セッション) |
| `installer/`・`scripts/` | インストーラの定義と、ビルド用のスクリプト |

## ライセンス

[GNU General Public License v3.0 以降](LICENSE)(GPL-3.0-or-later)。組み込んでいる部品のライセンスは [THIRD_PARTY_LICENSES.txt](THIRD_PARTY_LICENSES.txt)、変更点は [CHANGELOG.md](CHANGELOG.md) にあります。
