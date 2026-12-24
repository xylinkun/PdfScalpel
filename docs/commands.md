# 命令参考

`content stream`、`images export`、`bookmarks` 三组能力在图形界面里有对应面板（内容流、图片转PDF、书签），参数与行为与命令行完全一致——两边共用同一层实现。


不指定 `-o` 时普通写操作默认在原名旁加后缀生成新文件；把 `-o` 显式指向输入文件时，普通编辑（`unify`/`crop`/`rotate`/`merge`/`extract`/`decrypt`/加水印/页码/属性回写等）允许原地修改，内部用同目录临时文件原子替换。破坏性操作（`wm remove`、`stream replace`、`bookmarks import` 以及把 TSV/文本导出到 PDF 上）一律拒绝覆盖输入文件。页码一律 1 起始，范围写法 `"1-3,5,8-"`（`8-` 表示到末页）。

## 查看与自检

```bash
PdfScalpel info book.pdf                 # 页数、尺寸分布、版本、加密、标题/作者
PdfScalpel check book.pdf                # 结构级：逐页解码内容流，统计空页与解码失败
PdfScalpel check --render --width 900 book.pdf   # 渲染级：逐页真渲染，找空白页/渲染失败页
PdfScalpel fonts book.pdf                # 字体清单、是否内嵌、首次出现页码
```

两种自检的差别很大。结构级只看对象与内容流能否解析；渲染级会把每页真画一遍，因此能发现"内容流正常但渲染出来是空白"的页。实测一个第 2 页空白的文件：结构级报"未发现明显损坏"，渲染级报「空白页 [2]」。

## 页面几何

```bash
# 统一成 A4 宽度（等比缩放，无损）
PdfScalpel unify ./scans --size a4 -o ./out

# 只给宽度=等比；宽高同时给=非等比拉伸
PdfScalpel unify in.pdf --width-mm 148 -o half.pdf
PdfScalpel unify in.pdf --width-mm 148 --height-mm 210 -o stretched.pdf

# 按毫米裁边，只改 CropBox，内容一个字节都不动，可反复改
PdfScalpel crop in.pdf --top-mm 10 --bottom-mm 10 -o crop.pdf

PdfScalpel rotate in.pdf --deg 90 -o rot.pdf
```

`unify` 的路线与 PdfToy 相同：改 `MediaBox`/`CropBox` 参数，并在内容流数组**头部插入**一条只含变换矩阵的新流，原内容流不解码、不重压。对带 `/Rotate 90/270` 的页，目标宽度按显示宽度计算。

## 页面重组

```bash
PdfScalpel extract in.pdf --pages 1-3,8- -o part.pdf
PdfScalpel split big.pdf --every 50 -o ./parts
PdfScalpel split big.pdf --ranges "1-10,11-20" -o ./parts
PdfScalpel merge a.pdf b.pdf c.pdf -o all.pdf
```

抽页前会把父节点继承的 `MediaBox`/`Resources`/`Rotate` 固化到页面对象，否则抽出来的页会丢纸张尺寸；同时移除 `Outlines`/`AcroForm` 引用，避免书签指向已被删掉的页。

## 图片

```bash
PdfScalpel images2pdf ./imgs -o album.pdf --page auto --margin-mm 10   # 图片拼 PDF
PdfScalpel images export in.pdf -o ./out --min-px 40000                # 内嵌图像无损导出
PdfScalpel pdf2img in.pdf -o ./png --width 1400 --pages 1-5            # PDF 渲染成 PNG
```

`images2pdf` 对 JPEG 直接以 `DCTDecode` 原码流嵌入，不重新压缩；PNG 解码为 RGB 后压 Flate，alpha 按白底合成。

`images export` 里 JPEG/JP2 是**原码流直写**，实测与原图 MD5 一致，属真无损。其余图像按 PDF 声明的解码顺序逐层解开文本类过滤器（`ASCII85Decode` / `ASCIIHexDecode` / `FlateDecode` 链都支持），再按 8 位 DeviceGray/RGB/CMYK 重建 PNG。遇到 ICCBased、Indexed 调色板、LZW、CCITT/JBIG2 这类需要调色板或专有解码的情况，会**明确跳过并说明原因**，不产出可疑文件。

`pdf2img` 需要 pdfium。

## 属性与解密

```bash
PdfScalpel meta export ./books -o books.tsv      # 导出 TSV（含页数、是否加密）
# 用 Excel 改标题/作者/主题/关键词/创建者/生成器/时间
PdfScalpel meta import books.tsv -o ./fixed      # 写回，输出到新目录

PdfScalpel decrypt locked.pdf --password 123456 -o open.pdf
```

## 书签

```bash
PdfScalpel bookmarks export book.pdf -o bm.tsv
PdfScalpel bookmarks import book.pdf --tsv bm.tsv -o out.pdf --page-mode
```

TSV 五列：`序号  层级  标题  页码  折叠`。层级不能跳级（子项只能比父项深一级），页码越界会直接报错并拒绝写出。折叠状态只对**有子项**的条目有意义，导出时按此规则填写，保证导出→导入往返一致。

## 水印

识别不依赖任何厂商标记，抓的是"同一图片或文字、出现在相同或相似位置"这个特征。

```bash
PdfScalpel wm detect in.pdf                          # 1. 先看候选与判定理由
PdfScalpel wm remove in.pdf --id 1,3 -o clean.pdf    # 2. 按编号精确删（推荐）
PdfScalpel wm remove in.pdf --min-score 70 -o c.pdf  # 3. 批量删「水印」角色
PdfScalpel wm remove in.pdf --min-score 70 --include-review -o c.pdf
PdfScalpel wm remove in.pdf --interactive -o c.pdf   # 4. 逐条 y/N
PdfScalpel wm remove in.pdf --text "内部资料" -o c.pdf  # 5. 传统文字水印，不要求重复
PdfScalpel wm remove in.pdf                          # 不带选择：只列候选，不改文件
```

三种角色的默认处置不同：**水印**（有半透明/旋转/水印词/大面积等强特征）可批量删；**需确认**（只是跨页重复）必须 `--id`；**疑似 logo/页眉**（贴页边、尺寸小、不透明、不旋转）默认保护。这样商标和页眉页脚不会被批量误删。

注释型水印（`/Subtype /Stamp` 或 `/Watermark`）默认**保留**；确实要一起删除所有这类注释时显式加 `--remove-annots`（它不看 `--id`/`--text` 选了哪一条，会删除全部这类注释，先 `--dry-run` 核对数量）。`images export` 遇到带 `DecodeParms/Predictor`、`Decode`、`SMask` 的位图会跳过并说明原因，不再静默输出可疑 PNG。

加水印与页码：

```bash
PdfScalpel watermark in.pdf --text "DRAFT" --size-pt 48 --angle 45 --opacity 0.15 -o out.pdf
PdfScalpel pagenum in.pdf --format "Page {n} of {total}" --pos bottom-center -o out.pdf
```

两者都只往内容流**追加**，不动原内容，可反复叠加或删除。字体用内置 Helvetica，只支持 ASCII，中文会按字符数提示被替换成 `?`。

## 内容流查看与正则替换

威力最大、最容易改坏文件的一类操作，所以护栏最厚。

```bash
# 1. 先看清内容流长什么样，再决定正则
PdfScalpel stream dump in.pdf --pages 3

# 2. 只预览：命中几处、分别在哪页、命中片段是什么
PdfScalpel stream replace in.pdf \
  --pattern '\(CONFIDENTIAL\)' --with '(REDACTED)' \
  --pages 1- -o out.pdf --dry-run

# 3. 正式执行：断言命中数，对不上就中止
PdfScalpel stream replace in.pdf \
  --pattern '\(CONFIDENTIAL\)' --with '(REDACTED)' \
  --pages 1- -o out.pdf --expect 120 --render-check
```

要点：

- `--pages` 必须显式给出，确认要处理整个文档才加 `--all`；
- 匹配与替换按**字节**进行，内容流里的二进制串不会被有损 UTF-8 往返破坏；
- 替换串默认按字面处理，要用 `$1` 这类分组引用加 `--expand`；
- `--expect N`：命中数不等于 N 就中止且不写出，这是防"正则写错却批量改坏"最有效的一道；
- `--render-check`：用 pdfium 渲染被改动的页，报告替换前后墨量变化；
- 写完会重新解析输出文件并用同一正则复查残留，解析失败会直接告诉你别用这个文件；
- 输出与输入同路径一律拒绝；`--force` 只用于容忍 `--expect` 断言不符，不能豁免“不覆盖输入”。

正则里的非 ASCII 字符请用 `\xNN` 写法（字节匹配）。想删整段绘制单元（比如一整个 `BT…ET` 文字块）请优先用 `wm remove`，它有结构级切块，比手写正则跨行匹配可靠。
