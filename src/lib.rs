//! PdfScalpel 的功能模块。
//!
//! 两个可执行入口（`PdfScalpel` 命令行、`PdfScalpel-GUI` 图形界面）都只用这里的公开接口，
//! 模块清单只有一份，不会再出现"某个入口忘记声明模块"或两边行为漂移。

pub mod bookmarks;
pub mod i18n;
pub mod images_export;
pub mod imgpdf;
pub mod jobs;
pub mod meta;
pub mod pagestudio;
pub mod pdfops;
pub mod render;
pub mod safeio;
pub mod stream;
pub mod textops;
pub mod watermark;

#[cfg(feature = "gui")]
pub mod gui;
