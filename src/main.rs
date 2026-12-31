use pdfscalpel::i18n::tr;
use pdfscalpel::tf;
use pdfscalpel::{jobs, pdfops, watermark};
#[cfg(feature = "gui")]
use pdfscalpel::gui;

use anyhow::Result;
use clap::{CommandFactory, FromArgMatches, Parser, Subcommand};
use pdfscalpel::i18n;
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    name = "PdfScalpel",
    version,
    about = tr("PdfScalpel：像手术刀一样精细修改 PDF")
)]
struct Cli {
    /// 界面语言：en / zh-CN / zh-TW / ja / fr / de / ru（默认英文）
    #[arg(long, global = true, value_name = "LANG")]
    lang: Option<String>,
    /// 不带任何子命令时，直接打开图形界面（方便双击运行）
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

// 提前从命令行里找出 `--lang`，这样连 `--help` 也能用选定的语言显示。
fn prescan_lang() -> Option<String> {
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        if a == "--lang" {
            return it.next();
        }
        if let Some(v) = a.strip_prefix("--lang=") {
            return Some(v.to_string());
        }
    }
    None
}

// clap 的说明文字来自文档注释（编译期字面量），这里在解析前按当前语言查表替换。
fn localize_command(mut cmd: clap::Command) -> clap::Command {
    if let Some(about) = cmd.get_about() {
        let s = about.to_string();
        let t = i18n::translated(s.trim());
        if t != s.trim() {
            cmd = cmd.about(t);
        }
    }
    if let Some(about_long) = cmd.get_long_about() {
        let s = about_long.to_string();
        let t = i18n::translated(s.trim());
        if t != s.trim() {
            cmd = cmd.long_about(t);
        }
    }
    cmd = cmd.mut_args(|mut arg| {
        if let Some(h) = arg.get_help() {
            let s = h.to_string();
            let t = i18n::translated(s.trim());
            if t != s.trim() {
                arg = arg.help(t);
            }
        }
        if let Some(h) = arg.get_long_help() {
            let s = h.to_string();
            let t = i18n::translated(s.trim());
            if t != s.trim() {
                arg = arg.long_help(t);
            }
        }
        arg
    });
    cmd.mut_subcommands(localize_command)
}

#[derive(Subcommand)]
enum Cmd {
    /// 查看 PDF 基本信息（页数、尺寸、版本、加密、元数据）
    Info {
        #[arg(required = true, value_name = "PDF")]
        inputs: Vec<PathBuf>,
    },
    /// 结构自检：逐页解码内容流，统计空页与解码失败
    Check {
        #[arg(required = true, value_name = "PDF")]
        inputs: Vec<PathBuf>,
        /// 渲染级自检：用 pdfium 真正渲染每一页，找出空白页/渲染失败页
        #[arg(long)]
        render: bool,
        /// 渲染宽度（像素）
        #[arg(long, default_value_t = 900)]
        width: u32,
        /// 指定 pdfium 动态库路径
        #[arg(long)]
        pdfium: Option<PathBuf>,
    },
    /// 列出实际用到的字体、是否内嵌、首次出现页码
    Fonts {
        #[arg(required = true, value_name = "PDF")]
        inputs: Vec<PathBuf>,
    },
    /// 批量导出/导入 PDF 文件属性
    Meta {
        #[command(subcommand)]
        sub: MetaCmd,
    },
    /// 解密：给出打开口令后另存为不加密文件
    Decrypt {
        #[arg(required = true, value_name = "PDF")]
        inputs: Vec<PathBuf>,
        #[arg(short, long, default_value = "")]
        password: String,
        #[arg(short, long)]
        out: Option<PathBuf>,
    },
    /// 统一页面尺寸（无损：只改页面参数 + 前置变换矩阵）
    Unify {
        #[arg(required = true, value_name = "PDF")]
        inputs: Vec<PathBuf>,
        #[arg(long)]
        width_mm: Option<f32>,
        #[arg(long)]
        height_mm: Option<f32>,
        #[arg(long)]
        size: Option<String>,
        #[arg(short, long)]
        out: Option<PathBuf>,
    },
    /// 裁剪页边（毫米，只改 CropBox）
    Crop {
        #[arg(required = true, value_name = "PDF")]
        inputs: Vec<PathBuf>,
        #[arg(long, default_value_t = 0.0)]
        top_mm: f32,
        #[arg(long, default_value_t = 0.0)]
        bottom_mm: f32,
        #[arg(long, default_value_t = 0.0)]
        left_mm: f32,
        #[arg(long, default_value_t = 0.0)]
        right_mm: f32,
        #[arg(short, long)]
        out: Option<PathBuf>,
    },
    /// 旋转页面
    Rotate {
        #[arg(required = true, value_name = "PDF")]
        inputs: Vec<PathBuf>,
        #[arg(long, default_value_t = 90)]
        deg: i64,
        #[arg(short, long)]
        out: Option<PathBuf>,
    },
    /// 抽取指定页另存
    Extract {
        input: PathBuf,
        #[arg(long)]
        pages: String,
        #[arg(short, long)]
        out: PathBuf,
    },
    /// 拆分：--every N 或 --ranges
    Split {
        input: PathBuf,
        #[arg(long)]
        every: Option<usize>,
        #[arg(long)]
        ranges: Option<String>,
        #[arg(short, long, default_value = ".")]
        outdir: PathBuf,
    },
    /// 合并多个 PDF
    Merge {
        #[arg(required = true, value_name = "PDF")]
        inputs: Vec<PathBuf>,
        #[arg(short, long)]
        out: PathBuf,
    },
    /// 图片批量转 PDF
    #[command(name = "images2pdf")]
    Images2Pdf {
        #[arg(required = true, value_name = "IMG")]
        inputs: Vec<PathBuf>,
        #[arg(short, long)]
        out: PathBuf,
        #[arg(long, default_value_t = 150.0)]
        dpi: f32,
        #[arg(long, default_value = "auto")]
        page: String,
        #[arg(long, default_value_t = 0.0)]
        margin_mm: f32,
    },
    /// 添加文字水印
    Watermark {
        input: PathBuf,
        #[arg(long)]
        text: String,
        #[arg(long, default_value_t = 48.0)]
        size_pt: f32,
        #[arg(long, default_value_t = 45.0)]
        angle: f32,
        #[arg(long, default_value_t = 0.15)]
        opacity: f32,
        #[arg(short, long)]
        out: PathBuf,
    },
    /// 添加页码
    #[command(name = "pagenum")]
    PageNum {
        input: PathBuf,
        #[arg(short, long)]
        out: PathBuf,
        #[arg(long, default_value = "{n} / {total}")]
        format: String,
        #[arg(long, default_value_t = 10.0)]
        size_pt: f32,
        #[arg(long, default_value = "bottom-center")]
        pos: String,
        #[arg(long, default_value_t = 1)]
        start: u32,
        #[arg(long, default_value_t = 24.0)]
        margin_mm: f32,
    },
    /// PDF 转图片（需要 pdfium 动态库）
    #[command(name = "pdf2img", alias = "toimg")]
    Pdf2Img {
        input: PathBuf,
        /// 输出目录
        #[arg(short, long, default_value = ".")]
        outdir: PathBuf,
        /// 目标宽度（像素）
        #[arg(long, default_value_t = 1400)]
        width: u32,
        /// 页码，如 1-3,5；缺省全部
        #[arg(long)]
        pages: Option<String>,
        #[arg(long)]
        pdfium: Option<PathBuf>,
    },
    /// 水印识别与去除
    Wm {
        #[command(subcommand)]
        sub: WmCmd,
    },
    /// 内容流文本：查看与正则替换（威力最大，护栏也最厚）
    Stream {
        #[command(subcommand)]
        sub: StreamCmd,
    },
    /// 导出 PDF 内嵌图像（JPEG/JP2 走原码流，不重编码）
    #[command(name = "images")]
    Images {
        #[command(subcommand)]
        sub: ImagesCmd,
    },
    /// 书签导出/导入，支持用 Excel 批量改
    Bookmarks {
        #[command(subcommand)]
        sub: BookmarksCmd,
    },
    /// 打开图形界面
    #[cfg(feature = "gui")]
    Gui {
        /// 启动时载入的文件或目录
        inputs: Vec<PathBuf>,
        /// 启动就打开的标签页：inspect/viewer/workbench/page/images/meta/watermark/annotate/stream/bookmarks
        #[arg(long)]
        tab: Option<String>,
        /// 启动后立即执行一次水印识别
        #[arg(long)]
        detect: bool,
        /// 无显示环境下的界面自检（不开窗口）
        #[arg(long)]
        selftest: bool,
    },
}

#[derive(Subcommand)]
enum WmCmd {
    /// 识别候选水印
    Detect {
        #[arg(value_name = "PDF")]
        input: PathBuf,
        #[arg(long, default_value_t = 2)]
        min_pages: usize,
    },
    /// 去除水印（默认不删，需显式选择）
    Remove {
        #[arg(value_name = "PDF")]
        input: PathBuf,
        #[arg(short, long)]
        out: PathBuf,
        #[arg(long)]
        min_score: Option<i32>,
        #[arg(long)]
        id: Option<String>,
        #[arg(long)]
        text: Option<String>,
        #[arg(long)]
        include_review: bool,
        #[arg(long)]
        include_logo: bool,
        #[arg(long)]
        interactive: bool,
        #[arg(long)]
        dry_run: bool,
        /// 同时删除所有 Stamp/Watermark 注释（默认保留；误删风险自行确认）
        #[arg(long)]
        remove_annots: bool,
    },
}

#[derive(Subcommand)]
enum StreamCmd {
    /// 导出页面内容流文本，便于看清结构再写正则
    Dump {
        input: PathBuf,
        #[arg(long, default_value = "1-")]
        pages: String,
        #[arg(short, long)]
        out: Option<PathBuf>,
    },
    /// 用正则替换内容流（写新文件，绝不覆盖输入）
    Replace {
        input: PathBuf,
        #[arg(long)]
        pattern: String,
        #[arg(long)]
        with: String,
        /// 页码范围，必须显式给出；确要全文档用 --all
        #[arg(long)]
        pages: Option<String>,
        #[arg(long)]
        all: bool,
        #[arg(short, long)]
        out: PathBuf,
        #[arg(long)]
        dry_run: bool,
        /// 断言总命中数，对不上就中止（防止正则写错批量改坏）
        #[arg(long)]
        expect: Option<usize>,
        /// 允许替换串展开 $1 等分组引用
        #[arg(long)]
        expand: bool,
        #[arg(long, default_value_t = 3)]
        max_preview: usize,
        /// 用 pdfium 渲染替换前后各页并对比墨量
        #[arg(long)]
        render_check: bool,
        #[arg(long, default_value_t = 600)]
        width: u32,
        /// 容忍 --expect 不符（仍不会放宽“不覆盖输入”护栏）
        #[arg(long)]
        force: bool,
    },
}

#[derive(Subcommand)]
enum ImagesCmd {
    /// 导出内嵌图像
    Export {
        input: PathBuf,
        #[arg(short, long, default_value = ".")]
        outdir: PathBuf,
        #[arg(long, default_value = "1-")]
        pages: String,
        /// 只导出像素总数不小于此值的图像
        #[arg(long, default_value_t = 0)]
        min_px: u32,
    },
}

#[derive(Subcommand)]
enum BookmarksCmd {
    /// 导出书签为 TSV
    Export {
        input: PathBuf,
        #[arg(short, long)]
        out: PathBuf,
    },
    /// 从 TSV 写回书签
    Import {
        input: PathBuf,
        #[arg(long)]
        tsv: PathBuf,
        #[arg(short, long)]
        out: PathBuf,
        /// 同时设置打开文件时自动显示书签
        #[arg(long)]
        page_mode: bool,
    },
}

#[derive(Subcommand)]
enum MetaCmd {
    /// 导出属性到 TSV
    Export {
        #[arg(required = true, value_name = "PDF")]
        inputs: Vec<PathBuf>,
        #[arg(short, long)]
        out: PathBuf,
    },
    /// 从 TSV 导入属性
    Import {
        tsv: PathBuf,
        #[arg(short, long)]
        outdir: Option<PathBuf>,
    },
}

fn main() -> Result<()> {
    // 管道提前关闭（例如 `| head`）时按常规行为静默退出，不要 panic。
    // SIGPIPE 是 POSIX 专有，Windows 上没有这个概念，必须按平台隔离。
    #[cfg(unix)]
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }
    let lang_arg = prescan_lang();
    i18n::init_with(lang_arg.as_deref());
    let matches = localize_command(Cli::command()).get_matches();
    let cli = Cli::from_arg_matches(&matches)?;
    let cmd = match cli.cmd {
        Some(c) => c,
        None => {
            #[cfg(feature = "gui")]
            {
                println!("{}", tr("未指定子命令，打开图形界面…（命令行用法见 PdfScalpel --help）"));
                gui::launch(Vec::new(), None, false)?;
                return Ok(());
            }
            #[cfg(not(feature = "gui"))]
            {
                eprintln!("{}", tr("本程序编译时未启用图形界面，请查看 PdfScalpel --help 使用命令行"));
                anyhow::bail!("{}", tr("未启用 gui 特性"));
            }
        }
    };
    match cmd {
        Cmd::Info { inputs } => print!("{}", jobs::run_info(&jobs::expand(&inputs)?)),
        Cmd::Check { inputs, render, width, pdfium } => {
            let files = jobs::expand(&inputs)?;
            if render {
                print!("{}", jobs::run_check_render(&files, width, pdfium.as_deref())?);
            } else {
                print!("{}", jobs::run_check(&files));
            }
        }
        Cmd::Fonts { inputs } => print!("{}", jobs::run_fonts(&jobs::expand(&inputs)?)),
        Cmd::Meta { sub } => match sub {
            MetaCmd::Export { inputs, out } => {
                print!("{}", jobs::run_meta_export(&jobs::expand(&inputs)?, &out)?)
            }
            MetaCmd::Import { tsv, outdir } => {
                print!("{}", jobs::run_meta_import(&tsv, outdir.as_deref())?)
            }
        },
        Cmd::Decrypt { inputs, password, out } => {
            print!("{}", jobs::run_decrypt(&jobs::expand(&inputs)?, &password, out.as_deref())?)
        }
        Cmd::Unify { inputs, width_mm, height_mm, size, out } => {
            print!("{}", jobs::run_unify(&jobs::expand(&inputs)?, width_mm, height_mm, size.as_deref(), out.as_deref())?)
        }
        Cmd::Crop { inputs, top_mm, bottom_mm, left_mm, right_mm, out } => {
            print!("{}", jobs::run_crop(&jobs::expand(&inputs)?, top_mm, bottom_mm, left_mm, right_mm, out.as_deref())?)
        }
        Cmd::Rotate { inputs, deg, out } => {
            print!("{}", jobs::run_rotate(&jobs::expand(&inputs)?, deg, out.as_deref())?)
        }
        Cmd::Extract { input, pages, out } => print!("{}", jobs::run_extract(&input, &pages, &out)?),
        Cmd::Split { input, every, ranges, outdir } => {
            print!("{}", jobs::run_split(&input, every, ranges.as_deref(), &outdir)?)
        }
        Cmd::Merge { inputs, out } => print!("{}", jobs::run_merge(&jobs::expand(&inputs)?, &out)?),
        Cmd::Images2Pdf { inputs, out, dpi, page, margin_mm } => {
            print!("{}", jobs::run_images2pdf(&jobs::expand_images(&inputs)?, &out, dpi, &page, margin_mm)?)
        }
        Cmd::Watermark { input, text, size_pt, angle, opacity, out } => {
            print!("{}", jobs::run_add_watermark(&input, &text, size_pt, angle, opacity, &out)?)
        }
        Cmd::PageNum { input, out, format, size_pt, pos, start, margin_mm } => {
            print!("{}", jobs::run_page_num(&input, &out, &format, size_pt, &pos, start, margin_mm)?)
        }
        Cmd::Pdf2Img {
            input,
            outdir,
            width,
            pages,
            pdfium,
        } => print!(
            "{}",
            jobs::run_pdf2img(&input, &outdir, width, pages.as_deref().unwrap_or("1-"), pdfium.as_deref())?
        ),
        Cmd::Wm { sub } => match sub {
            WmCmd::Detect { input, min_pages } => {
                let doc = pdfops::load(&input)?;
                let total = doc.get_pages().len();
                let cands = watermark::detect(&doc, min_pages)?;
                println!("{}", tf!("文件: {}  页数: {}", input.display(), total));
                print!("{}", jobs::format_candidates(&cands, total));
            }
            WmCmd::Remove {
                input,
                out,
                min_score,
                id,
                text,
                include_review,
                include_logo,
                interactive,
                dry_run,
                remove_annots,
            } => {
                let mut ids: Vec<usize> = Vec::new();
                if let Some(spec) = &id {
                    for part in spec.split(',') {
                        if let Ok(v) = part.trim().parse::<usize>() {
                            ids.push(v);
                        }
                    }
                }
                if interactive {
                    use std::io::{IsTerminal, Write};
                    if !std::io::stdin().is_terminal() {
                        anyhow::bail!("{}", tr("交互选择需要终端；脚本环境请用 --id 指定编号"));
                    }
                    let doc = pdfops::load(&input)?;
                    let total = doc.get_pages().len();
                    let cands = watermark::detect(&doc, 2)?;
                    if cands.is_empty() {
                        println!("{}", tr("没有候选水印"));
                        return Ok(());
                    }
                    println!("{}", tf!("共 {} 个候选，逐条确认（回车默认保留）：", cands.len()));
                    for c in &cands {
                        print!("{}", tf!("  #{} [{}] {} {}/{} 页  {}{} 删除? [y/N] ", c.id, c.role.label(), c.kind.label(), c.pages.len(), total, c.score, if c.text.is_empty() { String::new() } else { format!(" \"{}\"", c.text.chars().take(30).collect::<String>()) }));
                        std::io::stdout().flush()?;
                        let mut line = String::new();
                        std::io::stdin().read_line(&mut line)?;
                        if matches!(line.trim(), "y" | "Y" | "yes") {
                            ids.push(c.id);
                        }
                    }
                }
                if ids.is_empty() && min_score.is_none() && text.is_none() && !remove_annots {
                    let doc = pdfops::load(&input)?;
                    let total = doc.get_pages().len();
                    let cands = watermark::detect(&doc, 2)?;
                    println!("{}", tf!("文件: {}  页数: {}", input.display(), total));
                    print!("{}", jobs::format_candidates(&cands, total));
                    println!("{}", tr("未做任何修改。用 --id 选择编号，或 --text 指定文字；确认可批量再用 --min-score。"));
                    return Ok(());
                }
                print!(
                    "{}",
                    jobs::run_wm_remove(
                        &input,
                        &out,
                        &ids,
                        min_score,
                        text.as_deref(),
                        include_review,
                        include_logo,
                        remove_annots,
                        dry_run
                    )?
                )
            }
        },
        Cmd::Stream { sub } => match sub {
            StreamCmd::Dump { input, pages, out } => {
                print!("{}", jobs::run_stream_dump(&input, &pages, out.as_deref())?)
            }
            StreamCmd::Replace {
                input,
                pattern,
                with,
                pages,
                all,
                out,
                dry_run,
                expect,
                expand,
                max_preview,
                render_check,
                width,
                force,
            } => {
                let spec = if all {
                    "1-".to_string()
                } else {
                    pages.unwrap_or_default()
                };
                if spec.trim().is_empty() {
                    anyhow::bail!("{}", tr("请用 --pages 指定作用范围（如 1-,3-8），确认要处理整个文档再加 --all"));
                }
                print!(
                    "{}",
                    jobs::run_stream_replace(
                        &input,
                        &pattern,
                        &with,
                        &spec,
                        &out,
                        dry_run,
                        expect,
                        expand,
                        max_preview,
                        render_check,
                        width,
                        force,
                    )?
                )
            }
        },
        Cmd::Images { sub } => match sub {
            ImagesCmd::Export { input, outdir, pages, min_px } => {
                print!("{}", jobs::run_images_export(&input, &outdir, &pages, min_px)?)
            }
        },
        Cmd::Bookmarks { sub } => match sub {
            BookmarksCmd::Export { input, out } => print!("{}", jobs::run_bookmarks_export(&input, &out)?),
            BookmarksCmd::Import { input, tsv, out, page_mode } => {
                print!("{}", jobs::run_bookmarks_import(&input, &tsv, &out, page_mode)?)
            }
        },
        #[cfg(feature = "gui")]
        Cmd::Gui { inputs, tab, detect, selftest } => {
            let files = if inputs.is_empty() { Vec::new() } else { jobs::expand(&inputs)? };
            let t = match &tab {
                Some(x) => Some(gui::parse_tab(x).ok_or_else(|| anyhow::anyhow!("{}", tf!("不认识的标签页: {}", x)))?),
                None => None,
            };
            if selftest {
                gui::selftest(files, t, detect)?;
            } else {
                gui::launch(files, t, detect)?;
            }
        }
    }
    Ok(())
}
