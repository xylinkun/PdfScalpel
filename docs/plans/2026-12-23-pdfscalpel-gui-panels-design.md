# PdfScalpel 图形界面新增面板（内容流 / 书签 / 图像导出）设计

日期：2026-12-23　项目：PdfScalpel 0.7.0（版本号冻结，见下文）

> 说明：本应由 brainstorming 技能存到 `/root/.openclaw/memory/skills/brainstorming/docs/plans/`，但当前环境只允许写工作区，故随项目存档于 `docs/plans/`，好处是设计与代码同仓库、同版本演进。

## 背景与约束

上一轮把「内容流正则替换、内嵌图像无损导出、书签导出/导入」做成了命令行能力，但图形界面没有入口。本轮把这三项接进 GUI。

已有不变量（前几轮踩坑换来，本轮必须保持）：**CLI 与 GUI 共用同一套任务实现**，不存在"界面能做、命令行做不到"或两边结果不一致。

已有的风险护栏必须原样出现在界面上：永不覆盖输入、替换/删除类先预览再执行、命中数断言、整页会被清空时拒绝、疑似 logo 默认保护。

## 用户已确认的三项决策

1. **书签面板：GUI 内可编辑表格。** 载入后可直接改标题/目标页/层级/折叠，支持增删行与上下移动，另存为新 PDF。为此需要把 `bookmarks.rs` 拆出可复用的读入/写回函数。
2. **内容流面板：表单 + 命中预览。** 不做片段拾取器（本轮不加大文本选择区），但必须保留 dry-run 命中列表与 `--expect` 断言。
3. **版本口径：冻结 minor + CHANGELOG。** 本轮 GUI 面板不涨版本号，仍为 0.7.0；修复走 0.7.x；只有对外接口变化或里程碑才涨 minor。补 `CHANGELOG.md` 回填已做内容。

## 采用的方案（三个候选中的 B）

- A 面板直连功能模块：改动最小，但破坏"GUI 与 CLI 同源"不变量 → 否
- **B 补齐 jobs 层：为三项能力加 `jobs::` 包装，CLI 与 GUI 都调它 → 采用**
- C 抽象通用表单描述层：扩展性最好，但本轮重构不划算 → 否

选 B 的理由：本轮有两个入口（`PdfScalpel` 与 `PdfScalpel-GUI`）要调同一逻辑，多写约百行胶水换回一条可自动验证的一致性约束，值得。

## 架构

```
main.rs(CLI)          gui_main.rs + gui.rs(界面)
        \                /
            jobs.rs   ← 唯一任务入口（新增 stream / bookmarks / images 包装）
             |
  stream.rs  bookmarks.rs  images_export.rs  pdfops.rs  watermark.rs  render.rs
```

数据流：界面收集表单字段 → `jobs::xxx(...)` → 返回可直接展示的 `String` → 写进日志面板；书签表额外把解析后的行画成可编辑表格。

## 文件与改动点

| 文件 | 改动 |
| --- | --- |
| `src/bookmarks.rs` | 拆出 `rows_from_document`、`validate_rows`、`apply_rows`；CLI 的 export/import 改为调用它们，行为不变 |
| `src/jobs.rs` | 新增 `run_stream_dump`、`run_stream_replace`、`run_images_export`、`load_bookmarks`、`save_bookmarks` |
| `src/gui.rs` | 新增 `Tab::Stream`、`Tab::Bookmarks`；`Tab::Images` 增加"导出内嵌图像"区块；`AppState` 增字段与 `bm_rows` 表格状态；`selftest` 覆盖新面板 |
| `src/main.rs` | 改为调用 `jobs::` 包装（只换调用点，参数与输出不变） |
| `CHANGELOG.md` | 新建，回填 0.5 / 0.6 / 0.7 内容并写明版本口径 |
| `tests/cli_behavior.rs` | 自动化回归测试 |

## 界面细节

**内容流面板**：pattern、替换串、页范围、断言命中数、`--expand`、`--render-check`；按钮「预览命中」（强制 dry-run，把每页命中片段回显）与「执行替换」（输出路径必填且不得等于输入）。日志显示命中数、命中片段样例、校验结论、渲染墨量对比。

**书签面板**：「载入书签」读取当前选中文件 → 可编辑表格（层级、标题、页码、折叠，每行可删）；工具条「加同级」「加子项」「上移」「下移」「校验」；「另存为新 PDF」应用表格内容。载入为空时允许从零建行。

**图像导出**：并入「图片转PDF」页，参数为输出目录、页范围、最小像素；结果与跳过原因统计回显日志。

## 测试策略（先写测试再实现）

`tests/cli_behavior.rs` 用 `lopdf` 现场生成最小 PDF，断言可观察行为而非内部实现：

1. 书签往返：`apply_rows` 写入 → `rows_from_document` 读回，层级/标题/页码/折叠逐项相等；
2. 层级跳级、页码越界 → `validate_rows` 报错；
3. 内容流替换：`expect` 与实际命中数不符时**不产出文件**；相符时产出新文件、原文件字节不变、替换后不再命中；
4. 无子项条目的折叠位在往返中不自相矛盾（上一轮修过的语义，防回归）。

## 本轮范围外

片段拾取器、GUI 撤销栈、书签"点击后页面显示方式"、图像导出预览模式。

## 下一步

按 TDD 顺序：先落失败测试 → 拆 `bookmarks.rs` → 加 `jobs::` 包装 → 加两个面板 → 跑测试 + 界面自检 + Xvfb 截图 → 更新 README/CHANGELOG → 打包。版本号保持 0.7.0。

---

内容由 AI 生成
