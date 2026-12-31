//! 内容流文本查看与正则替换。
//!
//! 这是全工具威力最大、也最容易把文件改坏的一类操作，所以护栏比别处更厚：
//! 输出必须显式给出且默认拒绝等于输入、支持只预览、支持命中数断言、写完回读校验、
//! 还可以选做渲染级前后对比。正则按**字节**匹配，避免把内容流里的二进制串做
//! 有损 UTF-8 往返而意外损坏。

use crate::i18n::tr;
use crate::tf;
use anyhow::{bail, Context, Result};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream};
use regex::bytes::{NoExpand, Regex};
use std::path::Path;

use crate::pdfops::parse_ranges;

pub struct PageHit {
    pub page: u32,
    pub count: usize,
    pub samples: Vec<String>,
}

/// 把命中的字节片段变成可读文本（不可打印字符转成点号，截断到 90 字符）
fn printable(bytes: &[u8]) -> String {
    let mut s = String::new();
    for &b in bytes {
        if s.chars().count() >= 90 {
            s.push('…');
            break;
        }
        s.push(if b == b'\n' || b == b'\r' {
            ' '
        } else if b.is_ascii_graphic() || b == b' ' {
            b as char
        } else {
            '.'
        });
    }
    s
}

fn targets(doc: &Document, spec: &str) -> Result<Vec<(u32, ObjectId)>> {
    let total = doc.get_pages().len() as u32;
    let sel = parse_ranges(spec, total)?;
    let pages = doc.get_pages();
    Ok(sel
        .into_iter()
        .filter_map(|n| pages.get(&n).copied().map(|id| (n, id)))
        .collect())
}

fn set_page_content(doc: &mut Document, page_id: ObjectId, bytes: &[u8]) -> Result<()> {
    let mut s = Stream::new(Dictionary::new(), bytes.to_vec());
    s.compress().ok();
    let sid = doc.add_object(Object::Stream(s));
    doc.get_dictionary_mut(page_id)?
        .set("Contents", Object::Reference(sid));
    Ok(())
}

fn ink(img: &image::RgbaImage) -> f32 {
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
    if n == 0 {
        0.0
    } else {
        dark as f32 / n as f32
    }
}

pub fn run_dump(input: &Path, spec: &str, out: Option<&Path>) -> Result<String> {
    let doc = Document::load(input).with_context(|| tf!("打开 {} 失败", input.display()))?;
    let mut text = String::new();
    for (n, id) in targets(&doc, spec)? {
        let c = doc.get_page_content(id)?;
        text.push_str(&tf!("===== 第 {} 页  {} 字节 =====\n", n, c.len()));
        text.push_str(&String::from_utf8_lossy(&c));
        text.push('\n');
    }
    match out {
        Some(p) => {
            crate::safeio::refuse_overwrite(p, input, tr("输入 PDF（这里要导出的是内容流文本）"))?;
            crate::safeio::atomic_write(p, |tmp| {
                std::fs::write(tmp, text.as_bytes())?;
                Ok(())
            })
            .with_context(|| tf!("写入 {} 失败", p.display()))?;
            Ok(tf!("内容流文本已写出 -> {}\n", p.display()))
        }
        None => Ok(text),
    }
}

pub struct ReplaceArgs<'a> {
    pub input: &'a Path,
    pub pattern: &'a str,
    pub repl: &'a str,
    pub spec: &'a str,
    pub out: &'a Path,
    pub dry_run: bool,
    pub expect: Option<usize>,
    pub expand: bool,
    pub preview: usize,
    pub render_check: bool,
    pub width: u32,
    pub force: bool,
}

pub fn run_replace(a: &ReplaceArgs) -> Result<String> {
    if a.pattern.trim().is_empty() {
        bail!("{}", tr("--pattern 不能为空"));
    }
    let re = Regex::new(a.pattern)
        .context(tr("正则编译失败（内容流按字节匹配，非 ASCII 请用 \\xNN 写法）"))?;

    // 护栏 1：内容流替换是破坏性操作，无论是否 --force 都不允许覆盖输入文件。
    crate::safeio::refuse_overwrite(a.out, a.input, tr("输入 PDF（内容流替换是破坏性操作）"))?;

    let mut doc = Document::load(a.input).with_context(|| tf!("打开 {} 失败", a.input.display()))?;
    let ts = targets(&doc, a.spec)?;
    let mut hits: Vec<PageHit> = Vec::new();
    let mut new_content: Vec<(u32, ObjectId, Vec<u8>)> = Vec::new();
    let mut total = 0usize;

    for (n, id) in &ts {
        let orig = doc.get_page_content(*id)?;
        let count = re.find_iter(&orig).count();
        if count == 0 {
            continue;
        }
        let replaced = if a.expand {
            re.replace_all(&orig, a.repl.as_bytes()).to_vec()
        } else {
            re.replace_all(&orig, NoExpand(a.repl.as_bytes())).to_vec()
        };
        let samples = re
            .find_iter(&orig)
            .take(a.preview)
            .map(|m| printable(&orig[m.start()..m.end()]))
            .collect();
        total += count;
        hits.push(PageHit {
            page: *n,
            count,
            samples,
        });
        new_content.push((*n, *id, replaced));
    }

    if total == 0 {
        bail!("{}", tr("按给定正则没有匹配到任何内容，未写出任何文件。先用 stream dump 看清内容流再改"));
    }

    let mut rep = String::new();
    rep.push_str(&tf!("输入: {}\n", a.input.display()));
    rep.push_str(&tf!("范围: 第 {} 页起（{}）\n", a.spec, a.spec));
    rep.push_str(&tf!("匹配: 共 {} 处，涉及 {} 页\n", total, hits.len()));
    for h in &hits {
        rep.push_str(&tf!("  第 {} 页 {} 处\n", h.page, h.count));
        for s in &h.samples {
            rep.push_str(&tf!("      命中: {}\n", s));
        }
    }
    rep.push_str(if a.expand {
        tr("替换串会展开 $1 这类分组引用\n")
    } else {
        tr("替换串按字面处理（不展开 $1），需要分组引用请加 --expand\n")
    });

    // 护栏 2：命中数断言，防止正则写错就批量破坏
    if let Some(e) = a.expect {
        if e != total && !a.force {
            bail!("{}", tf!("命中 {} 处与 --expect {} 不符，判定正则可能写错，已中止且未写出文件（确认无误可加 --force）", total, e));
        }
    }

    if a.dry_run {
        rep.push_str(&tf!("预览模式: 未写出文件（目标路径本应是 {}）\n", a.out.display()));
        return Ok(rep);
    }

    for (_n, id, bytes) in &new_content {
        set_page_content(&mut doc, *id, bytes)?;
    }
    if let Some(parent) = a.out.parent() {
        std::fs::create_dir_all(parent).ok();
    }
    crate::safeio::save_pdf(&mut doc, a.out)?;
    rep.push_str(&tf!("已写出新文件 -> {}（原文件未被改动）\n", a.out.display()));

    // 护栏 3：回读校验
    let chk = Document::load(a.out)
        .with_context(|| tr("回读输出文件失败：替换很可能破坏了结构，请不要使用该文件"))?;
    let mut residual = 0usize;
    for (_n, id, _) in &new_content {
        if let Ok(c) = chk.get_page_content(*id) {
            residual += re.find_iter(&c).count();
        }
    }
    if residual > 0 {
        rep.push_str(&tf!("校验: 输出中仍有 {} 处匹配（可能跨流或嵌套写法，需人工确认）\n", residual));
    } else {
        rep.push_str(tr("校验: 输出文件可正常解析，且同一正则不再命中\n"));
    }

    // 护栏 4：可选渲染前后对比
    if a.render_check {
        match crate::render::Engine::open(None) {
            Ok(eng) => {
                rep.push_str(tr("渲染对比:\n"));
                let db = eng.load(a.input)?;
                let df = eng.load(a.out)?;
                for (n, _id, _) in &new_content {
                    let b = eng.render_rgba(&db, (*n - 1) as usize, a.width).map(|i| ink(&i));
                    let f = eng.render_rgba(&df, (*n - 1) as usize, a.width).map(|i| ink(&i));
                    match (b, f) {
                        (Ok(x), Ok(y)) => rep.push_str(&tf!("  第 {} 页墨量 {}% -> {}%\n", n, format!("{:.2}", x * 100.0), format!("{:.2}", y * 100.0))),
                        _ => rep.push_str(&tf!("  第 {} 页渲染失败，请人工核对\n", n)),
                    }
                }
            }
            Err(e) => rep.push_str(&tf!("渲染对比跳过: {}\n", e)),
        }
    }
    rep.push_str(tr("提醒: 本命令只改内容流文本。若替换改变了绘制语义，请以预览为准。\n"));
    Ok(rep)
}


#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use lopdf::{Dictionary, Stream as LStream};
    use std::sync::atomic::{AtomicUsize, Ordering};

    static CNT: AtomicUsize = AtomicUsize::new(0);

    fn tmp_path(prefix: &str) -> PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "pdfscalpel_{}_{}_{}.pdf",
            prefix,
            std::process::id(),
            CNT.fetch_add(1, Ordering::Relaxed)
        ));
        p
    }

    fn fixture_pdf(contents: &[&str]) -> PathBuf {
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let mut kids = Vec::new();
        for c in contents {
            let cid = doc.add_object(LStream::new(Dictionary::new(), c.as_bytes().to_vec()));
            let mut d = Dictionary::new();
            d.set("Type", Object::Name(b"Page".to_vec()));
            d.set("Parent", Object::Reference(pages_id));
            d.set("MediaBox", Object::Array(vec![
                Object::Integer(0), Object::Integer(0), Object::Integer(600), Object::Integer(800)]));
            d.set("Contents", Object::Reference(cid));
            kids.push(Object::Reference(doc.add_object(Object::Dictionary(d))));
        }
        let mut pd = Dictionary::new();
        pd.set("Type", Object::Name(b"Pages".to_vec()));
        pd.set("Kids", Object::Array(kids));
        pd.set("Count", Object::Integer(contents.len() as i64));
        doc.objects.insert(pages_id, Object::Dictionary(pd));
        let mut cat = Dictionary::new();
        cat.set("Type", Object::Name(b"Catalog".to_vec()));
        cat.set("Pages", Object::Reference(pages_id));
        let cat_id = doc.add_object(cat);
        doc.trailer.set("Root", Object::Reference(cat_id));
        let p = tmp_path("streamfix");
        doc.save(&p).unwrap();
        p
    }

    fn args<'a>(input: &'a Path, out: &'a Path, expect: Option<usize>) -> ReplaceArgs<'a> {
        ReplaceArgs {
            input,
            pattern: r"\(CONFIDENTIAL\)",
            repl: "(CLEARED)",
            spec: "1-",
            out,
            dry_run: false,
            expect,
            expand: false,
            preview: 3,
            render_check: false,
            width: 500,
            force: false,
        }
    }

    /// 护栏：命中数与断言不符时，必须中止且不产出文件
    #[test]
    fn expect_mismatch_writes_nothing() {
        let _ = crate::i18n::set_lang(crate::i18n::Lang::ZhHans);
        let input = fixture_pdf(&["BT (CONFIDENTIAL) Tj ET", "BT (body) Tj ET"]);
        let out = tmp_path("mismatch");
        let _ = std::fs::remove_file(&out);
        let e = run_replace(&args(&input, &out, Some(99))).unwrap_err().to_string();
        assert!(e.contains("不符"), "错误信息应说明命中数不符: {e}");
        assert!(!out.exists(), "断言失败却仍然写出了文件");
        let _ = std::fs::remove_file(input);
    }

    /// 护栏：命中数相符时写新文件，且原文件字节保持不变
    #[test]
    fn expect_match_writes_new_file_and_leaves_input_bytes() {
        let input = fixture_pdf(&["BT (CONFIDENTIAL) Tj ET", "BT (body) Tj ET"]);
        let before = std::fs::read(&input).unwrap();
        let out = tmp_path("matched");
        let rep = run_replace(&args(&input, &out, Some(1))).unwrap();
        assert!(out.exists(), "应当写出新文件");
        assert_eq!(before, std::fs::read(&input).unwrap(), "输入文件被改动了");
        assert!(rep.contains("校验"), "报告缺少回读校验结论: {rep}");
        let _ = std::fs::remove_file(input);
        let _ = std::fs::remove_file(out);
    }

    /// 替换后同一正则不应再命中
    #[test]
    fn replaced_pattern_no_longer_matches() {
        let input = fixture_pdf(&["BT (CONFIDENTIAL) Tj ET"]);
        let out = tmp_path("residual");
        let rep = run_replace(&args(&input, &out, Some(1))).unwrap();
        assert!(rep.contains("不再命中"), "输出里仍有残留: {rep}");
        let _ = std::fs::remove_file(input);
        let _ = std::fs::remove_file(out);
    }

    /// 护栏：输出与输入同路径必须被拒绝
    #[test]
    fn refuses_to_overwrite_input() {
        let _ = crate::i18n::set_lang(crate::i18n::Lang::ZhHans);
        let input = fixture_pdf(&["BT (CONFIDENTIAL) Tj ET"]);
        let e = run_replace(&args(&input, &input, None)).unwrap_err().to_string();
        assert!(e.contains("覆盖"), "应拒绝覆盖输入: {e}");
        let _ = std::fs::remove_file(input);
    }
}
