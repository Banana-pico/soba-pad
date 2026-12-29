<p align="center"><img src="assets/icon.png" alt="SobaPad のアイコン" width="96"></p>
<h1 align="center">SobaPad</h1>
<p align="center">いつもそばに置いておける、軽くて痒い所に手が届く Windows 用テキストエディタ。</p>

<p align="center"><img src="assets/screenshot.png" alt="SobaPad の画面" width="860"></p>

Rust と Win32・Direct2D・DirectWrite で作った、WebView を使わないネイティブアプリです。アプリ自身がネットワークと通信することはありません。

## 特長

- **軽い**: 空の状態で約 16MB、100MB のファイルを開いて約 130MB のメモリで動作(開発環境での実測)
- **データを失わない**: 未保存の内容も含めたセッションの復元、クラッシュからの復旧、保存ごとの履歴(差分の表示・復元)
- **検索と編集**: 正規表現、改行をまたぐ検索・置換とハイライト、選択範囲内置換、現在タブ・全タブ・フォルダ内検索と一括置換、検索履歴、複数カーソル、矩形選択、ブックマーク行(抽出・削除)、簡易キーマクロ、外部コマンドフィルター、行の並べ替えや複製
- **コードとデータを読みやすく**: 15 言語の色付け・折りたたみ・アウトライン・ミニマップ・単語補完・インデントガイド・対応括弧の強調・タブ幅/スペース切替、JSON/XML の整形・圧縮、簡易 CSV/TSV 表ビュー
- **比較・分割・ログ監視**: 画面分割(左右/上下・副ペイン直接編集・双方向同期スクロール)、2 ファイル/2 タブの差分比較(Diff)、末尾追従(tail)モード
- **Markdown の閲覧ビュー**: 表・画像・コードの色付けに対応し、編集ビューとすぐに切り替え
- **日本語の文書に強い**: UTF-8 / UTF-16 / Shift_JIS / EUC-JP などの自動判定と変換、文字化けの警告と候補開き直し、全角空白・改行コードの可視化、全角/半角の変換
- **好みに合わせる**: 配色テーマ(JSON で自作可)、フォント・ズーム、ショートカットの変更、簡易印刷

## 主なショートカット

すべての機能はコマンドパレット(`Ctrl+Shift+P`)からもあいまい検索で実行できます。キー割り当ては設定画面(`Ctrl+,`)で変更できます。

| キー | 操作 |
|---|---|
| `Ctrl+Shift+P` | コマンドパレット |
| `Ctrl+P` / `Ctrl+G` | クイックオープン(タブ・履歴) / 指定行へ移動(`行:桁` 対応) |
| `Ctrl+F` / `Ctrl+H` / `Ctrl+Shift+F` | 検索 / 置換 / フォルダ内検索・置換 |
| `Ctrl+Shift+T` | 閉じたタブを復元 |
| `Ctrl+Shift+V` | Markdown 編集ビュー ⇔ 閲覧ビュー切替 |
| `Ctrl+B` / `Ctrl+Shift+O` | サイドバー表示 / アウトライン(見出し・関数へ移動) |
| `F6` | 画面分割時の主ペイン ⇔ 副ペインのフォーカス切替 |
| `Ctrl+F2` / `F2` | ブックマーク行の切替 / 次のブックマークへ移動 |
| `Ctrl+Shift+R` / `Ctrl+Shift+E` | キーマクロの記録・停止 / 再生 |
| `Ctrl+ホイール` / `Ctrl+0` | フォントの拡大・縮小 / リセット |

## ダウンロード

[Releases](https://github.com/Banana-pico/soba-pad/releases) から入手してください。対応環境は Windows 10 / 11(64 ビット)です。

| ファイル | 内容 |
|---|---|
| `SobaPad_X.Y.Z_x64-setup.exe` | インストーラ。ユーザー単位で入り、管理者権限は不要 |
| `SobaPad_X.Y.Z_x64-portable.zip` | 展開して `sobapad.exe` を実行するだけで使える版 |
| `SHA256SUMS.txt` | 上の 2 つのハッシュ値 |

> [!NOTE]
> 配布物にはまだコード署名をしていないため、ダウンロード時や初回の実行時に Windows の警告が出ることがあります。
>
> - Edge で「一般的にダウンロードされていません」と出たら、「…」→「保存」→「保持する」を選びます
> - 「Windows によって PC が保護されました」と出たら、「詳細情報」→「実行」を選びます
>
> 実行する前に、PowerShell の `Get-FileHash <ファイル>` の結果を `SHA256SUMS.txt` と見比べると、改ざんされていないことを確かめられます。

## Code signing policy

コード署名の方針。配布物は、このリポジトリのソースから GitHub Actions(GitHub が用意する Windows の環境)だけでビルドします。手元でビルドしたファイルや、他から入手したバイナリを配布物として署名・公開することはありません。リリースごとに、署名の前に下の承認者が内容を確かめます。

- Committers and reviewers(変更を書く人・外部からの変更をレビューする人): [Banana-pico](https://github.com/Banana-pico)
- Approvers(署名を承認する人): [Banana-pico](https://github.com/Banana-pico)

### Privacy policy

This program will not transfer any information to other networked systems unless specifically requested by the user or the person installing or operating it.

このプログラムは、利用者が明示的に求めた場合(Markdown の閲覧ビューでリンクを開くなど)を除き、ネットワーク上の他のシステムへ情報を送りません。更新の確認や利用状況の送信(テレメトリ)もしません。

## データの保存先

設定・セッション・保存の履歴は `%APPDATA%\SobaPad` に置きます。アンインストールしても残るので、完全に消すときはこのフォルダを削除してください。環境変数 `SOBAPAD_DATA_DIR` で場所を変えられます。

ポータブル版などで `sobapad.exe` と同じフォルダに `portable`(空ファイルまたはフォルダ)か `data` フォルダを置くと、`%APPDATA%` を使わずそのフォルダ内にデータを保存します(真のポータブルモード)。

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
