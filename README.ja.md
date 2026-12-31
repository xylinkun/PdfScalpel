# PdfScalpel

[English](README.md) | [简体中文](README.zh-CN.md) | [繁體中文](README.zh-TW.md) | **日本語** | [Français](README.fr.md) | [Deutsch](README.de.md) | [Русский](README.ru.md)

Rust で書かれた**構造レベルの PDF エディター**です。コンテンツストリームを触らずに済む編集は決してデコードせず、書き換えが必要な場合は盲目的な上書きではなく、プレビューと検証を提供します。Windows / Linux / macOS 向けのコマンドラインツールとネイティブ GUI を同梱しています。

「Scalpel（メス）」は文字どおり、**PDF のオブジェクトとコンテンツストリームそのものを編集する**という意味です。精密さの裏返しとしてリスクがあるため、すべての書き込み操作にガードがあります（[安全ガード](#安全ガード)）。

> 背景：strnghrs 氏が公開した [PdfToy の機能説明](https://www.cnblogs.com/stronghorse/articles/14572080.html) と同種の機能を Rust で再実装したものです。PdfToy は未公開であり、本プロジェクトはそのバイナリをリバースエンジニアリングしていません。項目ごとの対比は [docs/parity-with-pdftoy.md](docs/parity-with-pdftoy.md) を参照（docs は現在中国語）。

## クイックスタート

**Windows でダブルクリック：** [Releases](https://github.com/xylinkun/PdfScalpel/releases) から `PdfScalpel-<バージョン>-win64.zip` をダウンロードし、展開して `PdfScalpel-GUI.exe` を実行します。PDF をこの exe アイコンにドロップしても開けます（透かし検出も 1 回実行）。

[Scoop](https://scoop.sh)（extras バケット）でもインストールできます：

```powershell
scoop bucket add extras
scoop install extras/pdfscalpel
```

**コマンドライン：**

```bash
PdfScalpel                      # 引数なし = GUI を開く
PdfScalpel info book.pdf        # ページ数・サイズ分布・暗号化・メタデータ
PdfScalpel wm detect book.pdf   # 透かし候補と判定理由を一覧
PdfScalpel wm remove book.pdf --id 1 -o clean.pdf
PdfScalpel --lang ja info book.pdf   # 任意のコマンドを指定言語で実行
```

**ソースからビルド：**

```bash
cargo build --release          # 既定で GUI を含む
cargo build --release --no-default-features   # CLI のみ
```

Linux で GUI をビルドするには `pkg-config` と X11/GL 開発パッケージが必要です（[docs/build.md](docs/build.md)）。

**任意：pdfium ライブラリ。** 必要なのは PDF→画像、描画チェック、GUI のページプレビュー、**PDF ビューアー**、透かし候補の画像サムネイルのみです。探索順は `PDFIUM_LIBRARY_PATH` → 実行ファイル横の `libs/` → `./libs` → システムディレクトリ。リポジトリには Windows 版 `libs/pdfium.dll` を同梱しています。それ以外の機能は pdfium なしでも動作し、プレビュー領域に明確なメッセージが表示されます。

## コマンド一覧

| グループ | コマンド | 用途 |
| --- | --- | --- |
| 確認 | `info` / `check` / `check --render` / `fonts` | 基本情報、構造チェック、描画チェック、フォント一覧 |
| ページ幾何 | `unify` / `crop` / `rotate` | サイズ統一（可逆）、mm 単位の余白トリミング、回転 |
| ページ再構成 | `extract` / `split` / `merge` | ページ抽出、分割、複数ファイル結合 |
| 画像 | `images2pdf` / `images export` / `pdf2img` | 画像→PDF、埋め込み画像の可逆抽出、PDF→PNG |
| プロパティ | `meta export` / `meta import` / `decrypt` | プロパティ TSV の往復、パスワード復号して保存 |
| しおり | `bookmarks export` / `bookmarks import` | しおりの TSV 書き出し・書き戻し |
| 透かし | `watermark` / `pagenum` / `wm detect` / `wm remove` | テキスト透かし・ページ番号の追加、検出、削除 |
| コンテンツストリーム | `stream dump` / `stream replace` | ページの描画命令を表示、正規表現で置換 |
| GUI | `gui` / `PdfScalpel-GUI` | ネイティブ egui ウィンドウ、ファイルのドロップ対応 |

一括処理コマンドは複数ファイルやフォルダーを受け付けます。詳細は [docs/commands.md](docs/commands.md)（中国語）。

## 安全ガード

1. **通常の編集は明示的な上書きのみ、破壊的操作は元ファイルを上書きしない。** `-o` なしでは元ファイルの隣に接尾辞付きで新規保存。`wm remove`、`stream replace`、`bookmarks import`、`images2pdf`、TSV/テキストの PDF への書き出しは同一パスを拒否し、`--force` でも回避できません。
2. **削除は分類してから選択。** 無指定では候補を列挙するだけ。「ロゴ/ヘッダーの疑い」は既定で保護、注釈の透かしは既定で保持（一括削除は `--remove-annots` が必要）。
3. **空になるページは実行せず**、スキップして報告。
4. **`--dry-run` が全コマンドで利用可能**。正規表現置換には `--expect N` による一致数検証、書き込み後の再解析、任意で `--render-check` の前後描画比較があります。
5. コンテンツストリームは**バイト単位**で照合し、損失のある UTF-8 往復は行いません。

## インターフェース

9 つのタブ：**確認**、**ページ編集**、**画像から PDF**、**プロパティ / 復号**、**透かし削除**、**透かし · ページ番号**、**コンテンツストリーム**、**しおり**、**PDF ビューアー**。

- **PDF ビューアー**（既定で表示）：単ページ / 見開き / 書籍表示、25%–300% ズーム、Ctrl+ホイールでの拡大縮小、オンデマンド描画とキャッシュ。pdfium が必要です。
- **ページ編集**（PdfPageStudio 統合）：ファイルごとの編集プラン、元に戻す/やり直し/リセット、サムネイルキャッシュ。3×3 のクイック選択（先頭、末尾、両端、先頭 2、末尾 2、奇数、偶数、すべて選択、選択反転）とカスタム範囲（`1-3,5,8-`、`-1`、`-2--1`）。実 PDF サムネイルのグリッド（クリック / Ctrl / Shift 選択、ドラッグで並べ替え、Ctrl+ホイールでサイズ 96–240pt）。選択を削除（最低 1 ページ残す）、選択のみ残す、選択を新しい PDF として抽出、先頭/末尾へ移動、操作履歴。既定の保存先は `<元の名前>_edited.pdf`、上書きは確認後に一時ファイル経由で原子的に置換。「ページサイズ / 結合ツール…」ダイアログに統合・トリミング・回転・一括分割・結合を収録。
- **透かし削除**：候補表（番号、役割、種類、内容 / サムネイル、ページ/合計、スコア、理由）。既定では未選択。列ヘッダーから役割・種類・内容で絞り込み、「テキストを含む」検索に対応。ページプレビューに青枠（未選択）/赤枠（削除予定）を描画。画像候補はサムネイルを表示します。
- **コンテンツストリーム**：ページ範囲・想定一致数・正規表現・置換文字列・出力先。「一致をプレビュー」→「置換を実行」の順で、入力ファイルの上書きを拒否します。
- **しおり**：表内で階層・タイトル・ページ・折りたたみを直接編集し、検証して新しい PDF に保存。

UI は明るいデスクトップツール調：中立の明るいグレー `#F3F3F3`、白い角丸カード、控えめなアクセントブルー `#0067C0`。言語ごとにシステムフォントを選択します（ラテン/キリルは Segoe UI、中国語は Microsoft YaHei / JhengHei、日本語は Yu Gothic / Meiryo、その他は Noto CJK / PingFang）。CJK フォントが見つからない場合はログに警告します。

## 言語

UI、CLI ヘルプ、メッセージ、ログは **English（既定）、简体中文、繁體中文、日本語、Français、Deutsch、Русский** の 7 言語に対応しています。

- GUI 右上の言語メニューでいつでも切り替え可能（選択は保存されます）。
- 一時指定：`PdfScalpel --lang zh-CN …`、`PdfScalpel-GUI.exe --lang ja`、環境変数 `PDFSCALPEL_LANG=ru`。
- `--help` と通常の CLI 出力も同じ言語設定に従います。
- データファイル形式（プロパティ TSV、しおり TSV とそのヘッダー）は**ローカライズしません**（互換性のため従来の中国語形式を維持）。

## ライセンス

別途明記された第三者コンポーネントを除き、**GNU General Public License v3.0 only（GPL-3.0-only）** の下で公開されています。[LICENSE](LICENSE) を参照。Copyright (C) 2026 Kun Lin。

同梱の `libs/pdfium.dll` は第三者コンポーネント PDFium（BSD-3-Clause）です。出典とライセンスは [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) を参照。

## ドキュメント

| ファイル | 内容 |
| --- | --- |
| [docs/commands.md](docs/commands.md) | 全コマンドのオプションと例 |
| [docs/design.md](docs/design.md) | アーキテクチャ、モジュール、可逆リサイズ、透かし検出 |
| [docs/verification.md](docs/verification.md) | 実測データと再現コマンド |
| [docs/parity-with-pdftoy.md](docs/parity-with-pdftoy.md) | PdfToy との機能対比 |
| [docs/build.md](docs/build.md) | 3 プラットフォームでのビルドと依存関係 |
| [docs/porting-windows.md](docs/porting-windows.md) | Windows 固有の注意点とクロスコンパイル検証 |

*(`docs/` の詳細ドキュメントは現在中国語で書かれています。)*
