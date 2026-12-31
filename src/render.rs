use crate::i18n::tr;
use crate::tf;
use anyhow::{bail, Context, Result};
use pdfium_render::prelude::*;
use std::path::{Path, PathBuf};

pub const ENV_VAR: &str = "PDFIUM_LIBRARY_PATH";

/// 按常见位置查找 pdfium 动态库。
pub fn find_library() -> Option<PathBuf> {
    if let Ok(p) = std::env::var(ENV_VAR) {
        let pb = PathBuf::from(&p);
        if pb.exists() {
            return Some(pb);
        }
    }
    let mut names: Vec<&str> = Vec::new();
    #[cfg(target_os = "windows")]
    names.extend(["pdfium.dll", "libpdfium.dll"]);
    #[cfg(target_os = "macos")]
    names.push("libpdfium.dylib");
    #[cfg(all(unix, not(target_os = "macos")))]
    names.push("libpdfium.so");

    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(d) = exe.parent() {
            dirs.push(d.join("libs"));
            dirs.push(d.join("..").join("libs"));
            dirs.push(d.to_path_buf());
        }
    }
    dirs.push(PathBuf::from("libs"));
    dirs.push(PathBuf::from("."));
    #[cfg(all(unix, not(target_os = "macos")))]
    dirs.push(PathBuf::from("/usr/lib/x86_64-linux-gnu"));

    for d in &dirs {
        for n in &names {
            let cand = d.join(n);
            if cand.exists() {
                return Some(cand);
            }
        }
    }
    None
}

pub fn missing_hint() -> String {
    tf!("没找到 pdfium 动态库。请取一份预编译库（Windows: pdfium.dll / Linux: libpdfium.so / macOS: libpdfium.dylib），\n放到本程序同级或 ./libs 目录，或用环境变量 {} 指向完整路径。\n常见取法：`pip download pypdfium2` 后解压 wheel，里面的 pypdfium2_raw/libpdfium.so 就是；或从 pdfium-binaries 发布页下载。", ENV_VAR)
}

pub struct Engine {
    pub pdfium: Pdfium,
    pub lib: PathBuf,
}

impl Engine {
    pub fn open(hint: Option<&Path>) -> Result<Self> {
        let lib = match hint {
            Some(h) => {
                if !h.exists() {
                    bail!("{}", tf!("指定的 pdfium 库不存在: {}", h.display()));
                }
                h.to_path_buf()
            }
            None => find_library().with_context(|| missing_hint())?,
        };
        let bindings = Pdfium::bind_to_library(&lib)
            .map_err(|e| anyhow::anyhow!("{}", tf!("加载 {} 失败: {}", lib.display(), format!("{:?}", e))))?;
        Ok(Engine {
            pdfium: Pdfium::new(bindings),
            lib,
        })
    }

    pub fn try_open(hint: Option<&Path>) -> Option<Engine> {
        Engine::open(hint).ok()
    }

    pub fn load(&self, path: &Path) -> Result<PdfDocument<'_>> {
        self.pdfium
            .load_pdf_from_file(path, None)
            .map_err(|e| anyhow::anyhow!("{}", tf!("pdfium 打开失败: {}", format!("{:?}", e))))
    }

    pub fn render_rgba(&self, doc: &PdfDocument, page0: usize, width: u32) -> Result<image::RgbaImage> {
        let idx: u16 = page0.try_into().map_err(|_| anyhow::anyhow!("{}", tr("页码超出 pdfium 上限")))?;
        let page = doc
            .pages()
            .get(idx)
            .map_err(|e| anyhow::anyhow!("{}", tf!("取第 {} 页失败: {}", page0 + 1, format!("{:?}", e))))?;
        let cfg = PdfRenderConfig::new().set_target_width(width as i32);
        let bmp = page
            .render_with_config(&cfg)
            .map_err(|e| anyhow::anyhow!("{}", tf!("渲染第 {} 页失败: {}", page0 + 1, format!("{:?}", e))))?;
        Ok(bmp.as_image().to_rgba8())
    }

    pub fn render_png(
        &self,
        doc: &PdfDocument,
        page0: usize,
        width: u32,
        out: &Path,
    ) -> Result<PathBuf> {
        let img = self.render_rgba(doc, page0, width)?;
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent).ok();
        }
        image::DynamicImage::ImageRgba8(img)
            .save(out)
            .with_context(|| tf!("写入 {} 失败", out.display()))?;
        Ok(out.to_path_buf())
    }
}
