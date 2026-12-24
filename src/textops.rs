//! 叠加类操作：文字水印、页码。只做内容流追加，不触碰原有页面内容。

use anyhow::Result;
use lopdf::{Dictionary, Document, Object, ObjectId};
use crate::pdfops::{append_content, page_cropbox, page_rotate};

fn base_font() -> Dictionary {
    let mut d = Dictionary::new();
    d.set("Type", Object::Name(b"Font".to_vec()));
    d.set("Subtype", Object::Name(b"Type1".to_vec()));
    d.set("BaseFont", Object::Name(b"Helvetica".to_vec()));
    d.set("Encoding", Object::Name(b"WinAnsiEncoding".to_vec()));
    d
}

fn add_resource(
    doc: &mut Document,
    page_id: ObjectId,
    cat: &str,
    base_name: &str,
    val: Object,
) -> Result<String> {
    // 页面可以继承父节点的 Resources；直接用页级空字典会覆盖掉原有字体/XObject。
    let mut res = match crate::pdfops::inherited(doc, page_id, b"Resources") {
        Some(Object::Dictionary(d)) => d,
        Some(Object::Reference(r)) => doc.get_dictionary(r)?.clone(),
        _ => Dictionary::new(),
    };
    let mut sub = match res.get(cat.as_bytes()) {
        Ok(Object::Dictionary(d)) => d.clone(),
        Ok(Object::Reference(r)) => doc.get_dictionary(*r)?.clone(),
        _ => Dictionary::new(),
    };
    let mut name = base_name.to_string();
    let mut suffix = 1;
    while sub.has(name.as_bytes()) {
        name = format!("{base_name}{suffix}");
        suffix += 1;
    }
    sub.set(name.as_str(), val);
    res.set(cat, Object::Dictionary(sub));
    doc.get_dictionary_mut(page_id)?
        .set("Resources", Object::Dictionary(res));
    Ok(name)
}

/// PDF 字符串转义，并把非 ASCII 字符替换为 '?'，返回 (转义串, 被替换字符数)
fn escape(text: &str) -> (String, usize) {
    let mut out = String::new();
    let mut replaced = 0usize;
    for ch in text.chars() {
        match ch {
            '(' => out.push_str("\\("),
            ')' => out.push_str("\\)"),
            '\\' => out.push_str("\\\\"),
            c if c.is_ascii() => out.push(c),
            _ => {
                out.push('?');
                replaced += 1;
            }
        }
    }
    (out, replaced)
}

/// 居中倾斜文字水印。返回被替换的非 ASCII 字符数。
pub fn watermark(
    doc: &mut Document,
    text: &str,
    size: f32,
    angle: f32,
    opacity: f32,
) -> Result<usize> {
    let (escaped, replaced) = escape(text);
    let font_id = doc.add_object(base_font());

    let mut gs = Dictionary::new();
    gs.set("Type", Object::Name(b"ExtGState".to_vec()));
    gs.set("ca", Object::Real(opacity));
    gs.set("CA", Object::Real(opacity));
    let gs_id = doc.add_object(gs);

    let pages: Vec<ObjectId> = doc.get_pages().into_values().collect();
    for pid in pages {
        let font_name = add_resource(doc, pid, "Font", "Fwm", Object::Reference(font_id))?;
        let gs_name = add_resource(doc, pid, "ExtGState", "GSwm", Object::Reference(gs_id))?;

        let b = page_cropbox(doc, pid);
        let (cx, cy) = ((b.x0 + b.x1) / 2.0, (b.y0 + b.y1) / 2.0);
        let rad = angle.to_radians();
        let (c, s) = (rad.cos(), rad.sin());
        let w = size * 0.52 * escaped.chars().count() as f32;
        let dx = -w / 2.0 * c + size * 0.35 * s;
        let dy = -w / 2.0 * s - size * 0.35 * c;
        let content = format!(
            "q\n/{gs_name} gs\n0.45 0.45 0.45 rg\nBT\n/{font_name} {size} Tf\n{c:.5} {s:.5} {ns:.5} {c:.5} {tx:.3} {ty:.3} Tm\n({escaped}) Tj\nET\nQ\n",
            c = c,
            s = s,
            ns = -s,
            tx = cx + dx,
            ty = cy + dy,
            size = size,
            escaped = escaped
        );
        let _ = page_rotate(doc, pid);
        append_content(doc, pid, content.into_bytes())?;
    }
    Ok(replaced)
}

/// 页码。format 中可用 {n} 与 {total}。
pub fn page_numbers(
    doc: &mut Document,
    format: &str,
    size: f32,
    pos: &str,
    start: u32,
    margin: f32,
) -> Result<usize> {
    let font_id = doc.add_object(base_font());
    let pages: Vec<(u32, ObjectId)> = doc.get_pages().into_iter().collect();
    let total = pages.len() as u32;
    let mut n = 0;
    for (idx, pid) in pages {
        let font_name = add_resource(doc, pid, "Font", "Fnum", Object::Reference(font_id))?;
        let label = format
            .replace("{n}", &(start + idx - 1).to_string())
            .replace("{total}", &total.to_string());
        let (escaped, _) = escape(&label);
        let b = page_cropbox(doc, pid);
        let w = size * 0.5 * escaped.chars().count() as f32;
        let (x, y) = match pos {
            "bottom-left" => (b.x0 + margin, b.y0 + margin),
            "bottom-right" => (b.x1 - margin - w, b.y0 + margin),
            "top-center" => ((b.x0 + b.x1) / 2.0 - w / 2.0, b.y1 - margin - size),
            "top-right" => (b.x1 - margin - w, b.y1 - margin - size),
            "top-left" => (b.x0 + margin, b.y1 - margin - size),
            _ => ((b.x0 + b.x1) / 2.0 - w / 2.0, b.y0 + margin),
        };
        let content = format!(
            "q\n0 0 0 rg\nBT\n/{font_name} {size} Tf\n1 0 0 1 {x:.3} {y:.3} Tm\n({escaped}) Tj\nET\nQ\n"
        );
        append_content(doc, pid, content.into_bytes())?;
        n += 1;
    }
    Ok(n)
}
