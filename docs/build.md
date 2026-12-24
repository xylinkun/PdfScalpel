# 构建

```bash
cargo build --release                          # 默认含图形界面
cargo build --release --no-default-features    # 只要命令行，依赖少一大截
./target/release/PdfScalpel --version          # 同时生成 PdfScalpel-GUI
```

仓库里 `.cargo/config.toml` 把 crates 源指向 rsproxy 镜像，国内明显更快；不需要就删掉该文件。

## 平台依赖

**Windows**：装好 Rust 工具链即可，`cargo build --release` 直接出 `PdfScalpel.exe` 与 `PdfScalpel-GUI.exe`，不需要额外 SDK 或系统库。

**macOS**：同样直接编译。

**Linux**：图形界面走 glutin/winit 的 X11 路径，需要开发包：

```bash
sudo apt-get install -y pkg-config libgl-dev libegl-dev libx11-dev \
  libxcursor-dev libxi-dev libxrandr-dev libxss-dev libasound2-dev xorg-dev
```

只要命令行的话这些都可以不装，用 `--no-default-features` 构建。

## 版本适配（重要，别乱改）

- `eframe` 关掉了默认特性，只保留 `["glow", "x11", "default_fonts"]`。**不要改回默认特性**：默认会带上 wayland 相关依赖，把 MSRV 抬到 1.86+，老工具链直接编不过。
- `Cargo.lock` 已锁版本。用较新的 rustc（1.88+）可以正常解析最新依赖；用 rustc 1.85 这类老版本时，需要 `image`、`time`、`encoding_rs`、`idna_adapter`、`calloop` 保持在 lock 文件里的版本（`cargo update <包名> --precise <版本>`）。本项目在 rustc 1.85 与 1.100 上都编译通过过。
- `libc` 是**只在 unix 下启用**的可选依赖（`[target.'cfg(unix)'.dependencies]`），因为唯一的用途是 `SIGPIPE`，而 Windows 没有这个概念。别把它挪回通用依赖并去掉 `#[cfg(unix)]`。

## 依赖清单

| 依赖 | 用途 |
| --- | --- |
| `lopdf` | PDF 对象模型、读写、解密、内容流解析 |
| `pdfium-render` | 页面渲染（转图片、渲染级自检、界面预览） |
| `egui` / `eframe` | 图形界面（可选特性 `gui`） |
| `image` | 位图解码与 PNG/JPEG 编码 |
| `regex` / `flate2` | 内容流字节级替换、图像流解压 |
| `clap` / `anyhow` | 命令行与错误传递 |

## pdfium 动态库

只有 `pdf2img`、`check --render`、界面页面预览需要。查找顺序：`PDFIUM_LIBRARY_PATH` 环境变量 → 可执行文件同级 `libs/` → `./libs` → 系统目录。

取用最省事的一条：

```bash
pip download pypdfium2 -d ./pd --no-deps --only-binary :all:
cd pd && unzip -q *.whl
# Linux: pypdfium2_raw/libpdfium.so
# Windows 用 --platform win_amd64 取 pdfium.dll；macOS 对应 dylib
```

也可以从 pdfium-binaries 的发布页下载对应平台的预编译包。没有 pdfium 时，这三项能力会给出明确提示，其余功能照常工作。
