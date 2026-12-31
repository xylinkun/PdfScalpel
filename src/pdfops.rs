//! PDF 页面级操作：读取页面盒、无损改页面尺寸、重排页面、合并。
//!
//! 这里是整个工具的核心思路所在：尽量不去解码页面内容流，只在页面字典和
//! 内容流前面插入变换矩阵，从而做到「改尺寸不掉内容」。

use crate::i18n::tr;
use crate::tf;
use anyhow::{bail, Context, Result};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream};
use std::collections::HashMap;
use std::path::Path;

pub const A4: (f32, f32) = (595.276, 841.890);
pub const A3: (f32, f32) = (841.890, 1190.551);
pub const A5: (f32, f32) = (419.528, 595.276);
pub const LETTER: (f32, f32) = (612.0, 792.0);

pub const MM_TO_PT: f32 = 72.0 / 25.4;

#[derive(Clone, Copy, Debug)]
pub struct Rect {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

impl Rect {
    pub fn width(&self) -> f32 {
        self.x1 - self.x0
    }
    pub fn height(&self) -> f32 {
        self.y1 - self.y0
    }
    pub fn to_array(&self) -> Vec<Object> {
        vec![
            Object::Real(self.x0),
            Object::Real(self.y0),
            Object::Real(self.x1),
            Object::Real(self.y1),
        ]
    }
}

pub fn load(path: &Path) -> Result<Document> {
    Document::load(path).with_context(|| tf!("打开 {} 失败", path.display()))
}

pub fn num_in(doc: &Document, o: &Object) -> Option<f32> {
    match o {
        Object::Integer(i) => Some(*i as f32),
        Object::Real(f) => Some(*f),
        Object::Reference(r) => doc.get_object(*r).ok().and_then(|x| num_in(doc, x)),
        _ => None,
    }
}

/// 沿 /Parent 链向上查找可继承属性（MediaBox / CropBox / Resources / Rotate）。
pub fn inherited(doc: &Document, page_id: ObjectId, key: &[u8]) -> Option<Object> {
    let mut cur = page_id;
    for _ in 0..64 {
        let dict = doc.get_dictionary(cur).ok()?;
        if let Ok(v) = dict.get(key) {
            return match v {
                Object::Reference(r) => doc.get_object(*r).ok().cloned(),
                other => Some(other.clone()),
            };
        }
        cur = dict.get(b"Parent").ok().and_then(|o| o.as_reference().ok())?;
    }
    None
}

pub fn rect_from_obj(doc: &Document, o: &Object) -> Option<Rect> {
    let arr = o.as_array().ok()?;
    if arr.len() < 4 {
        return None;
    }
    let v: Vec<f32> = arr
        .iter()
        .take(4)
        .map(|x| num_in(doc, x))
        .collect::<Option<Vec<f32>>>()?;
    Some(Rect {
        x0: v[0].min(v[2]),
        y0: v[1].min(v[3]),
        x1: v[0].max(v[2]),
        y1: v[1].max(v[3]),
    })
}

pub fn page_mediabox(doc: &Document, id: ObjectId) -> Rect {
    inherited(doc, id, b"MediaBox")
        .and_then(|o| rect_from_obj(doc, &o))
        .unwrap_or(Rect {
            x0: 0.0,
            y0: 0.0,
            x1: A4.0,
            y1: A4.1,
        })
}

pub fn page_cropbox(doc: &Document, id: ObjectId) -> Rect {
    inherited(doc, id, b"CropBox")
        .and_then(|o| rect_from_obj(doc, &o))
        .unwrap_or_else(|| page_mediabox(doc, id))
}

pub fn page_rotate(doc: &Document, id: ObjectId) -> i64 {
    inherited(doc, id, b"Rotate").map_or(0, |o| match o {
        Object::Integer(i) => i,
        Object::Real(f) => f as i64,
        _ => 0,
    })
}

pub fn set_page_box(doc: &mut Document, id: ObjectId, key: &str, rect: Rect) -> Result<()> {
    doc.get_dictionary_mut(id)?
        .set(key, Object::Array(rect.to_array()));
    Ok(())
}

/// 把继承来的页面属性固化到页面字典，避免重组页面树后属性丢失。
pub fn materialize_inherited(doc: &mut Document, id: ObjectId) -> Result<()> {
    for key in [
        b"MediaBox".as_slice(),
        b"CropBox".as_slice(),
        b"Resources".as_slice(),
        b"Rotate".as_slice(),
    ] {
        let has = doc.get_dictionary(id)?.has(key);
        if has {
            continue;
        }
        if let Some(v) = inherited(doc, id, key) {
            doc.get_dictionary_mut(id)?.set(key.to_vec(), v);
        }
    }
    Ok(())
}

/// 在内容流最前面插入一段（不解码原有内容）。这是无损改尺寸的关键。
pub fn prepend_content(doc: &mut Document, id: ObjectId, content: Vec<u8>) -> Result<()> {
    let mut stream = Stream::new(Dictionary::new(), content);
    stream.compress().ok();
    let sid = doc.add_object(Object::Stream(stream));

    let page = doc.get_dictionary_mut(id)?;
    let existing = page.get(b"Contents").ok().cloned();
    match existing {
        Some(Object::Array(mut arr)) => {
            arr.insert(0, Object::Reference(sid));
            page.set("Contents", Object::Array(arr));
        }
        Some(Object::Reference(r)) => {
            page.set(
                "Contents",
                Object::Array(vec![Object::Reference(sid), Object::Reference(r)]),
            );
        }
        _ => {
            page.set("Contents", Object::Reference(sid));
        }
    }
    Ok(())
}

pub fn append_content(doc: &mut Document, id: ObjectId, content: Vec<u8>) -> Result<()> {
    doc.add_page_contents(id, content)?;
    Ok(())
}

/// 按给定页码顺序重建页面树，并清掉不再引用的旧节点。
pub fn set_page_order(doc: &mut Document, order: &[u32]) -> Result<()> {
    let pages = doc.get_pages();
    let root_id = doc.catalog()?.get(b"Pages")?.as_reference()?;

    let mut ids = Vec::new();
    for n in order {
        if let Some(pid) = pages.get(n) {
            materialize_inherited(doc, *pid)?;
            ids.push(*pid);
        }
    }
    if ids.is_empty() {
        bail!("{}", tr("页面选择结果为空"));
    }

    for pid in &ids {
        doc.get_dictionary_mut(*pid)?
            .set("Parent", Object::Reference(root_id));
    }
    let root = doc.get_dictionary_mut(root_id)?;
    root.set(
        "Kids",
        Object::Array(ids.iter().map(|i| Object::Reference(*i)).collect()),
    );
    root.set("Count", Object::Integer(ids.len() as i64));

    doc.prune_objects();
    Ok(())
}

/// 解析 "1-3,5,8-" 这样的页码表达式（1 起始，含端点）。
pub fn parse_ranges(expr: &str, total: u32) -> Result<Vec<u32>> {
    let mut out = Vec::new();
    for part in expr.split(&[',', '，'][..]) {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        if let Some((a, b)) = part.split_once('-') {
            let a = a.trim();
            let b = b.trim();
            let start: u32 = if a.is_empty() {
                1
            } else {
                a.parse().with_context(|| tf!("页码不合法: {}", part))?
            };
            let end: u32 = if b.is_empty() {
                total
            } else {
                b.parse().with_context(|| tf!("页码不合法: {}", part))?
            };
            if start == 0 || end == 0 || start > end {
                bail!("{}", tf!("页码区间不合法: {}", part));
            }
            for p in start..=end.min(total) {
                out.push(p);
            }
        } else {
            let p: u32 = part.parse().with_context(|| tf!("页码不合法: {}", part))?;
            if p == 0 || p > total {
                bail!("{}", tf!("页码超出范围: {}（共 {} 页）", p, total));
            }
            out.push(p);
        }
    }
    out.dedup();
    if out.is_empty() {
        bail!("{}", tr("没有解析出任何页码"));
    }
    Ok(out)
}

/// 两个矩形的交集；无效（空）时返回 None。
fn intersect_rect(a: Rect, b: Rect) -> Option<Rect> {
    let r = Rect {
        x0: a.x0.max(b.x0),
        y0: a.y0.max(b.y0),
        x1: a.x1.min(b.x1),
        y1: a.y1.min(b.y1),
    };
    if r.width() > 0.0 && r.height() > 0.0 {
        Some(r)
    } else {
        None
    }
}

/// 统一页面尺寸（只给宽或只给高时等比缩放；宽高同时给则为非等比拉伸）。
pub fn unify_size(
    doc: &mut Document,
    target_w: Option<f32>,
    target_h: Option<f32>,
) -> Result<usize> {
    if target_w.is_none() && target_h.is_none() {
        bail!("{}", tr("至少需要给出目标宽度或高度"));
    }
    if let Some(w) = target_w {
        if !w.is_finite() || w <= 0.0 {
            bail!("{}", tr("目标宽度必须大于 0"));
        }
    }
    if let Some(h) = target_h {
        if !h.is_finite() || h <= 0.0 {
            bail!("{}", tr("目标高度必须大于 0"));
        }
    }
    let pages: Vec<(u32, ObjectId)> = doc.get_pages().into_iter().collect();
    let mut n = 0;
    for (_pn, id) in pages {
        let mb = page_mediabox(doc, id);
        let (w, h) = (mb.width(), mb.height());
        if w <= 0.0 || h <= 0.0 {
            continue;
        }
        let swapped = page_rotate(doc, id).rem_euclid(180) == 90;

        // 缩放矩阵作用在“未旋转”的用户坐标系：90/270° 时显示的宽来自 y 轴、高来自 x 轴。
        // 只给一个尺寸时等比缩放；两个都给才允许非等比拉伸。
        let (sx, sy) = match (target_w, target_h) {
            (Some(tw), Some(th)) => {
                if swapped {
                    (th / w, tw / h)
                } else {
                    (tw / w, th / h)
                }
            }
            (Some(tw), None) => {
                let s = if swapped { tw / h } else { tw / w };
                (s, s)
            }
            (None, Some(th)) => {
                let s = if swapped { th / w } else { th / h };
                (s, s)
            }
            (None, None) => unreachable!(),
        };

        let tx = mb.x0 * (1.0 - sx);
        let ty = mb.y0 * (1.0 - sy);
        let cmd = format!("q\n{sx:.6} 0 0 {sy:.6} {tx:.6} {ty:.6} cm\n");
        let has_crop = inherited(doc, id, b"CropBox").is_some();
        let old_crop = if has_crop {
            Some(intersect_rect(page_cropbox(doc, id), mb).unwrap_or(mb))
        } else {
            None
        };

        // 内容变换矩阵在最前面，原有内容流一个字节都不动
        prepend_content(doc, id, cmd.into_bytes())?;
        append_restore(doc, id)?;

        let new_w = w * sx;
        let new_h = h * sy;
        let rect = Rect {
            x0: mb.x0,
            y0: mb.y0,
            x1: mb.x0 + new_w,
            y1: mb.y0 + new_h,
        };
        set_page_box(doc, id, "MediaBox", rect)?;
        if let Some(c) = old_crop {
            // 原有裁剪区域跟着内容一起变换，不能把它重置成整页（会露出被裁掉的内容）。
            let scaled = Rect {
                x0: mb.x0 + (c.x0 - mb.x0) * sx,
                y0: mb.y0 + (c.y0 - mb.y0) * sy,
                x1: mb.x0 + (c.x1 - mb.x0) * sx,
                y1: mb.y0 + (c.y1 - mb.y0) * sy,
            };
            set_page_box(doc, id, "CropBox", scaled)?;
        }
        n += 1;
    }
    Ok(n)
}

fn append_restore(doc: &mut Document, id: ObjectId) -> Result<()> {
    append_content(doc, id, b"\nQ\n".to_vec())
}

/// 把页面裁到指定边距（单位 pt，按当前可见区域和显示方向计算）。
pub fn crop_pages(
    doc: &mut Document,
    top: f32,
    bottom: f32,
    left: f32,
    right: f32,
) -> Result<usize> {
    let pages: Vec<ObjectId> = doc.get_pages().into_values().collect();
    let mut n = 0;
    for id in pages {
        let mb = page_mediabox(doc, id);
        // 以已有 CropBox 为基准；否则以 MediaBox 为基准。先夹到 MediaBox 内。
        let cur = intersect_rect(page_cropbox(doc, id), mb).unwrap_or(mb);
        let (mut x0, mut y0, mut x1, mut y1) = (cur.x0, cur.y0, cur.x1, cur.y1);
        match page_rotate(doc, id).rem_euclid(360) {
            90 => {
                // 顺时针 90°：显示的上/下/左/右分别对应原页的左/右/下/上。
                x0 += top;
                x1 -= bottom;
                y0 += left;
                y1 -= right;
            }
            180 => {
                y0 += top;
                y1 -= bottom;
                x1 -= left;
                x0 += right;
            }
            270 => {
                x1 -= top;
                x0 += bottom;
                y1 -= left;
                y0 += right;
            }
            _ => {
                x0 += left;
                x1 -= right;
                y0 += bottom;
                y1 -= top;
            }
        }
        let rect = Rect {
            x0,
            y0,
            x1,
            y1,
        };
        if rect.width() <= 1.0 || rect.height() <= 1.0 {
            bail!("{}", tr("裁剪后页面尺寸过小，请检查边距"));
        }
        set_page_box(doc, id, "CropBox", rect)?;
        n += 1;
    }
    Ok(n)
}

pub fn rotate_pages(doc: &mut Document, deg: i64) -> Result<usize> {
    let pages: Vec<ObjectId> = doc.get_pages().into_values().collect();
    for id in &pages {
        let cur = page_rotate(doc, *id);
        let next = (cur + deg).rem_euclid(360);
        doc.get_dictionary_mut(*id)?
            .set("Rotate", Object::Integer(next));
    }
    Ok(pages.len())
}

// ---------- 合并：跨文档深拷贝 ----------

fn import_dict(
    dst: &mut Document,
    src: &Document,
    d: &Dictionary,
    map: &mut HashMap<ObjectId, ObjectId>,
) -> Dictionary {
    let is_annot = d
        .get(b"Type")
        .ok()
        .and_then(|o| o.as_name().ok())
        .map(|n| n == b"Annot")
        .unwrap_or(false);
    let mut out = Dictionary::new();
    for (k, v) in d.iter() {
        if k.as_slice() == b"Parent" || (is_annot && k.as_slice() == b"P") {
            continue;
        }
        out.set(k.clone(), import_object(dst, src, v, map));
    }
    out
}

fn import_object(
    dst: &mut Document,
    src: &Document,
    obj: &Object,
    map: &mut HashMap<ObjectId, ObjectId>,
) -> Object {
    match obj {
        Object::Reference(id) => {
            if let Some(n) = map.get(id) {
                return Object::Reference(*n);
            }
            let new_id = dst.add_object(Object::Null);
            map.insert(*id, new_id);
            let converted = match src.get_object(*id) {
                Ok(o) => import_object(dst, src, o, map),
                Err(_) => Object::Null,
            };
            dst.objects.insert(new_id, converted);
            Object::Reference(new_id)
        }
        Object::Array(a) => Object::Array(
            a.iter()
                .map(|o| import_object(dst, src, o, map))
                .collect(),
        ),
        Object::Dictionary(d) => Object::Dictionary(import_dict(dst, src, d, map)),
        Object::Stream(s) => {
            let d = import_dict(dst, src, &s.dict, map);
            Object::Stream(Stream::new(d, s.content.clone()))
        }
        other => other.clone(),
    }
}

pub fn merge(inputs: &[PathBufAlias], out: &Path) -> Result<usize> {
    let mut dst = Document::with_version("1.7");
    let pages_id = dst.new_object_id();
    let mut kids: Vec<Object> = Vec::new();

    for path in inputs {
        // 每个源文件必须用独立的对象号映射：对象号只在单个文档内唯一，
        // 共用一张表会把后一个文件的对象误指到前一个文件上。
        let mut map: HashMap<ObjectId, ObjectId> = HashMap::new();
        let src = load(path)?;
        for (_pn, pid) in src.get_pages() {
            let sd = src.get_dictionary(pid)?.clone();
            let mut d = Dictionary::new();
            for (k, v) in sd.iter() {
                if k.as_slice() == b"Parent" {
                    continue;
                }
                d.set(k.clone(), import_object(&mut dst, &src, v, &mut map));
            }
            for key in [
                b"MediaBox".as_slice(),
                b"CropBox".as_slice(),
                b"Resources".as_slice(),
                b"Rotate".as_slice(),
            ] {
                if !d.has(key) {
                    if let Some(v) = inherited(&src, pid, key) {
                        d.set(key.to_vec(), import_object(&mut dst, &src, &v, &mut map));
                    }
                }
            }
            d.set("Type", Object::Name(b"Page".to_vec()));
            d.set("Parent", Object::Reference(pages_id));
            let new_id = dst.add_object(d);
            kids.push(Object::Reference(new_id));
        }
    }

    if kids.is_empty() {
        bail!("{}", tr("没有可合并的页面"));
    }
    let count = kids.len() as i64;

    let mut pages = Dictionary::new();
    pages.set("Type", Object::Name(b"Pages".to_vec()));
    pages.set("Kids", Object::Array(kids));
    pages.set("Count", Object::Integer(count));
    dst.objects.insert(pages_id, Object::Dictionary(pages));

    let mut cat = Dictionary::new();
    cat.set("Type", Object::Name(b"Catalog".to_vec()));
    cat.set("Pages", Object::Reference(pages_id));
    let cat_id = dst.add_object(cat);
    dst.trailer.set("Root", Object::Reference(cat_id));

    crate::safeio::save_pdf(&mut dst, out)?;
    Ok(count as usize)
}

// 便于 merge 签名在 main 中复用 PathBuf
pub type PathBufAlias = std::path::PathBuf;

pub fn paper_name(w: f32, h: f32) -> String {
    let (a, b) = if w <= h { (w, h) } else { (h, w) };
    let cands = [
        ("A4", A4),
        ("A3", A3),
        ("A5", A5),
        ("Letter", LETTER),
    ];
    for (name, (cw, ch)) in cands {
        if (a - cw).abs() < 2.0 && (b - ch).abs() < 2.0 {
            return name.to_string();
        }
    }
    String::new()
}
