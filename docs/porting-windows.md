# Windows 相关问题与交叉验证

## 已修的 Windows 编译问题

| 报错 | 根因 | 修法 |
| --- | --- | --- |
| `cannot find value SIGPIPE in crate libc` | `SIGPIPE` 是 POSIX 专有信号，`libc` 的 Windows 模块里没有；而"管道提前关闭时静默退出"那段代码被无条件编译了 | 用 `#[cfg(unix)]` 包住该调用，并把 `libc` 移进 `[target.'cfg(unix)'.dependencies]`。Windows 上没有管道信号概念，这行本来就不该存在 |
| `falling back to f32 as the trait bound f32: From<f64> is not satisfied` | 浮点字面量靠隐式回退推成 `f32`，新版 Rust 已列为未来硬错误 | 显式写类型：`egui::Stroke::new(2.0_f32, color)` |
| 双击 exe 只闪一个黑窗就消失，看起来"没有 GUI" | 图形界面藏在 `gui` 子命令后面，双击等于不带参数运行，只打印帮助然后退出 | 不带参数直接打开图形界面；另外增加 `PdfScalpel-GUI.exe`，用 `#![cfg_attr(windows, windows_subsystem = "windows")]` 编译成无控制台窗口的程序 |

前两条与 MSVC / GNU 工具链无关，两条链路同样成立（都取自 `libc` 的 Windows 共用模块）。

## 无控制台窗口的代价

`PdfScalpel-GUI` 用 windows 子系统后没有 stdout，启动阶段真出错时用户什么都看不见。所以它带一个裸 Win32 `MessageBoxW` 兜底（不引入额外依赖）：启动失败会弹窗，而不是静默消失。

## 在 Linux 上验证 Windows 产物的完整流程

只靠"应该能编过"是不够的，本项目要求做到**编译 + 运行**两级验证：

```bash
# 1. 交叉工具链与目标
sudo apt-get install -y mingw-w64
rustup target add x86_64-pc-windows-gnu

# 2. 交叉编译两个 exe
CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc \
  cargo build --release --target x86_64-pc-windows-gnu

# 3. 取 Windows 版 pdfium
pip download pypdfium2 -d ./pd --no-deps --only-binary :all: \
  --platform win_amd64 --python-version 311
cd pd && unzip -q *.whl && cp pypdfium2_raw/pdfium.dll ../run/libs/

# 4. 用 wine 真跑 CLI
WINEDEBUG=-all wine run/PdfScalpel.exe --version
WINEDEBUG=-all wine run/PdfScalpel.exe info run/test.pdf
WINEDEBUG=-all wine run/PdfScalpel.exe check --render --width 500 run/test.pdf

# 5. 用虚拟显示器 + wine 真开窗口并截图
sudo apt-get install -y xvfb imagemagick
xvfb-run -s "-screen 0 1500x940x24" bash -c '
  WINEDEBUG=-all wine run/PdfScalpel-GUI.exe run/test.pdf >/tmp/wine.log 2>&1 &
  sleep 100
  DISPLAY=${DISPLAY:-:99} import -window root gui.png
'
```

第 5 步的 wine 会自己造首次运行配置目录，前 60～90 秒窗口还没起来是**正常现象**，截图要等够时间；wine 报 `syswow64\rundll32.exe` 打不开也属常见噪声，不影响 GUI 起窗。

实测结果：`--version`、`info`、`wm remove --id 1`、`check --render`（成功加载 `pdfium.dll`）都正常；GUI 窗口真实出现，命令行传入的 PDF 已载入左侧列表——这条同时也验证了"把文件拖到 exe 图标上"的传参路径。

## wine 验证不了的部分

wine 能覆盖 CLI 逻辑与 pdfium 加载，**覆盖不了真实 GPU 与显示器下的窗口观感**：字体发虚、高 DPI 缩放、按钮点击手感、任务栏图标这些只能靠真实 Windows 环境。MSVC 目标也无法在 Linux 上构建验证；如果你在 MSVC 或真机窗口上遇到现象，把报错原文或截图发出来定位，比在 Linux 上猜要快。

## pdfium.dll 的放置

必须和 exe 一起给：`PdfScalpel.exe` 与 `PdfScalpel-GUI.exe` 同级建 `libs\`，把 `pdfium.dll` 放进去；或设置 `PDFIUM_PATH` 风格的完整路径变量 `PDFIUM_LIBRARY_PATH`。发布压缩包应把两者按此结构打好，解压即用。
