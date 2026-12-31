# PdfScalpel

[English](README.md) | [简体中文](README.zh-CN.md) | **繁體中文** | [日本語](README.ja.md) | [Français](README.fr.md) | [Deutsch](README.de.md) | [Русский](README.ru.md)

以 Rust 撰寫的 **結構級 PDF 編輯器**：能在不動內容流的條件下完成的修改，就絕不解碼內容流；必須改寫內容流時，提供完整預覽與驗證，而不是盲目重寫。提供命令列工具與原生桌面圖形介面（Windows / Linux / macOS）。

Scalpel（手術刀）是字面意思：**它直接修改 PDF 物件與內容流本身，不是虛擬列印重排版**。精細的另一面是風險，因此每項寫入操作都設有防護（見[風險防護](#風險防護)）。

> 專案緣起：依 strnghrs 公開的 [PdfToy 功能說明](https://www.cnblogs.com/stronghorse/articles/14572080.html)，以 Rust 重做同類能力。PdfToy 從未開源，本專案未逆向其二進位檔。逐項對照見 [docs/parity-with-pdftoy.md](docs/parity-with-pdftoy.md)（docs 文件目前為中文）。

## 快速開始

**Windows 直接雙擊：** 從 [Releases](https://github.com/xylinkun/PdfScalpel/releases) 下載 `PdfScalpel-<版本>-win64.zip`，解壓後執行 `PdfScalpel-GUI.exe`。把 PDF 拖到這個 exe 圖示上也能開啟，並自動執行一次浮水印偵測。

也可以用 [Scoop](https://scoop.sh) 安裝（extras bucket）：

```powershell
scoop bucket add extras
scoop install extras/pdfscalpel
```

**命令列：**

```bash
PdfScalpel                      # 不帶參數 = 直接開啟圖形介面
PdfScalpel info book.pdf        # 頁數、尺寸分布、加密、中繼資料
PdfScalpel wm detect book.pdf   # 列出浮水印候選與判定理由
PdfScalpel wm remove book.pdf --id 1 -o clean.pdf
PdfScalpel --lang zh-TW info book.pdf   # 以指定語言執行任意命令
```

**從原始碼編譯：**

```bash
cargo build --release          # 預設含圖形介面
cargo build --release --no-default-features   # 只要命令列
```

Linux 編譯圖形介面需要 `pkg-config` 與 X11/GL 開發套件，見 [docs/build.md](docs/build.md)。

**選用：pdfium 動態函式庫。** 只有這些功能需要它：PDF 轉圖片、渲染層級自檢、介面中的頁面預覽、**PDF 閱讀器**與浮水印候選的圖片縮圖。查找順序為 `PDFIUM_LIBRARY_PATH` → 程式旁的 `libs/` → `./libs` → 系統目錄。倉庫自帶 Windows 版 `libs/pdfium.dll`。其餘功能在沒有它時全部正常，預覽區會給出明確提示。

## 命令一覽

| 分組 | 命令 | 作用 |
| --- | --- | --- |
| 檢視 | `info` / `check` / `check --render` / `fonts` | 基本資訊、結構自檢、渲染自檢、字型清單 |
| 頁面幾何 | `unify` / `crop` / `rotate` | 統一面積尺寸（無損）、裁切頁邊、旋轉 |
| 頁面重組 | `extract` / `split` / `merge` | 抽取頁面、拆分、合併多個檔案 |
| 圖片 | `images2pdf` / `images export` / `pdf2img` | 圖片轉 PDF、無損匯出內嵌影像、PDF 轉 PNG |
| 屬性 | `meta export` / `meta import` / `decrypt` | 屬性 TSV 往返、密碼解密另存 |
| 書籤 | `bookmarks export` / `bookmarks import` | 書籤匯出為 TSV、修改後寫回 |
| 浮水印 | `watermark` / `pagenum` / `wm detect` / `wm remove` | 加文字浮水印、加頁碼、偵測、移除浮水印 |
| 內容流 | `stream dump` / `stream replace` | 檢視頁面內容流文字、以正規表示式替換 |
| 介面 | `gui` / `PdfScalpel-GUI` | 原生 egui 視窗，支援拖放檔案 |

批次命令接受多個檔案或目錄。完整參數與範例見 [docs/commands.md](docs/commands.md)。

## 風險防護

1. **一般編輯可明確原地覆寫，破壞性操作絕不覆蓋原檔。** 未指定 `-o` 時在原名旁加後綴產生新檔；`wm remove`、`stream replace`、`bookmarks import`、`images2pdf` 與把 TSV/文字匯出成 PDF 一律拒絕同路徑，`--force` 也不能豁免。
2. **刪除類操作先分級再由你選擇。** 未選取時只列候選；「疑似 logo/頁首」預設保護，註解型浮水印預設保留，清理需明確指定 `--remove-annots`。
3. **整頁會被清空的頁面直接跳過**並在報告中列出。
4. **`--dry-run` 全流程可用**；正則替換另有 `--expect N` 斷言命中數、寫後回讀校驗，以及可選的 `--render-check` 渲染前後比對。
5. 內容流按**位元組**比對替換，不做有損 UTF-8 往返。

## 介面

九個標籤頁：**檢視**、**頁面處理**、**圖片轉 PDF**、**屬性 / 解密**、**浮水印移除**、**浮水印 · 頁碼**、**內容流**、**書籤**、**PDF 閱讀器**。

- **PDF 閱讀器**（預設開啟）：單頁 / 雙頁 / 書籍檢視；縮放 25%–300%，支援 Ctrl+滾輪；按需渲染並快取，需要 pdfium。
- **頁面處理**（合併 PdfPageStudio）：每個檔案獨立的編輯計畫、撤銷/重做/還原與縮圖快取；3×3 快速選取（首頁、末頁、首尾、前 2 頁、後 2 頁、奇數、偶數、全選、反選）與自訂範圍；真實 PDF 縮圖格（點擊 / Ctrl / Shift 選取、拖曳排序、Ctrl+滾輪調大小）；刪除所選、僅保留所選、擷取所選為新 PDF、移到開頭/末尾；預設另存 `<原名>_edited.pdf`，覆寫有二次確認與原子替換。「頁面幾何 / 合併工具…」收在標籤頂部彈窗。
- **浮水印移除**：候選表格列出編號、角色、類型、內容 / 縮圖、頁/總、分數與理由，預設全部不勾選；表頭下拉篩選（角色、類型、內容 / 縮圖）與「文字包含」關鍵字；頁面預覽以藍框（未選）/紅框（已選）標出候選；圖片型浮水印顯示真實縮圖。
- **內容流**：參數表單與「預覽命中」→「執行替換」流程，拒絕覆寫輸入。
- **書籤**：表格內直接編輯層級、標題、頁碼、摺疊，可加同級 / 子項、上下移動、校驗後另存。

介面採淺色桌面工具主題：中性淺灰底 `#F3F3F3`、白色圓角卡片、單一強調藍 `#0067C0`，字級與間距一致；依語系自動選用系統字型（拉丁 / 西里爾用 Segoe UI，中文用微軟雅黑 / 微軟正黑，日文用 Yu Gothic / Meiryo），找不到 CJK 字型時明確警告。

## 語言

介面、命令列說明、訊息與日誌支援 **English（預設）、简体中文、繁體中文、日本語、Français、Deutsch、Русский**。

- 圖形介面右上角語言選單可隨時切換，選擇會自動儲存。
- 也可臨時指定：`PdfScalpel --lang zh-TW …`、`PdfScalpel-GUI.exe --lang ja`，或環境變數 `PDFSCALPEL_LANG=ru`。
- 資料檔格式（屬性 TSV、書籤 TSV 及其表頭）**不做在地化**，維持原有中文格式以相容既有檔案。

## 授權

除另行標註的第三方元件外，本專案採用 **GNU General Public License v3.0 only（GPL-3.0-only）** 授權，詳見 [LICENSE](LICENSE)。Copyright (C) 2026 Kun Lin。

隨倉庫提供的 `libs/pdfium.dll` 為第三方元件 PDFium（BSD-3-Clause），來源與授權見 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。

## 文件

| 檔案 | 內容 |
| --- | --- |
| [docs/commands.md](docs/commands.md) | 每條命令的參數與範例 |
| [docs/design.md](docs/design.md) | 架構、模組、無損改尺寸原理、浮水印辨識演算法 |
| [docs/verification.md](docs/verification.md) | 實測資料與重現命令 |
| [docs/parity-with-pdftoy.md](docs/parity-with-pdftoy.md) | 與 PdfToy 功能的逐項對照 |
| [docs/build.md](docs/build.md) | 三平台建置、依賴與版本 |
| [docs/porting-windows.md](docs/porting-windows.md) | Windows 專屬問題與交叉編譯驗證 |

*(`docs/` 下的詳細文件目前為中文。)*
