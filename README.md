# PdfScalpel

对 PDF 做**结构级精细修改**的工具：不改内容流就能完成的修改绝不解码内容流，必须动内容流时给你完整的预览与校验。Rust 编写，命令行 + 原生窗口界面，Windows / Linux / macOS。

命令名里的 Scalpel（手术刀）是字面意思：**它改的是 PDF 的对象与内容流本身，不是虚拟打印重排**。精细的另一面是风险，所以下面每条写操作都带护栏。

> 项目缘起：按 strnghrs（老马）博客公开的 [PdfToy 功能说明](https://www.cnblogs.com/stronghorse/articles/14572080.html)，用 Rust 重做同类能力。PdfToy 从未开源，这里没有逆向其二进制，只做同类实现。逐项对照见 [docs/parity-with-pdftoy.md](docs/parity-with-pdftoy.md)。

## 快速开始

**Windows 想直接双击：** 从 [Releases](https://github.com/xylinkun/PdfScalpel/releases) 下载 `PdfScalpel-<版本>-win64.zip`，解压后双击 `PdfScalpel-GUI.exe`。把 PDF 拖到这个 exe 图标上也能打开，并自动识别一次水印候选。

**命令行：**

```bash
PdfScalpel                      # 不带参数 = 直接打开图形界面
PdfScalpel info book.pdf        # 页数、尺寸分布、加密、标题
PdfScalpel wm detect book.pdf   # 列出水印候选：编号、角色、判定理由
PdfScalpel wm remove book.pdf --id 1 -o clean.pdf
```

**从源码编译：**

```bash
cargo build --release          # 默认含图形界面
cargo build --release --no-default-features   # 只要命令行，依赖少一大截
```

Linux 编译图形界面需要 `pkg-config` 与 X11/GL 开发包，见 [docs/build.md](docs/build.md)。

**可选：pdfium 动态库。** 只有这些能力需要它：PDF 转图片、渲染级自检、界面里的页面预览、**PDF阅读**和水印候选的图片缩略图（缩略图只支持 DCT / 8 位 Flate，其他会写明「无缩略图」）。查找顺序为 `PDFIUM_LIBRARY_PATH` → 程序同级 `libs/` → `./libs` → 系统目录。仓库自带 Windows 版 `libs/pdfium.dll`（取自已安装的 pypdfium2，版本 151.0.7891）；其他平台可 `pip download pypdfium2` 解压 wheel 取 `pypdfium2_raw/` 的库。没有它其余功能全部正常，预览区会给出明确提示。

## 命令一览

| 分组 | 命令 | 作用 |
| --- | --- | --- |
| 查看 | `info` / `check` / `check --render` / `fonts` | 基本信息、结构级自检、渲染级自检、字体清单（是否内嵌、首次页码） |
| 页面几何 | `unify` / `crop` / `rotate` | 统一尺寸（无损）、按毫米裁边、旋转 |
| 页面重组 | `extract` / `split` / `merge` | 抽页、按份数或区间拆分、多文件合并 |
| 图片 | `images2pdf` / `images export` / `pdf2img` | 图片拼 PDF、内嵌图像无损导出、PDF 渲染成 PNG |
| 属性 | `meta export` / `meta import` / `decrypt` | 属性 TSV 往返、口令解密另存 |
| 书签 | `bookmarks export` / `bookmarks import` | 书签导出为 TSV、改完写回（支持批量） |
| 水印 | `watermark` / `pagenum` / `wm detect` / `wm remove` | 加水印、加页码、识别水印、去除水印 |
| 内容流 | `stream dump` / `stream replace` | 查看页面内容流文本、按正则替换内容流 |
| 界面 | `gui` / `PdfScalpel-GUI` | 原生窗口（egui），支持拖文件入窗 |

批量类命令（`info` `check` `fonts` `meta` `decrypt` `unify` `crop` `rotate`）接受多个文件或一个目录。完整参数与更多示例见 [docs/commands.md](docs/commands.md)。

## 风险护栏

写操作统一遵守这几条，不是建议而是代码里的硬规则：

1. **普通编辑可以显式原地改，破坏性操作绝不覆盖原件。** 不指定 `-o` 时默认在原名旁加后缀生成新文件；把 `-o` 显式指到输入文件时，`unify`、`crop`、`rotate`、`merge`、`extract`、`decrypt`、加水印/页码、属性回写等普通编辑会原地修改，内部先写同目录临时文件再原子替换，失败不会留下半个 PDF。`wm remove`、`stream replace`、`bookmarks import`、`images2pdf`（会覆盖输入图片）以及把 TSV/文本导出到 PDF 上则一律拒绝同路径；`stream replace --force` 也不能豁免。
2. **删除类操作先分级、再由你选。** `wm remove` 不带选择时只列候选不改文件；"疑似 logo/页眉"默认保护，要删必须显式勾选或 `--include-logo`。注释型水印默认保留，确要清理所有 Stamp/Watermark 注释需显式加 `--remove-annots`（GUI 勾选「同时删除注释水印」）。
3. **整页会被清空时拒绝执行**，只跳过并在报告里列出页码。
4. **`--dry-run` 全链路可用**，先看会动几页、命中几处、删几块。
5. **正则替换额外加了两层**：`--expect N` 断言总命中数，对不上直接中止不写文件（`--force` 只豁免这项断言，不会放开覆盖输入）；写完回读输出文件重新解析并复查残留。可选 `--render-check` 用 pdfium 渲染替换前后各页并对比墨量。
6. 内容流按**字节**匹配替换，不做有损 UTF-8 往返，避免把内容流里的二进制串改坏。

## 界面

九个标签页：**PDF阅读** / 查看 / **页面处理** / 图片转PDF / 属性·解密 / 去水印 / 加水印·页码 / 内容流 / 书签。原标签顺序不动；PdfPageStudio 的页面编辑计划直接并入原有「页面处理」标签，不再单开重复的「页面工作台」标签。

「PDF阅读」是默认打开的页面，也是真正的翻页阅读器：左侧新增「打开 PDF…」原生文件选择框，阅读页空状态也有一个大号「打开 PDF…」按钮；工具栏有 **单页 / 双页 / 书籍** 三种视图：单页逐页；双页按 (1,2),(3,4)… 并排；书籍视图封面第 1 页单独在右，之后按 (2,3),(4,5)… 显示。上一页/下一页和左右方向键按对开步进，滑动缩放（25%–300%，100% = 适应可用宽度）与「适应宽度」重置，**在阅读区域按住 Ctrl 滚动鼠标滚轮也能缩放**；按需渲染当前页/对开并缓存，选中的文件变了会自动切回第 1 页。需要 pdfium（项目已自带 Windows DLL）。

### 页面处理（PdfPageStudio 融合版）

「页面处理」标签就是原 PdfPageStudio 设计的 Rust/egui 移植（不再单设一个重复的「页面工作台」标签），用来“批量选出要保留/删除/移动的页，再一次性保存”：

- 每个已打开文件是一个独立标签；各自维护页面编辑计划、选择、撤销/重做/还原历史和缩略图缓存。切换标签不会丢修改，输出默认 `<原文件名>_edited.pdf`，不点保存不会改原 PDF。
- 左侧 3×3 快捷选择（首页、末页、首尾、前 2 页、后 2 页、奇数页、偶数页、全选、反选）与自定义范围 `1-3,5,8-`、`-1`、`-2--1`（失败就地提示、不改选择）。
- 中间是真实 PDF 缩略图网格：点击单选、Ctrl 增减、Shift 连选、拖动单页或已选块排序（插入位置实时提示）；缩略图按原页缓存，每帧最多渲染 2 张并显示进度；在网格区域按住 **Ctrl+滚轮** 调整缩略图大小（96–240pt）。
- 右侧页面操作：删除所选（至少留 1 页）、仅保留所选、提取所选为新 PDF…、移到开头/末尾、撤销/重做/还原、操作记录；快捷键 Ctrl+Z / Ctrl+Y / Ctrl+S / Del。
- 输出与保存：默认另存 `<原名>_edited.pdf`，可选「另存为…」；勾选「覆盖原文件」后有原生二次确认。先写同目录临时文件，重新解析校验页数与计划一致、文件非空后才原子替换；保存成功不关闭文档。
- 原页面处理中不重叠的「统一尺寸 / 裁剪 / 旋转 / 批量拆分 / 合并」收进标签顶部的「页面几何 / 合并工具…」按钮弹窗；旧页面处理里重复的「抽页为单文件」控件已移除，抽页统一用工作台的「提取所选为新 PDF…」。
- 目前生成/另存的 PDF 与 `extract` 一样会清理 `/Outlines`、`/AcroForm`（页序变化后的悬空指针）。关闭未保存标签/退出前的确认、旋转/复制/插入页等 V1.1 项暂未做。

界面采用浅色桌面效率工具主题：`#F4F7FB` 文档灰背景、白色圆角卡片、`#2563EB` 扫描蓝主操作色，统一按钮悬停/按下/焦点态与字号间距。

去水印页把命令行护栏原样搬了进来：候选表格列出编号、角色、页/总、分数与判定理由，**复选框默认全不勾**，可先「预览所选」再「删除所选」；新增的「内容 / 缩略图」列直接显示文字水印的字符串（悬停看完整内容），图片型水印解码内嵌 XObject 显示真实缩略图，不支持的格式明确写「无缩略图」及原因，不再只给位置和分数让用户猜。**角色、类型、内容 / 缩略图三列的表头带 Access 风格下拉筛选器**（多选勾选值；内容列另有「文字包含」关键词），表头出现 `●` 表示该列正在筛选，可一键清除；被筛选隐藏但已勾选的候选会明确提示，删除仍会包含它们。有 pdfium 时还能显示当前页预览图，并把每个候选的位置画成方框（蓝=未选，红=已选待删）。切换文件会清空上一个文件的候选与筛选。

「书签」页是表格内直接编辑：层级、标题、页码、折叠，可加同级、加子项、上下移动，先「校验」再另存为新 PDF；切到该页会自动读入当前文件的书签。

「内容流」页保留命令行的全部护栏：先「预览命中」看每页命中片段，再「执行替换」，断言命中数填了就必须与实际一致，否则中止且不写文件。

中文字体自动从系统挂载（雅黑/苹方/Noto CJK/文泉驿），找不到会在日志里明确警告，不会静默显示方块。

窗口与 Windows 可执行文件（Explorer 里的文件图标）都使用 `assets/app.ico`（来自 `刀.ico`）。

## 开源许可

除单独标注的第三方组件外，本项目采用 **GNU General Public License v3.0 only（GPL-3.0-only）** 开源，完整条款见 [LICENSE](LICENSE)。Copyright (C) 2026 Kun Lin。

随仓库提供的 `libs/pdfium.dll` 属于第三方组件 PDFium（BSD-3-Clause），来源与许可见 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。

## 文档

| 文件 | 讲什么 |
| --- | --- |
| [docs/commands.md](docs/commands.md) | 每条命令的参数与示例，含水印与内容流替换的推荐工作流 |
| [docs/design.md](docs/design.md) | 架构、模块划分、无损改尺寸的原理、水印识别算法、取舍 |
| [docs/verification.md](docs/verification.md) | 实测数据与复现命令（含"无损"和"护栏真的拦得住"的证据） |
| [docs/parity-with-pdftoy.md](docs/parity-with-pdftoy.md) | 与 PdfToy 功能的逐项对照，含明确不做的部分 |
| [docs/build.md](docs/build.md) | 三平台构建、依赖与版本适配 |
| [docs/porting-windows.md](docs/porting-windows.md) | Windows 专属问题与交叉编译验证方法 |
