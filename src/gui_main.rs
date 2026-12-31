//! PdfScalpel 图形界面专用入口。
//!
//! 单独做一个二进制，是为了在 Windows 上能用 `windows_subsystem = "windows"`：
//! 双击图标直接出窗口，不再闪一个黑色控制台。命令行版仍然是带控制台的
//! `PdfScalpel`，两者共用同一份模块代码。
//!
//! 把 PDF 文件拖到这个 exe 图标上，也能直接打开并载入。

#![cfg_attr(windows, windows_subsystem = "windows")]

// 与命令行版共用同一套模块（GUI 版只需要这些，不含 clap 命令行定义）
#![allow(dead_code)]

use pdfscalpel::tf;
use pdfscalpel::{gui, jobs};

use std::path::PathBuf;

fn main() {
    #[cfg(unix)]
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }

    // 默认按已保存偏好/环境变量确定语言；下面解析到 --lang 时再覆盖。
    pdfscalpel::i18n::init();
    // 命令行传入的路径当作待载入文件（支持把文件拖到 exe 图标上）。
    // 先识别参数再过滤存在性，否则 --no-detect / --tab 的值会被当成“不存在的路径”悄悄丢掉。
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let mut tab = None;
    let mut detect = true;
    let mut inputs: Vec<PathBuf> = Vec::new();
    let mut i = 0;
    while i < argv.len() {
        let a = &argv[i];
        if a == "--tab" {
            if let Some(v) = argv.get(i + 1) {
                tab = gui::parse_tab(v);
            }
            i += 2;
            continue;
        }
        if a == "--lang" {
            if let Some(v) = argv.get(i + 1) {
                pdfscalpel::i18n::init_with(Some(v));
            }
            i += 2;
            continue;
        }
        if let Some(v) = a.strip_prefix("--lang=") {
            pdfscalpel::i18n::init_with(Some(v));
            i += 1;
            continue;
        }
        if a.eq_ignore_ascii_case("--no-detect") || a.eq_ignore_ascii_case("/no-detect") {
            detect = false;
            i += 1;
            continue;
        }
        let p = PathBuf::from(a);
        if p.exists() {
            inputs.push(p);
        }
        i += 1;
    }

    let files = if inputs.is_empty() {
        Vec::new()
    } else {
        jobs::expand(&inputs).unwrap_or(inputs)
    };

    let start_tab = tab.unwrap_or(gui::Tab::Viewer);
    if let Err(e) = gui::launch(files, Some(start_tab), detect) {
        // 没有控制台，出错只能弹窗提示，否则用户什么都看不到
        #[cfg(windows)]
        {
            let msg = tf!("PdfScalpel 启动失败：{}", e);
            raw_dialog(&msg);
        }
        #[cfg(not(windows))]
        eprintln!("{}", tf!("PdfScalpel 启动失败：{}", e));
    }
}

/// Windows 下用最原始的用户32 API 弹一个提示框，不引入任何额外依赖。
#[cfg(windows)]
fn raw_dialog(msg: &str) {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    extern "system" {
        fn MessageBoxW(hwnd: *mut core::ffi::c_void, text: *const u16, caption: *const u16, utype: u32) -> i32;
    }
    let wide: Vec<u16> = OsStr::new(msg).encode_wide().chain(Some(0)).collect();
    let title: Vec<u16> = OsStr::new("PdfScalpel").encode_wide().chain(Some(0)).collect();
    unsafe {
        MessageBoxW(core::ptr::null_mut(), wide.as_ptr(), title.as_ptr(), 0x10);
    }
}
