# PdfScalpel

**English** | [简体中文](README.zh-CN.md) | [繁體中文](README.zh-TW.md) | [日本語](README.ja.md) | [Français](README.fr.md) | [Deutsch](README.de.md) | [Русский](README.ru.md)

A **structure-level PDF editor** written in Rust: edits that can be done without touching content streams never decode them, and when a content stream must be changed you get a full preview and verification instead of blind rewriting. Ships as a command-line tool plus a native desktop GUI on Windows, Linux and macOS.

"Scalpel" is meant literally: **it edits PDF objects and content streams themselves, not a virtual-print re-layout**. Precision comes with risk, so every write operation is guarded (see [Safety guards](#safety-guards)).

> Background: a Rust reimplementation of the feature set described in strnghrs' [PdfToy notes](https://www.cnblogs.com/stronghorse/articles/14572080.html). PdfToy was never open-sourced; this project does not reverse-engineer its binaries. See [docs/parity-with-pdftoy.md](docs/parity-with-pdftoy.md) for the feature-by-feature comparison (docs are currently in Chinese).

## Quick start

**Windows, double-click:** download `PdfScalpel-<version>-win64.zip` from [Releases](https://github.com/xylinkun/PdfScalpel/releases), extract it, and run `PdfScalpel-GUI.exe`. Dropping a PDF onto that exe also works and runs one watermark detection pass.

Or install with [Scoop](https://scoop.sh) (extras bucket):

```powershell
scoop bucket add extras
scoop install extras/pdfscalpel
```

**Command line:**

```bash
PdfScalpel                      # no arguments = open the GUI
PdfScalpel info book.pdf        # pages, size distribution, encryption, metadata
PdfScalpel wm detect book.pdf   # list watermark candidates with role and reasons
PdfScalpel wm remove book.pdf --id 1 -o clean.pdf
PdfScalpel --lang ja info book.pdf   # any command in another language
```

**Build from source:**

```bash
cargo build --release          # includes the GUI by default
cargo build --release --no-default-features   # CLI only, far fewer dependencies
```

Building the GUI on Linux needs `pkg-config` and X11/GL development packages; see [docs/build.md](docs/build.md).

**Optional: the pdfium library.** Only these features need it: PDF → image, render-level checks, page preview and **PDF Reader** in the GUI, and image thumbnails for watermark candidates (thumbnails support DCT / 8-bit Flate only; other formats show "No thumbnail"). Lookup order: `PDFIUM_LIBRARY_PATH` → `libs/` next to the executable → `./libs` → system directories. The repository bundles the Windows `libs/pdfium.dll` (from the installed pypdfium2, version 151.0.7891). On other platforms `pip download pypdfium2` and take the library from `pypdfium2_raw/` inside the wheel. Everything else works without it, and preview areas show a clear message.

## Commands

| Group | Commands | Purpose |
| --- | --- | --- |
| Inspect | `info` / `check` / `check --render` / `fonts` | Basic info, structural check, render-level check, font list (embedded or not, first page) |
| Page geometry | `unify` / `crop` / `rotate` | Unify page size (lossless), crop margins in millimetres, rotate |
| Page assembly | `extract` / `split` / `merge` | Extract pages, split by count or ranges, merge multiple files |
| Images | `images2pdf` / `images export` / `pdf2img` | Images → PDF, lossless extraction of embedded images, render PDF pages to PNG |
| Properties | `meta export` / `meta import` / `decrypt` | Round-trip properties as TSV, decrypt to a new file with a password |
| Bookmarks | `bookmarks export` / `bookmarks import` | Export bookmarks as TSV, write edited TSV back (supports batch) |
| Watermark | `watermark` / `pagenum` / `wm detect` / `wm remove` | Add text watermark, add page numbers, detect candidates, remove watermarks |
| Content stream | `stream dump` / `stream replace` | Dump page content stream text, regex-replace content streams |
| GUI | `gui` / `PdfScalpel-GUI` | Native egui window, accepts dropped files |

Batch commands (`info` `check` `fonts` `meta` `decrypt` `unify` `crop` `rotate`) accept multiple files or a directory. Full options and examples: [docs/commands.md](docs/commands.md).

## Safety guards

Write operations follow these rules in code, not just in documentation:

1. **Ordinary edits may overwrite in place, destructive operations never do.** Without `-o` a new file with a suffix is created next to the original. Pointing `-o` at the input allows in-place edits for `unify`, `crop`, `rotate`, `merge`, `extract`, `decrypt`, watermarks/page numbers and property write-back — written to a temporary file in the same folder and atomically replaced, so a failure never leaves half a PDF. `wm remove`, `stream replace`, `bookmarks import`, `images2pdf` (which would overwrite input images) and exporting TSV/text over a PDF always refuse the same path; `stream replace --force` cannot bypass this either.
2. **Deletion is classified first and you decide.** `wm remove` without a selection only lists candidates and changes nothing; "suspected logo/header" items are protected by default and need explicit selection or `--include-logo`. Annotation watermarks are kept by default; deleting all Stamp/Watermark annotations needs `--remove-annots` (the GUI checkbox "Also delete annotation watermarks").
3. **Pages that would become blank are never emptied** — they are skipped and reported.
4. **`--dry-run` works everywhere**: see how many pages, matches and blocks would be touched first.
5. **Regex replace adds two more checks**: `--expect N` asserts the total match count and aborts without writing if it differs (`--force` only relaxes this assertion, never input overwrite); after writing, the output is re-parsed and checked for residual matches. Optional `--render-check` renders pages before/after with pdfium and compares ink coverage.
6. Content streams are matched **byte-wise**; there is no lossy UTF-8 round-trip that could corrupt binary strings in the stream.

## Interface

Nine tabs: **Inspect**, **Page tools**, **Images → PDF**, **Properties / Decrypt**, **Watermark removal**, **Watermark · Page numbers**, **Content stream**, **Bookmarks**, **PDF Reader**.

- **PDF Reader** (default tab on startup): native file picker "Open PDF…", single / double / book view modes; previous/next buttons and Left/Right arrows step by spread; zoom 25%–300% with slider, buttons, "Fit width" and **Ctrl+wheel** over the viewer; pages render and cache on demand; switching files returns to page 1. Requires pdfium.
- **Page tools** (merged PdfPageStudio workbench): per-file edit plans with selection, undo/redo/reset and thumbnail cache; 3×3 quick select (first, last, both ends, first 2, last 2, odd, even, all, invert) and custom ranges (`1-3,5,8-`, `-1`, `-2--1`); real PDF thumbnail grid with click/Ctrl/Shift selection and drag reordering; thumbnails sized with Ctrl+wheel (96–240 pt); delete selected (at least 1 page must remain), keep only selected, extract selected as a new PDF, move to start/end, undo/redo/reset, action history; save as `<name>_edited.pdf` by default or choose a path, with overwrite confirmation, atomic replace and post-save page-count verification. The overlapping "Unify / Crop / Rotate / Batch split / Merge" tools are available in the "Page geometry / merge tools…" dialog at the top of the tab.
- **Watermark removal**: candidate table with number, role, kind, page/total, score and reasons; nothing is checked by default; "Preview selected" draws blue (unchecked) and red (selected) boxes on the page preview; role, kind and "content / thumbnail" column headers have dropdown filters, and a "text contains" keyword filter (case-insensitive); text watermarks show their string, image watermarks show decoded thumbnails (or a clear "No thumbnail" reason); hidden-but-checked candidates are reported before deletion.
- **Content stream**: parameter form with page range, expected match count, regex, replacement and output path; "Preview matches" first, then "Execute replacement"; refuses to overwrite the input.
- **Bookmarks**: inline table editing of level, title, page and collapse; add sibling/child, move up/down, validate, then save as a new PDF; opening the tab automatically loads the current file's bookmarks.
- **Watermark · Page numbers**, **Properties / Decrypt**, **Images → PDF**, **Inspect** follow the same card-based layout.

The UI uses a light desktop-tool theme: neutral light-gray surfaces (`#F3F3F3`), white rounded cards, a single restrained Windows-style accent blue (`#0067C0`), clear hover/pressed/focus states, and a consistent type scale. System fonts are picked per language (Segoe UI for Latin/Cyrillic, Microsoft YaHei / Microsoft JhengHei for Chinese, Yu Gothic / Meiryo for Japanese, Noto CJK / PingFang on other platforms); if no CJK font is found the log warns explicitly instead of silently showing boxes.

Window and Windows executable icon use `assets/app.ico` (from `刀.ico`).

## Languages

The interface, CLI help, messages and logs are available in **English (default), 简体中文, 繁體中文, 日本語, Français, Deutsch, Русский**.

- Switch at any time from the language menu in the top-right of the GUI — the choice is saved for next launch.
- Or force one for a session: `PdfScalpel --lang zh-CN …`, `PdfScalpel-GUI.exe --lang ja`, or the environment variable `PDFSCALPEL_LANG=ru`.
- Command-line help (`--help`) and all ordinary CLI output follow the same language setting.
- Data file formats (property TSV, bookmark TSV and their headers) are **not** localized; they stay in the original Chinese format for compatibility.

## License

Except for separately noted third-party components, this project is licensed under **GNU General Public License v3.0 only (GPL-3.0-only)**; see [LICENSE](LICENSE). Copyright (C) 2026 Kun Lin.

The bundled `libs/pdfium.dll` is third-party PDFium (BSD-3-Clause); see [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) for source and license.

## Documentation

| File | Contents |
| --- | --- |
| [docs/commands.md](docs/commands.md) | Every command with options and examples, recommended watermark and content-stream workflows |
| [docs/design.md](docs/design.md) | Architecture, modules, lossless resizing, watermark detection, trade-offs |
| [docs/verification.md](docs/verification.md) | Measured data and reproduction commands (including evidence for "lossless" and guard rails) |
| [docs/parity-with-pdftoy.md](docs/parity-with-pdftoy.md) | Feature-by-feature comparison with PdfToy, including intentionally omitted items |
| [docs/build.md](docs/build.md) | Building on all three platforms, dependencies and version notes |
| [docs/porting-windows.md](docs/porting-windows.md) | Windows-specific issues and cross-compilation verification |

*(The detailed docs under `docs/` are currently written in Chinese.)*
