//! 文件属性的批量导出/导入（TSV）。
use crate::i18n::tr;
use crate::tf;
use anyhow::{Context, Result};
use lopdf::{Dictionary, Document, Object};
use std::path::{Path, PathBuf};

const HEADER: [&str; 11] = [
    "文件", "页数", "加密", "标题", "作者", "主题", "关键词", "创建者", "生成器", "创建时间",
    "修改时间",
];

fn info_dict<'a>(doc: &'a Document) -> Option<&'a Dictionary> {
    match doc.trailer.get(b"Info") {
        Ok(Object::Dictionary(d)) => Some(d),
        Ok(Object::Reference(r)) => doc.get_object(*r).ok().and_then(|o| o.as_dict().ok()),
        _ => None,
    }
}

fn info_str(doc: &Document, key: &str) -> String {
    if let Some(d) = info_dict(doc) {
        if let Ok(v) = d.get(key.as_bytes()) {
            // PDF 文本串可能是 PDFDocEncoding，也可能是带 BOM 的 UTF-16BE/UTF-8。
            if let Ok(s) = lopdf::decode_text_string(v) {
                return s.replace(['\t', '\n', '\r'], " ");
            }
        }
    }
    String::new()
}

fn set_info(doc: &mut Document, key: &str, val: &str) -> Result<()> {
    // 空字符串也要写入：用户删掉 TSV 里某个字段时应能把旧值清空。
    let value = lopdf::text_string(val);
    let existing = match doc.trailer.get(b"Info") {
        Ok(Object::Reference(r)) => Some(*r),
        _ => None,
    };
    match existing {
        Some(id) => {
            doc.get_dictionary_mut(id)?
                .set(key, value);
        }
        None => {
            let mut d = Dictionary::new();
            d.set(key, value);
            let id = doc.add_object(d);
            doc.trailer.set("Info", Object::Reference(id));
        }
    }
    Ok(())
}

pub fn export(paths: &[PathBuf], out: &Path) -> Result<usize> {
    for p in paths {
        crate::safeio::refuse_overwrite(out, p, tr("输入 PDF（这里要导出的是 TSV 文本）"))?;
    }
    let mut lines = vec![HEADER.join("\t")];
    for p in paths {
        let doc = Document::load(p).with_context(|| tf!("打开 {} 失败", p.display()))?;
        let pages = doc.get_pages().len();
        let enc = if doc.is_encrypted() { "是" } else { "否" };
        let mut row = vec![
            p.display().to_string(),
            pages.to_string(),
            enc.to_string(),
        ];
        for f in [
            "Title",
            "Author",
            "Subject",
            "Keywords",
            "Creator",
            "Producer",
            "CreationDate",
            "ModDate",
        ] {
            row.push(info_str(&doc, f));
        }
        lines.push(row.join("\t"));
    }
    let data = lines.join("\n") + "\n";
    crate::safeio::atomic_write(out, |tmp| {
        std::fs::write(tmp, data.as_bytes())?;
        Ok(())
    })
    .with_context(|| tf!("写入 {} 失败", out.display()))?;
    Ok(lines.len() - 1)
}

pub fn import(tsv: &Path, outdir: Option<&Path>) -> Result<usize> {
    let text = std::fs::read_to_string(tsv)
        .with_context(|| tf!("读取 {} 失败", tsv.display()))?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let keys = [
        "Title",
        "Author",
        "Subject",
        "Keywords",
        "Creator",
        "Producer",
        "CreationDate",
        "ModDate",
    ];
    let mut n = 0;
    for (i, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let cols: Vec<&str> = line.split('\t').collect();
        if i == 0 && cols.first().map(|c| *c == "文件").unwrap_or(false) {
            continue;
        }
        if cols.len() < 3 + keys.len() {
            continue;
        }
        let mut src = PathBuf::from(cols[0]);
        if !src.exists() {
            if let Some(parent) = tsv.parent() {
                let alt = parent.join(cols[0]);
                if alt.exists() {
                    src = alt;
                }
            }
        }
        let mut doc = Document::load(&src)
            .with_context(|| tf!("打开 {} 失败", src.display()))?;
        for (k, idx) in keys.iter().zip(3..) {
            set_info(&mut doc, k, cols[idx].trim())?;
        }
        let stem = src
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "out".into());
        let dest = match outdir {
            Some(d) => {
                std::fs::create_dir_all(d).ok();
                d.join(format!("{stem}.pdf"))
            }
            None => src.with_file_name(format!("{stem}_meta.pdf")),
        };
        crate::safeio::refuse_overwrite(&dest, tsv, tr("TSV 输入文件"))?;
        crate::safeio::save_pdf(&mut doc, &dest)?;
        n += 1;
    }
    Ok(n)
}
