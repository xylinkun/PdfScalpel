//! 书签（大纲）的读入、校验、写回，以及命令行导出/导入。
//!
//! `rows_from_*` / `validate_rows` / `apply_rows` 是给 CLI 与图形界面共用的底层函数，
//! 界面里的可编辑表格只操作 `Vec<BmRow>`，保存时走同一个 `apply_rows`，
//! 因此不存在"界面上能改、命令行做不到"的情况。

use crate::i18n::tr;
use crate::tf;
use anyhow::{bail, Context, Result};
use lopdf::{Dictionary, Document, Object, ObjectId, StringFormat};
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Debug, Clone)]
pub struct BmRow {
    pub level: usize,
    pub title: String,
    pub page: Option<u32>,
    pub collapse: bool,
}

fn decode_string(o: &Object) -> String {
    if let Object::String(b, _) = o {
        // PDFDocEncoding、UTF-16BE BOM、UTF-8 BOM 都交给 lopdf 的标准解码。
        return lopdf::decode_text_string(o)
            .unwrap_or_else(|_| String::from_utf8_lossy(b).to_string());
    }
    String::new()
}

/// 标题统一按 UTF-16BE + BOM 写出，避免中日韩标题在不同阅读器下乱码
fn encode_title(s: &str) -> Object {
    let mut v = vec![0xFEu8, 0xFFu8];
    for u in s.encode_utf16() {
        v.push((u >> 8) as u8);
        v.push(u as u8);
    }
    Object::String(v, StringFormat::Hexadecimal)
}

fn page_map(doc: &Document) -> BTreeMap<ObjectId, u32> {
    doc.get_pages().into_iter().map(|(n, id)| (id, n)).collect()
}

fn deref<'a>(doc: &'a Document, o: &'a Object) -> &'a Object {
    match o {
        Object::Reference(r) => doc.get_object(*r).unwrap_or(o),
        other => other,
    }
}

fn destination_page(
    doc: &Document,
    dest: &Object,
    map: &BTreeMap<ObjectId, u32>,
) -> Option<u32> {
    match deref(doc, dest) {
        Object::Array(a) => a
            .first()
            .and_then(|x| x.as_reference().ok())
            .and_then(|r| map.get(&r).copied()),
        // 也接受直接或间接的 goal dictionary << /D [...] >>。
        Object::Dictionary(d) => d
            .get(b"D")
            .ok()
            .and_then(|o| destination_page(doc, o, map)),
        _ => None,
    }
}

fn dest_page(doc: &Document, d: &Dictionary, map: &BTreeMap<ObjectId, u32>) -> Option<u32> {
    if let Ok(dest) = d.get(b"Dest") {
        if let Some(n) = destination_page(doc, dest, map) {
            return Some(n);
        }
    }
    if let Ok(a) = d.get(b"A") {
        if let Ok(ad) = deref(doc, a).as_dict() {
            if let Ok(dest) = ad.get(b"D") {
                return destination_page(doc, dest, map);
            }
        }
    }
    None
}

fn walk(doc: &Document, item: ObjectId, depth: usize, map: &BTreeMap<ObjectId, u32>, rows: &mut Vec<BmRow>) {
    if depth > 64 {
        return; // 防止畸形/成环的大纲把调用栈打爆
    }
    let mut cur: Option<ObjectId> = Some(item);
    let mut guard = 0usize;
    while let Some(id) = cur {
        guard += 1;
        if guard > 5000 {
            break;
        }
        let Ok(d) = doc.get_dictionary(id) else { break };
        let title = d.get(b"Title").map(decode_string).unwrap_or_default();
        let count = d.get(b"Count").ok().and_then(|o| o.as_i64().ok()).unwrap_or(1);
        let first = d.get(b"First").ok().and_then(|o| o.as_reference().ok());
        rows.push(BmRow {
            level: depth,
            title: title.replace(['\t', '\n', '\r'], " "),
            page: dest_page(doc, d, map),
            // 折叠只对"有子项"的条目有意义，否则导出的表会自相矛盾
            collapse: count < 0 && first.is_some(),
        });
        if let Some(first) = first {
            walk(doc, first, depth + 1, map, rows);
        }
        cur = d.get(b"Next").ok().and_then(|o| o.as_reference().ok());
    }
}

/// 从已打开的文档读出书签行
pub fn rows_from_document(doc: &Document) -> Vec<BmRow> {
    let map = page_map(doc);
    let mut rows: Vec<BmRow> = Vec::new();
    if let Ok(root) = doc.catalog().and_then(|c| c.get(b"Outlines")).and_then(|o| o.as_reference()) {
        if let Ok(rd) = doc.get_dictionary(root) {
            if let Ok(first) = rd.get(b"First").and_then(|o| o.as_reference()) {
                walk(doc, first, 1, &map, &mut rows);
            }
        }
    }
    rows
}

/// 从文件读书签行
pub fn rows_from_file(path: &Path) -> Result<Vec<BmRow>> {
    let doc = Document::load(path).with_context(|| tf!("打开 {} 失败", path.display()))?;
    Ok(rows_from_document(&doc))
}

/// 校验书签表：非空、从一级开始、不跳级、页码不越界
pub fn validate_rows(rows: &[BmRow], total_pages: u32) -> Result<()> {
    if rows.is_empty() {
        bail!("{}", tr("书签表为空"));
    }
    if rows[0].level != 1 {
        bail!("{}", tf!("第一行书签的层级必须是 1，当前是 {}", rows[0].level));
    }
    for (i, r) in rows.iter().enumerate() {
        if r.title.trim().is_empty() {
            bail!("{}", tf!("第 {} 行标题为空", i + 1));
        }
        if let Some(p) = r.page {
            if p == 0 || p > total_pages {
                bail!("{}", tf!("书签「{}」指向第 {} 页，超出范围（共 {} 页）", r.title, p, total_pages));
            }
        }
    }
    for w in rows.windows(2) {
        if w[1].level > w[0].level + 1 {
            bail!("{}", tf!("层级不能跳级：第 {} 行是第 {} 级，第 {} 行却是第 {} 级", w[0].title, w[0].level, w[1].title, w[1].level));
        }
    }
    Ok(())
}

fn link(doc: &mut Document, parent: ObjectId, kids: &[ObjectId], collapse: bool) -> Result<()> {
    for (i, k) in kids.iter().enumerate() {
        let kd = doc.get_dictionary_mut(*k)?;
        kd.set("Parent", Object::Reference(parent));
        if i > 0 {
            kd.set("Prev", Object::Reference(kids[i - 1]));
        }
        if i + 1 < kids.len() {
            kd.set("Next", Object::Reference(kids[i + 1]));
        }
    }
    let n = kids.len() as i64;
    let pd = doc.get_dictionary_mut(parent)?;
    pd.set("First", Object::Reference(kids[0]));
    pd.set("Last", Object::Reference(kids[kids.len() - 1]));
    pd.set("Count", Object::Integer(if collapse { -n } else { n }));
    Ok(())
}

/// 重算 `/Count`：打开时是“所有层级可见后代总数”，关闭时为负数（绝对值等于重新打开后可见的数量）。
fn refresh_outline_counts(doc: &mut Document, id: ObjectId) -> Result<i64> {
    let (children, was_open) = {
        let d = doc.get_dictionary(id)?;
        let was_open = d
            .get(b"Count")
            .ok()
            .and_then(|o| o.as_i64().ok())
            .map_or(true, |n| n >= 0);
        let mut children = Vec::new();
        if let Ok(first) = d.get(b"First").and_then(|o| o.as_reference()) {
            let mut cur = Some(first);
            let mut guard = 0usize;
            while let Some(cid) = cur {
                if guard > 10000 || children.contains(&cid) {
                    break;
                }
                children.push(cid);
                guard += 1;
                cur = doc
                    .get_dictionary(cid)
                    .ok()
                    .and_then(|cd| cd.get(b"Next").ok())
                    .and_then(|o| o.as_reference().ok());
            }
        }
        (children, was_open)
    };
    let mut visible = 0i64;
    for cid in children {
        let child_open = doc
            .get_dictionary(cid)
            .ok()
            .and_then(|cd| cd.get(b"Count").ok())
            .and_then(|o| o.as_i64().ok())
            .map_or(true, |n| n >= 0);
        let sub = refresh_outline_counts(doc, cid)?;
        visible += 1 + if child_open { sub } else { 0 };
    }
    let d = doc.get_dictionary_mut(id)?;
    if d.has(b"First") {
        d.set("Count", Object::Integer(if was_open { visible } else { -visible }));
    }
    Ok(visible)
}

/// 按层级递归建节点，返回（本层节点、消费到的下一个下标）
fn build(
    doc: &mut Document,
    rows: &[BmRow],
    start: usize,
    level: usize,
    pages: &BTreeMap<u32, ObjectId>,
) -> Result<(Vec<ObjectId>, usize)> {
    let mut kids: Vec<ObjectId> = Vec::new();
    let mut i = start;
    while i < rows.len() && rows[i].level >= level {
        if rows[i].level > level {
            bail!("{}", tf!("层级异常：期待第 {} 级，遇到「{}」的第 {} 级", level, rows[i].title, rows[i].level));
        }
        let mut d = Dictionary::new();
        d.set("Title", encode_title(&rows[i].title));
        if let Some(p) = rows[i].page {
            if let Some(&pid) = pages.get(&p) {
                d.set(
                    "Dest",
                    Object::Array(vec![Object::Reference(pid), Object::Name(b"Fit".to_vec())]),
                );
            }
        }
        let id = doc.add_object(Object::Dictionary(d));
        let collapse = rows[i].collapse;
        kids.push(id);
        i += 1;
        if i < rows.len() && rows[i].level == level + 1 {
            let (sub, next) = build(doc, rows, i, level + 1, pages)?;
            link(doc, id, &sub, collapse)?;
            i = next;
        }
    }
    Ok((kids, i))
}

/// 用书签表替换文档里的书签树（就地改文档，由调用方决定存到哪里）
pub fn apply_rows(doc: &mut Document, rows: &[BmRow], set_page_mode: bool) -> Result<usize> {
    let pages: BTreeMap<u32, ObjectId> = doc.get_pages().into_iter().collect();
    let total = pages.keys().max().copied().unwrap_or(0);
    validate_rows(rows, total)?;

    let (top, used) = build(doc, rows, 0, 1, &pages)?;
    if used != rows.len() {
        bail!("{}", tf!("书签解析未消费完，剩余 {} 行", rows.len() - used));
    }
    let mut od = Dictionary::new();
    od.set("Type", Object::Name(b"Outlines".to_vec()));
    od.set("Title", encode_title(tr("书签")));
    let oid = doc.add_object(Object::Dictionary(od));
    link(doc, oid, &top, false)?;
    refresh_outline_counts(doc, oid)?;
    doc.catalog_mut()?.set("Outlines", Object::Reference(oid));
    if set_page_mode {
        doc.catalog_mut()?.set("PageMode", Object::Name(b"UseOutlines".to_vec()));
    }
    Ok(rows.len())
}

pub fn to_tsv(rows: &[BmRow]) -> String {
    let mut lines = vec!["序号\t层级\t标题\t页码\t折叠".to_string()];
    for (i, r) in rows.iter().enumerate() {
        lines.push(format!(
            "{}\t{}\t{}\t{}\t{}",
            i + 1,
            r.level,
            r.title,
            r.page.map(|p| p.to_string()).unwrap_or_default(),
            if r.collapse { "是" } else { "否" }
        ));
    }
    lines.join("\n") + "\n"
}

fn parse_tsv(path: &Path) -> Result<Vec<BmRow>> {
    let text = std::fs::read_to_string(path).with_context(|| tf!("读取 {} 失败", path.display()))?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let mut rows = Vec::new();
    for (i, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let c: Vec<&str> = line.split('\t').collect();
        if i == 0 && c[0].trim() == "序号" {
            continue;
        }
        if c.len() < 3 {
            continue;
        }
        let level: usize = c[1].trim().parse().with_context(|| tf!("第 {} 行层级不是数字", i + 1))?;
        let title = c[2].trim().to_string();
        let page = if c.len() > 3 && !c[3].trim().is_empty() {
            Some(
                c[3].trim()
                    .parse::<u32>()
                    .with_context(|| tf!("第 {} 行页码不是数字: {}", i + 1, c[3]))?,
            )
        } else {
            None
        };
        let collapse = c.get(4).map(|x| x.trim() == "是").unwrap_or(false);
        rows.push(BmRow { level, title, page, collapse });
    }
    Ok(rows)
}

fn refuse_overwrite(input: &Path, out: &Path) -> Result<()> {
    crate::safeio::refuse_overwrite(out, input, tr("输入 PDF（书签重写是破坏性操作）"))
}

pub fn run_export(input: &Path, out: &Path) -> Result<String> {
    crate::safeio::refuse_overwrite(out, input, tr("输入 PDF（这里要导出的是书签 TSV）"))?;
    let doc = Document::load(input).with_context(|| tf!("打开 {} 失败", input.display()))?;
    let rows = rows_from_document(&doc);
    let data = to_tsv(&rows);
    crate::safeio::atomic_write(out, |tmp| {
        std::fs::write(tmp, data.as_bytes())?;
        Ok(())
    })
    .with_context(|| tf!("写入 {} 失败", out.display()))?;
    Ok(if rows.is_empty() {
        tf!("该文件没有书签，已写出仅含表头的 {}\n", out.display())
    } else {
        tf!("导出 {} 条书签 -> {}（用 Excel 改完再用 bookmarks import 写回）\n", rows.len(), out.display())
    })
}

pub fn run_import(input: &Path, tsv: &Path, out: &Path, set_page_mode: bool) -> Result<String> {
    refuse_overwrite(input, out)?;
    crate::safeio::refuse_overwrite(out, tsv, tr("TSV 输入文件"))?;
    let rows = parse_tsv(tsv)?;
    let mut doc = Document::load(input).with_context(|| tf!("打开 {} 失败", input.display()))?;
    let total = doc.get_pages().len() as u32;
    let top = {
        let mut depth1 = 0usize;
        for r in &rows {
            if r.level == 1 {
                depth1 += 1;
            }
        }
        depth1
    };
    apply_rows(&mut doc, &rows, set_page_mode)?;
    if let Some(parent) = out.parent() {
        std::fs::create_dir_all(parent).ok();
    }
    crate::safeio::save_pdf(&mut doc, out)?;
    Ok(tf!("写入 {} 条书签（{} 个顶层，原文档共 {} 页）-> {}（原文件未被改动）\n", rows.len(), top, total, out.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use lopdf::{Dictionary, Stream};
    use std::sync::atomic::{AtomicUsize, Ordering};

    static CNT: AtomicUsize = AtomicUsize::new(0);

    pub(crate) fn tmp_path(prefix: &str) -> PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "pdfscalpel_{}_{}_{}.pdf",
            prefix,
            std::process::id(),
            CNT.fetch_add(1, Ordering::Relaxed)
        ));
        p
    }

    /// 现场造一个 n 页的小 PDF，不依赖仓库里的测试样张
    pub(crate) fn fixture_pdf(pages: usize) -> PathBuf {
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let mut kids = Vec::new();
        for _ in 0..pages {
            let cid = doc.add_object(Stream::new(Dictionary::new(), b"BT (x) Tj ET".to_vec()));
            let mut d = Dictionary::new();
            d.set("Type", Object::Name(b"Page".to_vec()));
            d.set("Parent", Object::Reference(pages_id));
            d.set(
                "MediaBox",
                Object::Array(vec![
                    Object::Integer(0),
                    Object::Integer(0),
                    Object::Integer(600),
                    Object::Integer(800),
                ]),
            );
            d.set("Contents", Object::Reference(cid));
            let pid = doc.add_object(Object::Dictionary(d));
            kids.push(Object::Reference(pid));
        }
        let mut pd = Dictionary::new();
        pd.set("Type", Object::Name(b"Pages".to_vec()));
        pd.set("Kids", Object::Array(kids));
        pd.set("Count", Object::Integer(pages as i64));
        doc.objects.insert(pages_id, Object::Dictionary(pd));
        let mut cat = Dictionary::new();
        cat.set("Type", Object::Name(b"Catalog".to_vec()));
        cat.set("Pages", Object::Reference(pages_id));
        let cat_id = doc.add_object(cat);
        doc.trailer.set("Root", Object::Reference(cat_id));
        let path = tmp_path("fixture");
        doc.save(&path).unwrap();
        path
    }

    fn row(level: usize, title: &str, page: Option<u32>, collapse: bool) -> BmRow {
        BmRow {
            level,
            title: title.into(),
            page,
            collapse,
        }
    }

    /// 新 API：写入后再读回，标题/层级/页码必须逐项一致
    #[test]
    fn bookmarks_roundtrip_preserves_rows() {
        let src = fixture_pdf(3);
        let rows = vec![
            row(1, "第一章 概述", Some(1), true),
            row(2, "1.1 背景", Some(1), false),
            row(2, "1.2 范围", Some(2), false),
            row(1, "第二章 方法", Some(2), false),
            row(1, "附录", Some(3), false),
        ];
        let out = tmp_path("rt");
        let mut doc = Document::load(&src).unwrap();
        apply_rows(&mut doc, &rows, false).unwrap();
        doc.save(&out).unwrap();

        let back = rows_from_file(&out).unwrap();
        assert_eq!(back.len(), rows.len(), "条数不一致");
        for (a, b) in rows.iter().zip(&back) {
            assert_eq!(a.level, b.level, "层级不一致: {}", a.title);
            assert_eq!(a.title, b.title, "标题不一致");
            assert_eq!(a.page, b.page, "页码不一致: {}", a.title);
        }
        // 折叠：有子项的第一条应保持"是"
        assert!(back[0].collapse, "有子项条目的折叠位丢失");
        let _ = std::fs::remove_file(src);
        let _ = std::fs::remove_file(out);
    }

    /// 新 API：层级不能跳级
    #[test]
    fn validate_rejects_level_skip() {
        let _ = crate::i18n::set_lang(crate::i18n::Lang::ZhHans);
        let rows = vec![row(1, "a", Some(1), false), row(3, "b", Some(1), false)];
        let e = validate_rows(&rows, 3).unwrap_err().to_string();
        assert!(e.contains("跳级") || e.contains("层级"), "错误信息没说到层级: {e}");
    }

    /// 新 API：页码越界必须被拒绝
    #[test]
    fn validate_rejects_out_of_range_page() {
        let _ = crate::i18n::set_lang(crate::i18n::Lang::ZhHans);
        let rows = vec![row(1, "a", Some(9), false)];
        let e = validate_rows(&rows, 3).unwrap_err().to_string();
        assert!(e.contains("页"), "错误信息没说到页码: {e}");
    }

    /// 回归：没有子项的条目谈不上折叠，往返后不能变成"是"
    #[test]
    fn leaf_collapse_flag_stays_false_after_roundtrip() {
        let src = fixture_pdf(2);
        let rows = vec![row(1, "有子项", Some(1), true), row(2, "叶子", Some(1), false)];
        let out = tmp_path("leaf");
        let mut doc = Document::load(&src).unwrap();
        apply_rows(&mut doc, &rows, false).unwrap();
        doc.save(&out).unwrap();
        let back = rows_from_file(&out).unwrap();
        assert!(!back[1].collapse, "无子项条目被标成折叠，往返不自洽");
        let _ = std::fs::remove_file(src);
        let _ = std::fs::remove_file(out);
    }
}
