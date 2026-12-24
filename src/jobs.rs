//! 具体任务实现。CLI 和图形界面都调用这里，保证两种入口行为一致，
//! 返回值是可直接展示的文本。

use anyhow::{bail, Context, Result};
use lopdf::{Document, Object};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::bookmarks::{self, BmRow};
use crate::meta;
use crate::pdfops::*;
use crate::textops;
use crate::watermark;

pub fn expand(inputs: &[PathBuf]) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    for p in inputs {
        if p.is_dir() {
            let mut v: Vec<PathBuf> = std::fs::read_dir(p)?
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|q| {
                    q.extension()
                        .map(|e| e.eq_ignore_ascii_case("pdf"))
                        .unwrap_or(false)
                })
                .collect();
            v.sort();
            out.extend(v);
        } else {
            out.push(p.clone());
        }
    }
    if out.is_empty() {
        bail!("没有找到 PDF 文件");
    }
    Ok(out)
}

pub fn expand_images(inputs: &[PathBuf]) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    for p in inputs {
        if p.is_dir() {
            let mut v: Vec<PathBuf> = std::fs::read_dir(p)?
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|q| {
                    q.extension()
                        .map(|e| {
                            matches!(
                                e.to_string_lossy().to_ascii_lowercase().as_str(),
                                "jpg" | "jpeg" | "png" | "bmp" | "gif" | "webp"
                            )
                        })
                        .unwrap_or(false)
                })
                .collect();
            v.sort();
            out.extend(v);
        } else {
            out.push(p.clone());
        }
    }
    if out.is_empty() {
        bail!("没有找到图片");
    }
    Ok(out)
}

pub fn dest(input: &Path, out: Option<&Path>, suffix: &str, multi: bool) -> PathBuf {
    let stem = input
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "out".into());
    match out {
        None => input.with_file_name(format!("{stem}{suffix}.pdf")),
        Some(o) => {
            if multi || o.is_dir() {
                std::fs::create_dir_all(o).ok();
                o.join(format!("{stem}{suffix}.pdf"))
            } else {
                o.to_path_buf()
            }
        }
    }
}

pub fn paper(s: &str) -> Option<(f32, f32)> {
    match s.trim().to_ascii_lowercase().as_str() {
        "a4" => Some(A4),
        "a3" => Some(A3),
        "a5" => Some(A5),
        "letter" => Some(LETTER),
        _ => None,
    }
}

fn info_str(doc: &Document, key: &str) -> String {
    let d = match doc.trailer.get(b"Info") {
        Ok(Object::Dictionary(d)) => Some(d),
        Ok(Object::Reference(r)) => doc.get_object(*r).ok().and_then(|o| o.as_dict().ok()),
        _ => None,
    };
    if let Some(d) = d {
        if let Ok(v) = d.get(key.as_bytes()) {
            if let Ok(s) = lopdf::decode_text_string(v) {
                return s.to_string();
            }
        }
    }
    String::new()
}

pub fn run_info(paths: &[PathBuf]) -> String {
    let mut out = String::new();
    for p in paths {
        out.push_str(&format!("文件: {}\n", p.display()));
        let doc = match load(p) {
            Ok(d) => d,
            Err(e) => {
                out.push_str(&format!("  读取失败: {e}\n"));
                continue;
            }
        };
        let pages = doc.get_pages();
        let mut sizes: BTreeMap<String, usize> = BTreeMap::new();
        for (_n, id) in &pages {
            let mb = page_mediabox(&doc, *id);
            let name = paper_name(mb.width(), mb.height());
            let label = if name.is_empty() {
                format!("{:.1}x{:.1}pt", mb.width(), mb.height())
            } else {
                format!("{name} ({:.1}x{:.1}pt)", mb.width(), mb.height())
            };
            *sizes.entry(label).or_insert(0) += 1;
        }
        out.push_str(&format!(
            "  页数: {}  版本: {}  加密: {}\n",
            pages.len(),
            doc.version,
            if doc.is_encrypted() { "是" } else { "否" }
        ));
        for (k, v) in sizes {
            out.push_str(&format!("  尺寸: {k} × {v} 页\n"));
        }
        let title = info_str(&doc, "Title");
        let author = info_str(&doc, "Author");
        if !title.is_empty() {
            out.push_str(&format!("  标题: {title}\n"));
        }
        if !author.is_empty() {
            out.push_str(&format!("  作者: {author}\n"));
        }
    }
    out
}

pub fn run_check(paths: &[PathBuf]) -> String {
    let mut out = String::new();
    for p in paths {
        out.push_str(&format!("文件: {}\n", p.display()));
        let doc = match load(p) {
            Ok(d) => d,
            Err(e) => {
                out.push_str(&format!("  读取失败: {e}\n"));
                continue;
            }
        };
        let pages = doc.get_pages();
        let mut empty = Vec::new();
        let mut bad = Vec::new();
        for (n, id) in &pages {
            match doc.get_page_content(*id) {
                Ok(c) if c.is_empty() => empty.push(*n),
                Ok(_) => {}
                Err(e) => bad.push((*n, e.to_string())),
            }
        }
        let mut stream_err = 0usize;
        for (_oid, obj) in doc.objects.iter() {
            if let Object::Stream(s) = obj {
                if s.dict.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Image".as_slice()) {
                    continue;
                }
                let filter = match s.dict.get(b"Filter") {
                    Ok(Object::Name(n)) => String::from_utf8_lossy(n).to_string(),
                    Ok(Object::Array(a)) => a
                        .iter()
                        .filter_map(|o| o.as_name().ok())
                        .map(|n| String::from_utf8_lossy(n).to_string())
                        .collect::<Vec<_>>()
                        .join("+"),
                    _ => continue,
                };
                if filter.contains("DCT")
                    || filter.contains("JPX")
                    || filter.contains("CCITT")
                    || filter.contains("JBIG2")
                {
                    continue;
                }
                if s.decompressed_content().is_err() {
                    stream_err += 1;
                }
            }
        }
        out.push_str(&format!(
            "  结构: 可解析  页数: {}  空页: {}  内容流解码失败页: {}  流对象解码失败: {}\n",
            pages.len(),
            empty.len(),
            bad.len(),
            stream_err
        ));
        if !empty.is_empty() {
            out.push_str(&format!("  空页页码: {:?}\n", empty));
        }
        for (n, e) in &bad {
            out.push_str(&format!("  第 {n} 页解码失败: {e}\n"));
        }
        if empty.is_empty() && bad.is_empty() && stream_err == 0 {
            out.push_str("  结论: 未发现明显损坏\n");
        }
    }
    out
}

fn dict_ref<'a>(doc: &'a Document, o: &'a Object) -> Option<&'a lopdf::Dictionary> {
    match o {
        Object::Dictionary(d) => Some(d),
        Object::Reference(r) => doc.get_object(*r).ok().and_then(|x| x.as_dict().ok()),
        _ => None,
    }
}

fn font_embedded(doc: &Document, font: &lopdf::Dictionary) -> bool {
    if let Some(d) = font
        .get(b"FontDescriptor")
        .ok()
        .and_then(|o| dict_ref(doc, o))
    {
        if d.has(b"FontFile") || d.has(b"FontFile2") || d.has(b"FontFile3") {
            return true;
        }
    }
    if let Ok(desc) = font.get(b"DescendantFonts") {
        let first = match desc {
            Object::Array(a) => a.first(),
            Object::Reference(r) => doc
                .get_object(*r)
                .ok()
                .and_then(|x| x.as_array().ok())
                .and_then(|a| a.first()),
            _ => None,
        };
        if let Some(d) = first.and_then(|o| dict_ref(doc, o)) {
            return font_embedded(doc, d);
        }
    }
    false
}

pub fn run_fonts(paths: &[PathBuf]) -> String {
    let mut out = String::new();
    for p in paths {
        out.push_str(&format!("文件: {}\n", p.display()));
        let doc = match load(p) {
            Ok(d) => d,
            Err(e) => {
                out.push_str(&format!("  读取失败: {e}\n"));
                continue;
            }
        };
        let mut seen: BTreeMap<String, (u32, bool, String)> = BTreeMap::new();
        for (n, id) in doc.get_pages() {
            match doc.get_page_fonts(id) {
                Ok(fonts) => {
                    for (_name, font) in fonts {
                        let base = font
                            .get(b"BaseFont")
                            .ok()
                            .and_then(|o| match o {
                                Object::Name(nm) => Some(String::from_utf8_lossy(nm).to_string()),
                                _ => None,
                            })
                            .unwrap_or_else(|| "(未命名)".into());
                        let subtype = font
                            .get(b"Subtype")
                            .ok()
                            .and_then(|o| match o {
                                Object::Name(nm) => Some(String::from_utf8_lossy(nm).to_string()),
                                _ => None,
                            })
                            .unwrap_or_default();
                        let embedded = font_embedded(&doc, font);
                        seen.entry(base).or_insert((n, embedded, subtype));
                    }
                }
                Err(_) => {}
            }
        }
        if seen.is_empty() {
            out.push_str("  未发现字体引用（可能是纯图片页）\n");
        }
        for (name, (page, emb, subtype)) in seen {
            out.push_str(&format!(
                "  {name}  [{}]  首次出现: 第 {page} 页  {}\n",
                subtype,
                if emb { "已内嵌" } else { "未内嵌" }
            ));
        }
    }
    out
}

pub fn run_unify(
    paths: &[PathBuf],
    width_mm: Option<f32>,
    height_mm: Option<f32>,
    size: Option<&str>,
    out: Option<&Path>,
) -> Result<String> {
    let mut tw = width_mm.map(|v| v * MM_TO_PT);
    if let Some(s) = size.filter(|s| !s.trim().is_empty()) {
        match paper(s) {
            Some((w, _)) => tw = Some(w),
            None => bail!("不认识的纸张: {s}"),
        }
    }
    if tw.is_none() && height_mm.is_none() {
        bail!("请用纸张或宽高指定目标尺寸");
    }
    let th = height_mm.map(|v| v * MM_TO_PT);
    let multi = paths.len() > 1;
    let mut out_txt = String::new();
    for p in paths {
        let mut doc = load(p)?;
        let n = unify_size(&mut doc, tw, th)?;
        let d = dest(p, out, "_unify", multi);
        crate::safeio::save_pdf(&mut doc, &d)?;
        out_txt.push_str(&format!("{}: {n} 页 -> {}\n", p.display(), d.display()));
    }
    Ok(out_txt)
}

pub fn run_crop(
    paths: &[PathBuf],
    top_mm: f32,
    bottom_mm: f32,
    left_mm: f32,
    right_mm: f32,
    out: Option<&Path>,
) -> Result<String> {
    let multi = paths.len() > 1;
    let mut s = String::new();
    for p in paths {
        let mut doc = load(p)?;
        let n = crop_pages(
            &mut doc,
            top_mm * MM_TO_PT,
            bottom_mm * MM_TO_PT,
            left_mm * MM_TO_PT,
            right_mm * MM_TO_PT,
        )?;
        let d = dest(p, out, "_crop", multi);
        crate::safeio::save_pdf(&mut doc, &d)?;
        s.push_str(&format!("{}: {n} 页 -> {}\n", p.display(), d.display()));
    }
    Ok(s)
}

pub fn run_rotate(paths: &[PathBuf], deg: i64, out: Option<&Path>) -> Result<String> {
    let multi = paths.len() > 1;
    let mut s = String::new();
    for p in paths {
        let mut doc = load(p)?;
        let n = rotate_pages(&mut doc, deg)?;
        let d = dest(p, out, "_rot", multi);
        crate::safeio::save_pdf(&mut doc, &d)?;
        s.push_str(&format!("{}: {n} 页旋转 {deg}° -> {}\n", p.display(), d.display()));
    }
    Ok(s)
}

pub fn run_extract(input: &Path, pages: &str, out: &Path) -> Result<String> {
    let mut doc = load(input)?;
    let total = doc.get_pages().len() as u32;
    let order = parse_ranges(pages, total)?;
    if let Ok(cat) = doc.catalog_mut() {
        cat.remove(b"Outlines");
        cat.remove(b"AcroForm");
    }
    set_page_order(&mut doc, &order)?;
    crate::safeio::save_pdf(&mut doc, out)?;
    Ok(format!("抽取 {} 页 -> {}\n", order.len(), out.display()))
}

pub fn run_split(
    input: &Path,
    every: Option<usize>,
    ranges: Option<&str>,
    outdir: &Path,
) -> Result<String> {
    std::fs::create_dir_all(outdir).ok();
    let base = load(input)?;
    let total = base.get_pages().len() as u32;
    let stem = input
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "out".into());
    let mut groups: Vec<Vec<u32>> = Vec::new();
    if let Some(r) = ranges.filter(|r| !r.trim().is_empty()) {
        for part in r.split(',') {
            let part = part.trim();
            if !part.is_empty() {
                groups.push(parse_ranges(part, total)?);
            }
        }
    } else if let Some(n) = every {
        if n == 0 {
            bail!("每份页数必须大于 0");
        }
        let mut start = 1u32;
        while start <= total {
            let end = (start + n as u32 - 1).min(total);
            groups.push((start..=end).collect());
            start = end + 1;
        }
    } else {
        bail!("请指定每份页数或页码区间");
    }
    let mut s = String::new();
    for g in groups {
        let mut doc = load(input)?;
        if let Ok(cat) = doc.catalog_mut() {
            cat.remove(b"Outlines");
            cat.remove(b"AcroForm");
        }
        set_page_order(&mut doc, &g)?;
        let out = outdir.join(format!("{stem}_p{}-{}.pdf", g[0], g[g.len() - 1]));
        crate::safeio::save_pdf(&mut doc, &out)?;
        s.push_str(&format!("{} 页 -> {}\n", g.len(), out.display()));
    }
    Ok(s)
}

pub fn run_merge(paths: &[PathBuf], out: &Path) -> Result<String> {
    let n = crate::pdfops::merge(paths, out)?;
    Ok(format!("合并 {n} 页 -> {}\n", out.display()))
}

pub fn run_images2pdf(
    paths: &[PathBuf],
    out: &Path,
    dpi: f32,
    page: &str,
    margin_mm: f32,
) -> Result<String> {
    let n = crate::imgpdf::images_to_pdf(paths, out, dpi, page, margin_mm)?;
    Ok(format!("{n} 张图片 -> {}\n", out.display()))
}

pub fn run_add_watermark(
    input: &Path,
    text: &str,
    size: f32,
    angle: f32,
    opacity: f32,
    out: &Path,
) -> Result<String> {
    let mut doc = load(input)?;
    let replaced = textops::watermark(&mut doc, text, size, angle, opacity)?;
    crate::safeio::save_pdf(&mut doc, out)?;
    let mut s = format!("水印已添加 -> {}\n", out.display());
    if replaced > 0 {
        s.push_str(&format!(
            "注意：{replaced} 个非 ASCII 字符被替换为 ?，中文水印需要后续做字体嵌入\n"
        ));
    }
    Ok(s)
}

pub fn run_page_num(
    input: &Path,
    out: &Path,
    format: &str,
    size: f32,
    pos: &str,
    start: u32,
    margin_mm: f32,
) -> Result<String> {
    let mut doc = load(input)?;
    let n = textops::page_numbers(&mut doc, format, size, pos, start, margin_mm * MM_TO_PT)?;
    crate::safeio::save_pdf(&mut doc, out)?;
    Ok(format!("已给 {n} 页添加页码 -> {}\n", out.display()))
}

pub fn run_decrypt(paths: &[PathBuf], password: &str, out: Option<&Path>) -> Result<String> {
    let multi = paths.len() > 1;
    let mut s = String::new();
    for p in paths {
        let mut doc = load(p)?;
        if !doc.is_encrypted() {
            s.push_str(&format!("{}: 未加密，跳过\n", p.display()));
            continue;
        }
        doc.decrypt(password.as_bytes())
            .with_context(|| format!("{} 解密失败（口令不对？）", p.display()))?;
        doc.compress();
        let d = dest(p, out, "_dec", multi);
        crate::safeio::save_pdf(&mut doc, &d)?;
        s.push_str(&format!("{} -> {}\n", p.display(), d.display()));
    }
    Ok(s)
}

pub fn run_meta_export(paths: &[PathBuf], out: &Path) -> Result<String> {
    let n = meta::export(paths, out)?;
    Ok(format!("已导出 {n} 个文件的属性 -> {}\n", out.display()))
}

pub fn run_meta_import(tsv: &Path, outdir: Option<&Path>) -> Result<String> {
    let n = meta::import(tsv, outdir)?;
    Ok(format!("已导入 {n} 个文件的属性\n"))
}

pub fn format_candidates(cands: &[watermark::Candidate], total: usize) -> String {
    let mut s = String::new();
    if cands.is_empty() {
        s.push_str("  未发现跨页重复的水印候选（阈值：至少 2 页）\n");
        return s;
    }
    for c in cands {
        let text = if c.text.is_empty() {
            String::new()
        } else {
            format!("  \"{}\"", c.text.chars().take(40).collect::<String>())
        };
        s.push_str(&format!(
            "  #{:<2} [{}] {}  {}/{} 页  置信度 {}{}\n",
            c.id,
            c.role.label(),
            c.kind.label(),
            c.pages.len(),
            total,
            c.score,
            text
        ));
        s.push_str(&format!(
            "      建议: {}  位置 ({:.0}%, {:.0}%)  面积 {:.1}%  理由: {}\n",
            c.role.advice(),
            c.pos.0 * 100.0,
            c.pos.1 * 100.0,
            c.area * 100.0,
            c.reasons.join("、")
        ));
    }
    s
}

pub fn run_wm_detect(input: &Path) -> Result<(String, Vec<watermark::Candidate>, usize)> {
    let doc = load(input)?;
    let total = doc.get_pages().len();
    let cands = watermark::detect(&doc, 2)?;
    let mut s = format!("文件: {}  页数: {total}\n", input.display());
    s.push_str(&format_candidates(&cands, total));
    if !cands.is_empty() {
        s.push_str("默认不会自动删除，请勾选或指定编号。\n");
    }
    Ok((s, cands, total))
}

#[allow(clippy::too_many_arguments)]
pub fn run_wm_remove(
    input: &Path,
    out: &Path,
    ids: &[usize],
    min_score: Option<i32>,
    text: Option<&str>,
    include_review: bool,
    include_logo: bool,
    remove_annots: bool,
    dry_run: bool,
) -> Result<String> {
    if !dry_run {
        crate::safeio::refuse_overwrite(out, input, "输入 PDF（去除水印是破坏性操作）")?;
    }
    let mut doc = load(input)?;
    let opt = watermark::RemoveOptions {
        min_score,
        ids: if ids.is_empty() { None } else { Some(ids.to_vec()) },
        text: text.map(|s| s.to_string()),
        include_review,
        include_logo,
        remove_annots,
        dry_run,
    };
    let rep = watermark::remove(&mut doc, &opt)?;
    let mut s = String::new();
    if !rep.samples.is_empty() {
        s.push_str(&format!("命中的内容示例: {:?}\n", rep.samples));
    }
    if !rep.kept_pages.is_empty() {
        s.push_str(&format!(
            "警告: 第 {:?} 页去除后会被清空，已跳过这些页\n",
            rep.kept_pages
        ));
    }
    if dry_run {
        s.push_str(&format!(
            "预览（未写文件）: 将处理 {} 页，移除 {} 个绘制块，注释 {} 个\n",
            rep.pages_changed, rep.blocks_removed, rep.annots_removed
        ));
    } else {
        crate::safeio::save_pdf(&mut doc, out)?;
        s.push_str(&format!(
            "已处理 {} 页，移除 {} 个绘制块、{} 个注释 -> {}\n",
            rep.pages_changed,
            rep.blocks_removed,
            rep.annots_removed,
            out.display()
        ));
    }
    Ok(s)
}

// ---------- 渲染类任务（pdfium） ----------

pub fn run_pdf2img(
    input: &Path,
    outdir: &Path,
    width: u32,
    pages: &str,
    lib: Option<&Path>,
) -> Result<String> {
    let eng = crate::render::Engine::open(lib)?;
    std::fs::create_dir_all(outdir)?;
    let doc = eng.load(input)?;
    let total = doc.pages().len() as u32;
    let sel = crate::pdfops::parse_ranges(if pages.trim().is_empty() { "1-" } else { pages }, total)?;
    let stem = input
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "page".into());
    let mut lines = String::new();
    let mut failed = 0usize;
    for p in &sel {
        let out = outdir.join(format!("{stem}_p{p}.png"));
        match eng.render_png(&doc, (*p - 1) as usize, width, &out) {
            Ok(f) => lines.push_str(&format!("第 {p} 页 -> {}\n", f.display())),
            Err(e) => {
                failed += 1;
                lines.push_str(&format!("第 {p} 页渲染失败: {e}\n"));
            }
        }
    }
    Ok(format!(
        "pdfium: {}\n{}共 {} 页，成功 {} 页，失败 {failed} 页\n",
        eng.lib.display(),
        lines,
        sel.len(),
        sel.len() - failed
    ))
}

/// 渲染级自检：真正解码并渲染每一页，找出空白页与渲染失败页。
pub fn run_check_render(paths: &[PathBuf], width: u32, lib: Option<&Path>) -> Result<String> {
    let eng = crate::render::Engine::open(lib)?;
    let mut out = String::new();
    for p in paths {
        out.push_str(&format!("文件: {}\n", p.display()));
        let doc = match eng.load(p) {
            Ok(d) => d,
            Err(e) => {
                out.push_str(&format!("  渲染引擎打不开: {e}\n"));
                continue;
            }
        };
        let total = doc.pages().len();
        let mut blank = Vec::new();
        let mut bad = Vec::new();
        let mut inks: Vec<f32> = Vec::new();
        for (idx, _page) in doc.pages().iter().enumerate() {
            match eng.render_rgba(&doc, idx, width) {
                Ok(img) => {
                    let data = img.as_raw();
                    let (w, h) = (img.width() as usize, img.height() as usize);
                    let mut dark = 0usize;
                    let mut n = 0usize;
                    let mut y = 0usize;
                    while y < h {
                        let mut x = 0usize;
                        while x < w {
                            let i = (y * w + x) * 4;
                            if i + 3 < data.len() && data[i + 3] > 0 {
                                n += 1;
                                let lum = (data[i] as u32 + data[i + 1] as u32 + data[i + 2] as u32) / 3;
                                if lum < 240 {
                                    dark += 1;
                                }
                            }
                            x += 4;
                        }
                        y += 4;
                    }
                    let ink = if n > 0 { dark as f32 / n as f32 } else { 0.0 };
                    inks.push(ink);
                    if ink < 0.0005 {
                        blank.push(idx as u32 + 1);
                    }
                }
                Err(e) => bad.push((idx as u32 + 1, e.to_string())),
            }
        }
        let avg = if inks.is_empty() {
            0.0
        } else {
            inks.iter().sum::<f32>() / inks.len() as f32
        };
        out.push_str(&format!(
            "  渲染自检: {total} 页  渲染失败 {} 页  空白页 {} 页  平均墨量 {:.2}%\n",
            bad.len(),
            blank.len(),
            avg * 100.0
        ));
        if !blank.is_empty() {
            out.push_str(&format!("  空白页（渲染后几乎无墨）: {:?}\n", blank));
        }
        for (n, e) in &bad {
            out.push_str(&format!("  第 {n} 页渲染失败: {e}\n"));
        }
        if blank.is_empty() && bad.is_empty() {
            out.push_str("  结论: 每页都能正常渲染\n");
        }
    }
    Ok(out)
}

// ---------- 内容流 / 图像导出 / 书签：GUI 与 CLI 共用入口 ----------

pub fn run_stream_dump(input: &Path, spec: &str, out: Option<&Path>) -> Result<String> {
    crate::stream::run_dump(input, spec, out)
}

/// 内容流替换。`expect` 为命中数断言，None 表示不断言
pub fn run_stream_replace(
    input: &Path,
    pattern: &str,
    repl: &str,
    spec: &str,
    out: &Path,
    dry_run: bool,
    expect: Option<usize>,
    expand: bool,
    preview: usize,
    render_check: bool,
    width: u32,
    force: bool,
) -> Result<String> {
    crate::stream::run_replace(&crate::stream::ReplaceArgs {
        input,
        pattern,
        repl,
        spec,
        out,
        dry_run,
        expect,
        expand,
        preview,
        render_check,
        width,
        force,
    })
}

pub fn run_images_export(input: &Path, outdir: &Path, spec: &str, min_px: u32) -> Result<String> {
    crate::images_export::run_export(input, outdir, spec, min_px)
}

/// 读入书签表（图形界面编辑的就是这个 Vec）
pub fn load_bookmarks(input: &Path) -> Result<(Vec<BmRow>, u32)> {
    let doc = crate::pdfops::load(input)?;
    let total = doc.get_pages().len() as u32;
    Ok((bookmarks::rows_from_document(&doc), total))
}

pub fn validate_bookmarks(rows: &[BmRow], total_pages: u32) -> Result<()> {
    bookmarks::validate_rows(rows, total_pages)
}

pub fn bookmarks_tsv(rows: &[BmRow]) -> String {
    bookmarks::to_tsv(rows)
}

/// 把编辑后的书签表写到新文件（绝不覆盖输入）
pub fn save_bookmarks(
    input: &Path,
    rows: &[BmRow],
    out: &Path,
    page_mode: bool,
) -> Result<String> {
    crate::safeio::refuse_overwrite(out, input, "输入 PDF（书签重写是破坏性操作）")?;
    let mut doc = crate::pdfops::load(input)?;
    let total = doc.get_pages().len() as u32;
    bookmarks::apply_rows(&mut doc, rows, page_mode)?;
    if let Some(parent) = out.parent() {
        std::fs::create_dir_all(parent).ok();
    }
    crate::safeio::save_pdf(&mut doc, out)?;
    Ok(format!(
        "写入 {} 条书签（共 {total} 页）-> {}（原文件未被改动）\n",
        rows.len(),
        out.display()
    ))
}

pub fn run_bookmarks_export(input: &Path, out: &Path) -> Result<String> {
    bookmarks::run_export(input, out)
}

pub fn run_bookmarks_import(input: &Path, tsv: &Path, out: &Path, page_mode: bool) -> Result<String> {
    bookmarks::run_import(input, tsv, out, page_mode)
}
