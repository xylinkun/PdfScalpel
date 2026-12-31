//! 水印识别与去除。
//!
//! 思路：不假设水印由哪家软件添加，也不依赖固定的标记结构，而是把每页内容流切成
//! 「绘制单元」（`q…Q` 块、`BT…ET` 块、一段路径绘制、一次 `Do`），给每个单元算一个
//! 与位置无关的指纹：文字内容 + 字号 + 缩放 + 旋转 + 颜色 + 透明度；图片/Form 用
//! 资源对象内容的哈希。同一指纹在多个页面出现、且归一化位置相近，就判为水印候选。
//!
//! 这正好对应用户描述的特征：相同图片或文字、出现在相同或相似的位置。

use crate::i18n::tr;
use crate::tf;
use anyhow::{bail, Result};
use lopdf::content::{Content, Operation};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream};
use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::pdfops::page_mediabox;

type Mat = [f32; 6];
const IDENTITY: Mat = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BlockKind {
    Text,
    Image,
    Form,
    Vector,
    Other,
}

impl BlockKind {
    pub fn label(&self) -> &'static str {
        match self {
            BlockKind::Text => tr("文字"),
            BlockKind::Image => tr("图片"),
            BlockKind::Form => tr("表单对象"),
            BlockKind::Vector => tr("矢量图形"),
            BlockKind::Other => tr("其他"),
        }
    }
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
pub struct Block {
    pub page: u32,
    pub start: usize,
    pub end: usize,
    pub kind: BlockKind,
    pub text: String,
    pub font_size: f32,
    pub sx: f32,
    pub sy: f32,
    pub rot: f32,
    pub color: (i32, i32, i32),
    pub alpha: i32,
    pub hash: u64,
    pub pos: (f32, f32),
    pub area: f32,
    /// 归一化包围盒 (x0,y0,x1,y1)，原点在页面左下角
    pub bbox: (f32, f32, f32, f32),
    pub sig: String,
    /// Do 绘制的 XObject 对象号（图片候选用于在界面上显示缩略图）
    pub xobject: Option<ObjectId>,
}

fn mat_mul(a: Mat, b: Mat) -> Mat {
    [
        a[0] * b[0] + a[1] * b[2],
        a[0] * b[1] + a[1] * b[3],
        a[2] * b[0] + a[3] * b[2],
        a[2] * b[1] + a[3] * b[3],
        a[4] * b[0] + a[5] * b[2] + b[4],
        a[4] * b[1] + a[5] * b[3] + b[5],
    ]
}

fn apply(m: Mat, x: f32, y: f32) -> (f32, f32) {
    (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
}

fn num(o: &Object) -> Option<f32> {
    match o {
        Object::Integer(i) => Some(*i as f32),
        Object::Real(f) => Some(*f),
        _ => None,
    }
}

fn nums(ops: &[Object]) -> Vec<f32> {
    ops.iter().filter_map(num).collect()
}

fn fnv(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn decode_pdf_string(bytes: &[u8]) -> String {
    if bytes.len() >= 2 && bytes[0] == 0xFE && bytes[1] == 0xFF {
        let u16s: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|c| ((c[0] as u16) << 8) | c[1] as u16)
            .collect();
        String::from_utf16_lossy(&u16s)
    } else {
        String::from_utf8_lossy(bytes).to_string()
    }
}

fn op_text(op: &Operation, out: &mut String) {
    match op.operator.as_str() {
        "Tj" | "'" | "\"" => {
            if let Some(Object::String(b, _)) = op.operands.last() {
                out.push_str(&decode_pdf_string(b));
            }
        }
        "TJ" => {
            if let Some(Object::Array(a)) = op.operands.first() {
                for item in a {
                    if let Object::String(b, _) = item {
                        out.push_str(&decode_pdf_string(b));
                    }
                }
            }
        }
        _ => {}
    }
}

struct PageCtx {
    alpha: HashMap<Vec<u8>, i32>,
    xobj: HashMap<Vec<u8>, (BlockKind, u64, f32, f32, ObjectId)>,
}

fn resources_dict(doc: &Document, page_id: ObjectId) -> Option<Dictionary> {
    // Resources 可以继承自父 Pages 节点，不能只看页面自己的字典。
    match crate::pdfops::inherited(doc, page_id, b"Resources") {
        Some(Object::Dictionary(d)) => Some(d),
        Some(Object::Reference(r)) => doc.get_object(r).ok()?.as_dict().ok().cloned(),
        _ => None,
    }
}

fn sub_dict(doc: &Document, res: &Dictionary, key: &str) -> Option<Dictionary> {
    match res.get(key.as_bytes()) {
        Ok(Object::Dictionary(d)) => Some(d.clone()),
        Ok(Object::Reference(r)) => doc.get_object(*r).ok()?.as_dict().ok().cloned(),
        _ => None,
    }
}

fn page_ctx(doc: &Document, page_id: ObjectId) -> PageCtx {
    let mut alpha = HashMap::new();
    let mut xobj = HashMap::new();
    if let Some(res) = resources_dict(doc, page_id) {
        if let Some(gs) = sub_dict(doc, &res, "ExtGState") {
            for (name, val) in gs.iter() {
                if let Some(d) = match val {
                    Object::Dictionary(d) => Some(d),
                    Object::Reference(r) => doc.get_object(*r).ok().and_then(|o| o.as_dict().ok()),
                    _ => None,
                } {
                    let a = d
                        .get(b"ca")
                        .ok()
                        .and_then(num)
                        .or_else(|| d.get(b"CA").ok().and_then(num))
                        .unwrap_or(1.0);
                    alpha.insert(name.clone(), (a * 100.0).round() as i32);
                }
            }
        }
        if let Some(xo) = sub_dict(doc, &res, "XObject") {
            for (name, val) in xo.iter() {
                if let Object::Reference(r) = val {
                    if let Ok(stream) = doc.get_object(*r).and_then(|o| o.as_stream()) {
                        let subtype = stream
                            .dict
                            .get(b"Subtype")
                            .ok()
                            .and_then(|o| o.as_name().ok())
                            .unwrap_or(&[][..]);
                        let kind = if subtype == b"Image".as_slice() {
                            BlockKind::Image
                        } else {
                            BlockKind::Form
                        };
                        let w = stream.dict.get(b"Width").and_then(Object::as_i64).unwrap_or(0) as f32;
                        let ht = stream.dict.get(b"Height").and_then(Object::as_i64).unwrap_or(0) as f32;
                        let mut h = fnv(&stream.content);
                        h ^= fnv(&(w as i64).to_le_bytes());
                        h ^= fnv(&(ht as i64).to_le_bytes());
                        xobj.insert(name.clone(), (kind, h, w, ht, *r));
                    }
                }
            }
        }
    }
    PageCtx { alpha, xobj }
}

fn analyze(
    ops: &[Operation],
    start: usize,
    end: usize,
    ctm0: Mat,
    page: &crate::pdfops::Rect,
    ctx: &PageCtx,
    page_no: u32,
) -> Block {
    let mut m = ctm0;
    let mut tm = IDENTITY;
    let mut font_size = 0.0f32;
    let mut text = String::new();
    let mut color = (0i32, 0i32, 0i32);
    let mut alpha = 100i32;
    let mut kind = BlockKind::Other;
    let mut hash = 0u64;
    let mut img_w = 0.0f32;
    let mut img_h = 0.0f32;
    let mut xobject = None;
    let mut painted = false;
    let mut bx0 = f32::MAX;
    let mut by0 = f32::MAX;
    let mut bx1 = f32::MIN;
    let mut by1 = f32::MIN;
    let mut shape = String::new();

    for op in &ops[start..end] {
        let n = nums(&op.operands);
        match op.operator.as_str() {
            "cm" if n.len() >= 6 => {
                m = mat_mul([n[0], n[1], n[2], n[3], n[4], n[5]], m);
            }
            "Tf" => {
                if let Some(v) = n.last() {
                    font_size = *v;
                }
            }
            "Tm" if n.len() >= 6 => {
                tm = [n[0], n[1], n[2], n[3], n[4], n[5]];
            }
            "Td" | "TD" if n.len() >= 2 => {
                tm = mat_mul([1.0, 0.0, 0.0, 1.0, n[0], n[1]], tm);
            }
            "rg" if n.len() >= 3 => {
                color = (
                    (n[0] * 255.0).round() as i32,
                    (n[1] * 255.0).round() as i32,
                    (n[2] * 255.0).round() as i32,
                );
            }
            "g" if !n.is_empty() => {
                let v = (n[0] * 255.0).round() as i32;
                color = (v, v, v);
            }
            "k" if n.len() >= 4 => {
                let k = n[3];
                color = (
                    ((1.0 - n[0]) * (1.0 - k) * 255.0).round() as i32,
                    ((1.0 - n[1]) * (1.0 - k) * 255.0).round() as i32,
                    ((1.0 - n[2]) * (1.0 - k) * 255.0).round() as i32,
                );
            }
            "gs" => {
                if let Some(Object::Name(nm)) = op.operands.first() {
                    if let Some(a) = ctx.alpha.get(nm) {
                        alpha = *a;
                    }
                }
            }
            "Do" => {
                if let Some(Object::Name(nm)) = op.operands.first() {
                    if let Some((k, h, w, ht, oid)) = ctx.xobj.get(nm) {
                        kind = *k;
                        hash = *h;
                        img_w = *w;
                        img_h = *ht;
                        xobject = Some(*oid);
                    }
                }
            }
            "m" | "l" if n.len() >= 2 => {
                bx0 = bx0.min(n[0]);
                by0 = by0.min(n[1]);
                bx1 = bx1.max(n[0]);
                by1 = by1.max(n[1]);
            }
            "c" if n.len() >= 6 => {
                for (x, y) in [(n[0], n[1]), (n[2], n[3]), (n[4], n[5])] {
                    bx0 = bx0.min(x);
                    by0 = by0.min(y);
                    bx1 = bx1.max(x);
                    by1 = by1.max(y);
                }
            }
            "v" | "y" if n.len() >= 4 => {
                for (x, y) in [(n[0], n[1]), (n[2], n[3])] {
                    bx0 = bx0.min(x);
                    by0 = by0.min(y);
                    bx1 = bx1.max(x);
                    by1 = by1.max(y);
                }
            }
            "re" if n.len() >= 4 => {
                bx0 = bx0.min(n[0]);
                by0 = by0.min(n[1]);
                bx1 = bx1.max(n[0] + n[2]);
                by1 = by1.max(n[1] + n[3]);
            }
            "f" | "F" | "f*" | "B" | "B*" | "b" | "b*" | "S" | "s" => painted = true,
            _ => {}
        }
        if op.operator.len() <= 3 {
            shape.push_str(&op.operator);
            shape.push(',');
        }
        op_text(op, &mut text);
    }

    if kind == BlockKind::Other && !text.trim().is_empty() {
        kind = BlockKind::Text;
    } else if kind == BlockKind::Other && painted {
        kind = BlockKind::Vector;
    }

    let mt = if kind == BlockKind::Text {
        mat_mul(tm, m)
    } else {
        m
    };
    let sx = (mt[0] * mt[0] + mt[1] * mt[1]).sqrt();
    let sy = (mt[2] * mt[2] + mt[3] * mt[3]).sqrt();
    let rot = mt[1].atan2(mt[0]).to_degrees();
    let pw = page.width().max(1.0);
    let ph = page.height().max(1.0);
    let chars = text.trim().chars().count() as f32;

    // 用块的几何中心，而不是文字起点：旋转后的水印起点会偏到角落
    let (px, py, area) = if kind == BlockKind::Text {
        let w = font_size * 0.52 * chars;
        let h = font_size * 0.7;
        let (cx, cy) = apply(mt, w / 2.0, h / 2.0);
        (cx, cy, (w * sx * h * sy) / (pw * ph))
    } else if matches!(kind, BlockKind::Image | BlockKind::Form) {
        // 图像/Form 在单位正方形里绘制，实际大小由 cm 决定
        let (cx, cy) = apply(m, 0.5, 0.5);
        let det = (m[0] * m[3] - m[1] * m[2]).abs();
        (cx, cy, det / (pw * ph))
    } else if bx1 > bx0 && by1 > by0 {
        let (cx, cy) = apply(m, (bx0 + bx1) / 2.0, (by0 + by1) / 2.0);
        (cx, cy, ((bx1 - bx0) * sx * (by1 - by0) * sy) / (pw * ph))
    } else {
        let (cx, cy) = apply(m, 0.0, 0.0);
        (cx, cy, 0.0)
    };
    let pos = ((px - page.x0) / pw, (py - page.y0) / ph);

    if std::env::var("PDFTOY_DEBUG").is_ok() {
        eprintln!(
            "[debug] p{} {:?} text={:?} img={}x{}[{:.2},{:.2},{:.2},{:.2},{:.1},{:.1}] pos=({:.1},{:.1}) fs={:.1}",
            page_no,
            kind,
            text.trim(),
            img_w, img_h,
            mt[0], mt[1], mt[2], mt[3], mt[4], mt[5],
            px, py, font_size
        );
    }
    // 归一化包围盒：给界面画框用
    let bbox = {
        let (lx0, ly0, lx1, ly1) = match kind {
            BlockKind::Text => (0.0, 0.0, font_size * 0.52 * chars, font_size * 0.7),
            BlockKind::Image | BlockKind::Form => (0.0, 0.0, 1.0, 1.0),
            _ if bx1 > bx0 && by1 > by0 => (bx0, by0, bx1, by1),
            _ => (0.0, 0.0, 0.0, 0.0),
        };
        let mm = if kind == BlockKind::Text { mt } else { m };
        let c0 = apply(mm, lx0, ly0);
        let c1 = apply(mm, lx1, ly1);
        let fx = |v: f32| v.clamp(-0.3, 1.3);
        (
            fx((c0.0.min(c1.0) - page.x0) / pw),
            fx((c0.1.min(c1.1) - page.y0) / ph),
            fx((c0.0.max(c1.0) - page.x0) / pw),
            fx((c0.1.max(c1.1) - page.y0) / ph),
        )
    };
    let norm_text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let sig = match kind {
        BlockKind::Text if !norm_text.is_empty() => format!(
            "T|{}|{:.1}|{:.2}|{:.0}|{:?}|{}",
            norm_text, font_size, sx, rot, color, alpha
        ),
        BlockKind::Image | BlockKind::Form => {
            format!("X|{:016x}|{:.2}|{:.0}|{}", hash, sx, rot, alpha)
        }
        BlockKind::Vector => format!(
            "V|{:016x}|{:.0}x{:.0}|{:?}|{}",
            fnv(shape.as_bytes()) ^ fnv(format!("{:.1}x{:.1}", bx1 - bx0, by1 - by0).as_bytes()),
            bx1 - bx0,
            by1 - by0,
            color,
            alpha
        ),
        _ => String::new(),
    };

    Block {
        page: page_no,
        start,
        end,
        kind,
        text: norm_text,
        font_size,
        sx,
        sy,
        rot,
        color,
        alpha,
        hash,
        pos,
        area,
        bbox,
        sig,
        xobject,
    }
}

fn page_blocks(doc: &Document, page_no: u32, page_id: ObjectId) -> Result<Vec<Block>> {
    let data = doc.get_page_content(page_id)?;
    let content = match Content::decode(&data) {
        Ok(c) => c,
        Err(_) => bail!("{}", tf!("第 {} 页内容流无法解析（可能含内联图像）", page_no)),
    };
    let ops = &content.operations;
    let ctx = page_ctx(doc, page_id);
    let page = page_mediabox(doc, page_id);

    let mut out = Vec::new();
    let mut ctm = IDENTITY;
    let mut stack: Vec<Mat> = Vec::new();
    let mut i = 0usize;

    while i < ops.len() {
        match ops[i].operator.as_str() {
            "q" => {
                stack.push(ctm);
                let mut depth = 1;
                let mut j = i + 1;
                while j < ops.len() {
                    match ops[j].operator.as_str() {
                        "q" => depth += 1,
                        "Q" => {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        _ => {}
                    }
                    j += 1;
                }
                let end = (j + 1).min(ops.len());
                let blk = analyze(ops, i, end, ctm, &page, &ctx, page_no);
                if !blk.sig.is_empty() {
                    out.push(blk);
                }
                i = end;
            }
            "BT" => {
                let mut depth = 1;
                let mut j = i + 1;
                while j < ops.len() {
                    match ops[j].operator.as_str() {
                        "BT" => depth += 1,
                        "ET" => {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        _ => {}
                    }
                    j += 1;
                }
                let end = (j + 1).min(ops.len());
                let blk = analyze(ops, i, end, ctm, &page, &ctx, page_no);
                if !blk.sig.is_empty() {
                    out.push(blk);
                }
                i = end;
            }
            "m" | "l" | "c" | "v" | "y" | "re" => {
                let mut j = i + 1;
                while j < ops.len()
                    && !matches!(
                        ops[j].operator.as_str(),
                        "f" | "F" | "f*" | "B" | "B*" | "b" | "b*" | "S" | "s" | "n"
                    )
                {
                    j += 1;
                }
                let end = (j + 1).min(ops.len());
                let blk = analyze(ops, i, end, ctm, &page, &ctx, page_no);
                if !blk.sig.is_empty() {
                    out.push(blk);
                }
                i = end;
            }
            "Do" => {
                let blk = analyze(ops, i, i + 1, ctm, &page, &ctx, page_no);
                if !blk.sig.is_empty() {
                    out.push(blk);
                }
                i += 1;
            }
            "cm" => {
                let n = nums(&ops[i].operands);
                if n.len() >= 6 {
                    ctm = mat_mul([n[0], n[1], n[2], n[3], n[4], n[5]], ctm);
                }
                i += 1;
            }
            "Q" => {
                if let Some(m) = stack.pop() {
                    ctm = m;
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    Ok(out)
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct Candidate {
    pub id: usize,
    pub sig: String,
    pub kind: BlockKind,
    pub role: Role,
    pub pages: Vec<u32>,
    pub text: String,
    pub score: i32,
    pub reasons: Vec<String>,
    pub pos: (f32, f32),
    pub area: f32,
    pub bbox: (f32, f32, f32, f32),
    /// 图片型候选对应的 XObject 对象号；界面据此显示真实缩略图。
    pub image_id: Option<ObjectId>,
    /// 每页的包围盒（页码 -> 归一化框），供界面逐页画框
    pub page_boxes: Vec<(u32, (f32, f32, f32, f32))>,
}

/// 候选的「角色」：决定默认能不能自动删。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// 典型水印特征（半透明/旋转/水印词/大覆盖面）
    Watermark,
    /// 有重复特征，但证据不足，必须人工确认
    NeedsReview,
    /// 更像 logo、商标、页眉页脚：默认保留
    LogoLike,
}

impl Role {
    pub fn label(&self) -> &'static str {
        match self {
            Role::Watermark => tr("水印"),
            Role::NeedsReview => tr("需确认"),
            Role::LogoLike => tr("疑似logo/页眉"),
        }
    }
    pub fn advice(&self) -> &'static str {
        match self {
            Role::Watermark => tr("可删除"),
            Role::NeedsReview => tr("请人工确认"),
            Role::LogoLike => tr("建议保留"),
        }
    }
}

const KEYWORDS: [&str; 13] = [
    "confidential",
    "draft",
    "sample",
    "specimen",
    "internal",
    "do not copy",
    "watermark",
    "仅供",
    "内部",
    "样张",
    "草稿",
    "水印",
    "版权",
];

fn cluster_by_position(blocks: &[Block]) -> Vec<Vec<Block>> {
    let mut clusters: Vec<Vec<Block>> = Vec::new();
    for b in blocks {
        let mut placed = false;
        for c in clusters.iter_mut() {
            let n = c.len() as f32;
            let cx = c.iter().map(|x| x.pos.0).sum::<f32>() / n;
            let cy = c.iter().map(|x| x.pos.1).sum::<f32>() / n;
            let d = ((b.pos.0 - cx).powi(2) + (b.pos.1 - cy).powi(2)).sqrt();
            if d <= 0.08 {
                c.push(b.clone());
                placed = true;
                break;
            }
        }
        if !placed {
            clusters.push(vec![b.clone()]);
        }
    }
    clusters
}

pub fn detect(doc: &Document, min_pages: usize) -> Result<Vec<Candidate>> {
    let pages = doc.get_pages();
    let total = pages.len();
    let mut groups: BTreeMap<String, Vec<Block>> = BTreeMap::new();
    let mut unparsed = Vec::new();

    for (no, id) in &pages {
        match page_blocks(doc, *no, *id) {
            Ok(blocks) => {
                for b in blocks {
                    groups.entry(b.sig.clone()).or_default().push(b);
                }
            }
            Err(_) => unparsed.push(*no),
        }
    }

    let mut out: Vec<Candidate> = Vec::new();
    for (_sig, blocks) in groups {
        for cluster in cluster_by_position(&blocks) {
            let page_set: BTreeSet<u32> = cluster.iter().map(|b| b.page).collect();
            if page_set.len() < min_pages.max(2) {
                continue;
            }
            let sample = &cluster[0];
            let ratio = page_set.len() as f32 / total.max(1) as f32;
            let missing_first = total > 1 && !page_set.contains(&1);
            let mut score = 0;
            let mut reasons = Vec::new();

            if ratio >= 0.9 {
                score += 40;
                reasons.push(tf!("跨页重复({}/{})", page_set.len(), total));
            } else if ratio >= 0.6 {
                score += 30;
                reasons.push(tf!("多数页重复({}/{})", page_set.len(), total));
            } else {
                score += 15;
                reasons.push(tf!("多页重复({}/{})", page_set.len(), total));
            }
            if missing_first {
                score += 5;
                reasons.push(tr("首页没有（封面通常不加水印）").into());
            }
            if sample.alpha < 95 {
                score += 12;
                reasons.push(tf!("半透明({}%)", sample.alpha));
            }
            if sample.rot.abs() > 5.0 {
                score += 10;
                reasons.push(tf!("旋转({}°)", format!("{:.0}", sample.rot)));
            }
            let centered = (0.35..=0.65).contains(&sample.pos.0)
                && (0.35..=0.70).contains(&sample.pos.1);
            if centered {
                score += 6;
                reasons.push(tr("位于页面中部").into());
            }
            if sample.area >= 0.10 {
                score += 8;
                reasons.push(tf!("覆盖面积大({}%)", format!("{:.0}", sample.area * 100.0)));
            } else if sample.area >= 0.05 {
                score += 4;
                reasons.push(tf!("覆盖面积 {}%", format!("{:.0}", sample.area * 100.0)));
            }
            let lower = sample.text.to_lowercase();
            let keyword = !sample.text.is_empty() && KEYWORDS.iter().any(|k| lower.contains(k));
            if keyword {
                score += 10;
                reasons.push(tr("文字含常见水印词").into());
            }
            if sample.font_size >= 24.0 {
                score += 6;
                reasons.push(tf!("大字号({})", format!("{:.0}", sample.font_size)));
            }
            if matches!(sample.kind, BlockKind::Image | BlockKind::Form) {
                score += 10;
                reasons.push(tr("图片/表单对象").into());
            }
            if cluster.len() > page_set.len() {
                score += 4;
                reasons.push(tr("同一页多次出现").into());
            }

            let edge = sample.pos.0 < 0.18
                || sample.pos.0 > 0.82
                || sample.pos.1 < 0.18
                || sample.pos.1 > 0.82;
            let small = sample.area < 0.05 && sample.font_size < 18.0;
            let logo_like = edge && small && sample.alpha >= 95 && sample.rot.abs() < 5.0;
            if logo_like {
                score -= 12;
                reasons.push(tr("贴页边、尺寸小、不透明：更像 logo/页眉").into());
            }
            let strong = sample.alpha < 95
                || sample.rot.abs() > 5.0
                || keyword
                || sample.area >= 0.10
                || sample.font_size >= 36.0;

            let score = score.clamp(0, 100);
            let role = if logo_like {
                Role::LogoLike
            } else if score >= 65 && strong {
                Role::Watermark
            } else {
                Role::NeedsReview
            };

            let n = cluster.len() as f32;
            let cx = cluster.iter().map(|b| b.pos.0).sum::<f32>() / n;
            let cy = cluster.iter().map(|b| b.pos.1).sum::<f32>() / n;

            out.push(Candidate {
                id: 0,
                sig: sample.sig.clone(),
                kind: sample.kind,
                role,
                pages: page_set.into_iter().collect(),
                text: sample.text.clone(),
                score,
                reasons,
                pos: (cx, cy),
                area: sample.area,
                bbox: sample.bbox,
                image_id: if sample.kind == BlockKind::Image { sample.xobject } else { None },
                page_boxes: cluster.iter().map(|b| (b.page, b.bbox)).collect(),
            });
        }
    }

    if !unparsed.is_empty() {
        eprintln!("{}", tf!("提示: 第 {} 页内容流解析失败，已跳过", format!("{:?}", unparsed)));
    }
    out.sort_by(|a, b| b.score.cmp(&a.score));
    for (i, c) in out.iter_mut().enumerate() {
        c.id = i + 1;
    }
    Ok(out)
}

fn set_page_content(doc: &mut Document, page_id: ObjectId, ops: &[Operation]) -> Result<()> {
    let content = Content {
        operations: ops.to_vec(),
    };
    let bytes = content.encode()?;
    let mut s = Stream::new(Dictionary::new(), bytes);
    s.compress().ok();
    let sid = doc.add_object(Object::Stream(s));
    doc.get_dictionary_mut(page_id)?
        .set("Contents", Object::Reference(sid));
    Ok(())
}

fn annotation_watermark_count(doc: &Document, page_id: ObjectId) -> usize {
    let raw = match doc.get_dictionary(page_id).and_then(|d| d.get(b"Annots").cloned()) {
        Ok(o) => o,
        Err(_) => return 0,
    };
    let arr = match &raw {
        Object::Array(a) => a.clone(),
        Object::Reference(r) => match doc.get_object(*r).ok().and_then(|o| o.as_array().ok()) {
            Some(a) => a.clone(),
            None => return 0,
        },
        _ => return 0,
    };
    arr.iter()
        .filter(|item| {
            let dict = match item {
                Object::Dictionary(d) => Some(d),
                Object::Reference(r) => doc.get_object(*r).ok().and_then(|o| o.as_dict().ok()),
                _ => None,
            };
            let sub = dict
                .and_then(|d| d.get(b"Subtype").ok())
                .and_then(|o| o.as_name().ok())
                .unwrap_or(&[][..]);
            sub == b"Watermark".as_slice() || sub == b"Stamp".as_slice()
        })
        .count()
}

fn page_has_annotation_watermark(doc: &Document, page_id: ObjectId) -> bool {
    annotation_watermark_count(doc, page_id) > 0
}

fn drop_annotation_watermarks(doc: &mut Document, page_id: ObjectId) -> Result<usize> {
    let raw = match doc.get_dictionary(page_id)?.get(b"Annots") {
        Ok(o) => o.clone(),
        Err(_) => return Ok(0),
    };
    let mut arr = match &raw {
        Object::Array(a) => a.clone(),
        Object::Reference(r) => doc.get_object(*r)?.as_array()?.clone(),
        _ => return Ok(0),
    };
    let before = arr.len();
    arr.retain(|item| {
        let dict = match item {
            Object::Dictionary(d) => Some(d),
            Object::Reference(r) => doc.get_object(*r).ok().and_then(|o| o.as_dict().ok()),
            _ => None,
        };
        let sub = dict
            .and_then(|d| d.get(b"Subtype").ok())
            .and_then(|o| o.as_name().ok())
            .unwrap_or(&[][..]);
        sub != b"Watermark".as_slice() && sub != b"Stamp".as_slice()
    });
    let removed = before - arr.len();
    if removed > 0 {
        match raw {
            Object::Array(_) => {
                doc.get_dictionary_mut(page_id)?
                    .set("Annots", Object::Array(arr));
            }
            Object::Reference(r) => {
                *doc.get_object_mut(r)?.as_array_mut()? = arr;
            }
            _ => {}
        }
    }
    Ok(removed)
}

pub struct RemoveOptions {
    pub min_score: Option<i32>,
    pub ids: Option<Vec<usize>>,
    pub text: Option<String>,
    pub include_review: bool,
    pub include_logo: bool,
    pub remove_annots: bool,
    pub dry_run: bool,
}

#[derive(Default)]
pub struct RemoveReport {
    pub pages_changed: usize,
    pub blocks_removed: usize,
    pub annots_removed: usize,
    pub kept_pages: Vec<u32>,
    pub samples: Vec<String>,
}

pub fn remove(doc: &mut Document, opt: &RemoveOptions) -> Result<RemoveReport> {
    let cands = detect(doc, 2)?;
    let mut targets: Vec<(String, (f32, f32))> = Vec::new();

    if let Some(ids) = &opt.ids {
        for i in ids {
            if let Some(c) = cands.get(i.saturating_sub(1)) {
                targets.push((c.sig.clone(), c.pos));
            }
        }
    }
    if let Some(ms) = opt.min_score {
        for c in &cands {
            if c.score < ms {
                continue;
            }
            let allowed = match c.role {
                Role::Watermark => true,
                Role::NeedsReview => opt.include_review,
                Role::LogoLike => opt.include_logo,
            };
            if allowed {
                targets.push((c.sig.clone(), c.pos));
            }
        }
    }
    targets.dedup_by(|a, b| a.0 == b.0 && a.1 == b.1);

    let text_filter = opt.text.as_ref().map(|t| t.to_lowercase());
    let page_ids: Vec<(u32, ObjectId)> = doc.get_pages().into_iter().collect();
    let any_annot = opt.remove_annots
        && page_ids
            .iter()
            .any(|(_, id)| page_has_annotation_watermark(doc, *id));

    if targets.is_empty() && text_filter.is_none() && !any_annot {
        let review = cands.iter().filter(|c| c.role == Role::NeedsReview).count();
        let logo = cands.iter().filter(|c| c.role == Role::LogoLike).count();
        if review > 0 || logo > 0 {
            bail!("{}", tf!("没有可自动删除的项：{} 个「需确认」、{} 个「疑似 logo/页眉」被保护。\n用 --id <编号> 精确选择，或加 --include-review / --include-logo", review, logo));
        }
        bail!("{}", tr("没有选中任何要删除的候选：请用 --id 指定编号，或用 --text 指定文字"));
    }

    let mut report = RemoveReport::default();

    for (no, id) in page_ids {
        let mut changed = false;
        let data = doc.get_page_content(id)?;
        let content = match Content::decode(&data) {
            Ok(c) => c,
            Err(_) => {
                report.kept_pages.push(no);
                if opt.remove_annots {
                    let n = if opt.dry_run {
                        annotation_watermark_count(doc, id)
                    } else {
                        drop_annotation_watermarks(doc, id)?
                    };
                    if n > 0 {
                        report.annots_removed += n;
                        report.pages_changed += 1;
                    }
                }
                continue;
            }
        };

        let blocks = page_blocks(doc, no, id).unwrap_or_default();
        let mut drop_ranges: Vec<(usize, usize)> = Vec::new();
        for b in &blocks {
            let hit_sig = targets.iter().any(|(sig, pos)| {
                *sig == b.sig
                    && ((b.pos.0 - pos.0).powi(2) + (b.pos.1 - pos.1).powi(2)).sqrt() < 0.10
            });
            let hit_text = text_filter
                .as_ref()
                .map(|t| b.text.to_lowercase().contains(t))
                .unwrap_or(false);
            if hit_sig || hit_text {
                drop_ranges.push((b.start, b.end));
                if report.samples.len() < 5 && !b.text.is_empty() {
                    report.samples.push(b.text.clone());
                }
            }
        }

        if !drop_ranges.is_empty() {
            let total_ops = content.operations.len();
            let drop_count: usize = drop_ranges.iter().map(|(s, e)| e - s).sum();
            if drop_count >= total_ops {
                report.kept_pages.push(no);
            } else {
                let mut keep = Vec::with_capacity(total_ops - drop_count);
                'ops: for (idx, op) in content.operations.into_iter().enumerate() {
                    for (s, e) in &drop_ranges {
                        if idx >= *s && idx < *e {
                            continue 'ops;
                        }
                    }
                    keep.push(op);
                }
                if !opt.dry_run {
                    set_page_content(doc, id, &keep)?;
                }
                report.blocks_removed += drop_ranges.len();
                changed = true;
            }
        }

        if opt.remove_annots {
            if opt.dry_run {
                let n = annotation_watermark_count(doc, id);
                report.annots_removed += n;
                if n > 0 {
                    changed = true;
                }
            } else {
                let n = drop_annotation_watermarks(doc, id)?;
                if n > 0 {
                    report.annots_removed += n;
                    changed = true;
                }
            }
        }

        if changed {
            report.pages_changed += 1;
        }
    }

    Ok(report)
}
