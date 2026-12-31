//! 内嵌图像无损导出：JPEG/JP2 原码流直写，Flate 位图按色彩空间重建 PNG。

use crate::i18n::tr;
use crate::tf;
use anyhow::{bail, Result};
use lopdf::{Dictionary, Document, Object, ObjectId};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::Path;

use crate::pdfops::parse_ranges;

fn inflate(src: &[u8]) -> std::io::Result<Vec<u8>> {
    let mut d = flate2::read::ZlibDecoder::new(src);
    let mut out = Vec::new();
    d.read_to_end(&mut out)?;
    Ok(out)
}

/// ASCII85（btoa）解码，PDF 风格以 `~>` 收尾
fn ascii85(src: &[u8]) -> Result<Vec<u8>> {
    let mut clean: Vec<u8> = Vec::with_capacity(src.len());
    for &b in src {
        if !(b.is_ascii_whitespace() || b == b'\r') {
            clean.push(b);
        }
    }
    if clean.starts_with(b"<") {
        clean.remove(0);
    }
    if clean.starts_with(b"_") {
        clean.remove(0); // 某些写法的开头下划线
    }
    if let Some(pos) = clean.iter().position(|&c| c == b'~') {
        clean.truncate(pos);
    }
    if clean.ends_with(b">") {
        clean.pop();
    }
    let mut out = Vec::with_capacity(clean.len() * 4 / 5 + 8);
    let mut buf: Vec<u8> = Vec::with_capacity(5);
    for &c in &clean {
        if c == b'z' && buf.is_empty() {
            out.extend([0u8, 0, 0, 0]); // 'z' 代表 4 个零字节
            continue;
        }
        if !(0x21..=0x75).contains(&c) {
            bail!("{}", tf!("ASCII85 数据含非法字符 0x{}", format!("{:02X}", c)));
        }
        buf.push(c - 0x21);
        if buf.len() == 5 {
            let mut acc: u64 = 0;
            for v in buf.iter() {
                acc = acc * 85 + *v as u64;
            }
            // 5 个字符对应 4 个字节，取高位 4 字节（u64 大端有 8 字节，只取后 4 位）
            out.extend_from_slice(&acc.to_be_bytes()[4..]);
            buf.clear();
        }
    }
    if !buf.is_empty() {
        // n 个字符只能还原 n-1 个字节：先记住原始字符数，再补 'u' 到位
        let n = buf.len();
        while buf.len() < 5 {
            buf.push(84);
        }
        let mut acc: u64 = 0;
        for v in buf.iter() {
            acc = acc * 85 + *v as u64;
        }
        // 注意取的是 4 字节量的前 n-1 个字节：u64 大端前 4 字节恒为 0
        out.extend_from_slice(&acc.to_be_bytes()[4..4 + n - 1]);
    }
    Ok(out)
}

fn ascii_hex(src: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(src.len() / 2 + 1);
    let mut hi: Option<u8> = None;
    for &c in src {
        let d = match c {
            b'0'..=b'9' => c - b'0',
            b'a'..=b'f' => c - b'a' + 10,
            b'A'..=b'F' => c - b'A' + 10,
            b'>' => break,
            _ => continue, // 空白与其他字符按规范忽略
        };
        match hi.take() {
            None => hi = Some(d << 4),
            Some(prev) => out.push(prev | d),
        }
    }
    if let Some(v) = hi {
        out.push(v); // 末尾半个字节按补零处理
    }
    out
}

/// 按 PDF 的解码顺序逐层解开文本类过滤器；遇到不支持的过滤器返回 Err(名称)
fn decode_chain(src: &[u8], filters: &[String]) -> std::result::Result<Vec<u8>, String> {
    let mut cur = src.to_vec();
    for f in filters {
        let key = f.trim().to_ascii_uppercase();
        cur = match key.as_str() {
            "LFLATEDECODE" | "FLATEDECODE" | "ZLIB" => {
                inflate(&cur).map_err(|e| tf!("Flate 解压失败({})", e))?
            }
            "ASCII85DECODE" | "BTOA" => ascii85(&cur).map_err(|e| format!("{e}"))?,
            "ASCIIHEXDECODE" => ascii_hex(&cur),
            other => return Err(other.to_string()),
        };
    }
    Ok(cur)
}

fn channels(cs: &str) -> Option<usize> {
    let c = cs.trim().to_ascii_uppercase();
    match c.as_str() {
        "DEVICEGRAY" | "G" => Some(1),
        "DEVICERGB" | "RGB" => Some(3),
        "DEVICECMYK" | "CMYK" => Some(4),
        _ => None,
    }
}

pub fn run_export(input: &Path, outdir: &Path, spec: &str, min_px: u32) -> Result<String> {
    let mut doc = Document::load(input)?;
    // lopdf::get_page_images 只读页面字典自己的 Resources；先把父节点继承的 Resources 固化到内存副本。
    let ids: Vec<ObjectId> = doc.get_pages().into_values().collect();
    for id in ids {
        let _ = crate::pdfops::materialize_inherited(&mut doc, id);
    }
    std::fs::create_dir_all(outdir).ok();
    let total = doc.get_pages().len() as u32;
    let sel = parse_ranges(if spec.trim().is_empty() { "1-" } else { spec }, total)?;
    let pages = doc.get_pages();
    let stem = input
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "img".into());

    let mut seen: BTreeSet<ObjectId> = BTreeSet::new();
    let mut saved = 0usize;
    let mut dup = 0usize;
    let mut too_small = 0usize;
    let mut skipped: BTreeMap<String, usize> = BTreeMap::new();
    let mut lines = String::new();

    for p in sel {
        let Some(&id) = pages.get(&p) else { continue };
        let imgs = match doc.get_page_images(id) {
            Ok(v) => v,
            Err(_) => continue, // 该页没有 XObject 资源，属正常情况
        };
        for im in &imgs {
            if im.width <= 0 || im.height <= 0 {
                continue;
            }
            if !seen.insert(im.id) {
                dup += 1;
                continue;
            }
            let px = (im.width as u64) * (im.height as u64);
            if px < min_px as u64 {
                too_small += 1;
                continue;
            }
            // 同一页可能有多张不同但同尺寸的图；把对象号放进文件名，避免互相覆盖。
            let base = format!(
                "{stem}_p{p}_{}x{}_obj{}-{}",
                im.width, im.height, im.id.0, im.id.1
            );
            let filters: Vec<String> = im.filters.clone().unwrap_or_default();
            let filters_up: Vec<String> = filters.iter().map(|f| f.to_ascii_uppercase()).collect();
            let fjoin = if filters.is_empty() { tr("无").to_string() } else { filters.join("+") };

            // 有损编码的原码流：直接落盘，不重编码，所以是无损导出。
            // 但 DCT/JPX 前面若还有 ASCII85/Flate 等包装层，必须先解开包装才是合法文件。
            if let Some(pos) = filters_up
                .iter()
                .position(|f| f.contains("DCT") || f.contains("JPX"))
            {
                let marker = if filters_up[pos].contains("DCT") { "DCT" } else { "JPX" };
                let ext = if marker == "DCT" { "jpg" } else { "jp2" };
                if pos + 1 != filters_up.len() {
                    *skipped.entry(tf!("{} 后还有过滤器（{}）", marker, fjoin)).or_insert(0) += 1;
                    continue;
                }
                let raw = if pos == 0 {
                    Ok(im.content.to_vec())
                } else {
                    decode_chain(im.content, &filters_up[..pos])
                };
                match raw {
                    Ok(bytes) => {
                        let path = outdir.join(format!("{base}.{ext}"));
                        std::fs::write(&path, bytes)?;
                        saved += 1;
                        lines.push_str(&tf!("  第 {} 页 {}x{} {} 原码流 -> {}\n", p, im.width, im.height, marker, path.display()));
                    }
                    Err(unknown) => {
                        *skipped
                            .entry(tf!("{} 前的过滤器 {} 未实现（{}）", marker, unknown, fjoin))
                            .or_insert(0) += 1;
                    }
                }
                continue;
            }

            fn has_non_null(d: &Dictionary, key: &[u8]) -> bool {
                !matches!(d.get(key), Err(_) | Ok(lopdf::Object::Null))
            }
            // 预测器/颜色映射/SMask 目前没实现，宁可不导出也不能产出像素错位的图。
            if has_non_null(im.origin_dict, b"DecodeParms") {
                *skipped
                    .entry(tf!("带 DecodeParms/Predictor（{}）未实现", fjoin))
                    .or_insert(0) += 1;
                continue;
            }
            if has_non_null(im.origin_dict, b"Decode") {
                *skipped
                    .entry(tf!("带 Decode 颜色映射（{}）未实现", fjoin))
                    .or_insert(0) += 1;
                continue;
            }
            if has_non_null(im.origin_dict, b"SMask") {
                *skipped
                    .entry(tf!("带 SMask 透明蒙版（{}）未实现", fjoin))
                    .or_insert(0) += 1;
                continue;
            }

            let cs = im.color_space.clone().unwrap_or_default();
            let bits = im.bits_per_component.unwrap_or(0);
            let raw = if filters.is_empty() {
                im.content.to_vec()
            } else {
                match decode_chain(im.content, &filters) {
                    Ok(v) => v,
                    Err(unknown) => {
                        *skipped.entry(tf!("过滤器 {} 未实现（{}）", unknown, fjoin)).or_insert(0) += 1;
                        continue;
                    }
                }
            };

            if !matches!(bits, 8) {
                *skipped.entry(tf!("位深{}(仅支持8位)", bits)).or_insert(0) += 1;
                continue;
            }
            let Some(ch) = channels(&cs) else {
                *skipped.entry(tf!("色彩空间 {}(需调色板或 ICC)", cs)).or_insert(0) += 1;
                continue;
            };
            let need = (im.width as usize) * (im.height as usize) * ch;
            if raw.len() < need {
                *skipped.entry(tf!("数据长度不足({} < {}，可能带预测器)", raw.len(), need)).or_insert(0) += 1;
                continue;
            }
            let (w, h) = (im.width as u32, im.height as u32);
            let rgb: Vec<u8> = match ch {
                1 => raw[..need].chunks_exact(1).flat_map(|c| [c[0], c[0], c[0]]).collect(),
                3 => raw[..need].to_vec(),
                4 => raw[..need]
                    .chunks_exact(4)
                    .flat_map(|c| {
                        let k = c[3] as u32;
                        [
                            ((255 - c[0] as u32) * (255 - k) / 255) as u8,
                            ((255 - c[1] as u32) * (255 - k) / 255) as u8,
                            ((255 - c[2] as u32) * (255 - k) / 255) as u8,
                        ]
                    })
                    .collect(),
                _ => unreachable!(),
            };
            let path = outdir.join(format!("{base}.png"));
            image::DynamicImage::ImageRgb8(
                image::RgbImage::from_raw(w, h, rgb).ok_or_else(|| anyhow::anyhow!("{}", tr("位图重建失败")))?,
            )
            .save(&path)?;
            saved += 1;
            lines.push_str(&tf!("  第 {} 页 {}x{} {} -> {}\n", p, im.width, im.height, cs, path.display()));
        }
    }

    let mut rep = tf!("文件: {}\n", input.display());
    rep.push_str(&lines);
    rep.push_str(&tf!("导出 {} 张（重复引用 {} 张已去重，小于 {} 像素 {} 张已跳过）\n", saved, dup, min_px, too_small));
    if !skipped.is_empty() {
        rep.push_str(tr("未导出的类型:\n"));
        for (k, v) in &skipped {
            rep.push_str(&tf!("  {} 张: {}\n", v, k));
        }
        rep.push_str(tr("说明: 这些需要调色板/ICC/传真解码，直写会出错，故宁可跳过也不产出可疑文件。\n"));
    }
    Ok(rep)
}

fn stream_filters(dict: &Dictionary) -> Vec<String> {
    match dict.get(b"Filter") {
        Ok(Object::Name(n)) => vec![String::from_utf8_lossy(n).to_ascii_uppercase()],
        Ok(Object::Array(a)) => a
            .iter()
            .filter_map(|o| o.as_name().ok())
            .map(|n| String::from_utf8_lossy(n).to_ascii_uppercase())
            .collect(),
        _ => Vec::new(),
    }
}

fn stream_color_space(dict: &Dictionary) -> String {
    match dict.get(b"ColorSpace") {
        Ok(Object::Name(n)) => String::from_utf8_lossy(n).to_string(),
        Ok(Object::Array(a)) => a
            .first()
            .and_then(|o| o.as_name().ok())
            .map(|n| String::from_utf8_lossy(n).to_string())
            .unwrap_or_default(),
        _ => String::new(),
    }
}

fn preview_sized(img: image::DynamicImage, max_side: u32) -> image::RgbaImage {
    let max = max_side.max(16);
    if img.width() <= max && img.height() <= max {
        img.to_rgba8()
    } else {
        img.thumbnail(max, max).to_rgba8()
    }
}

/// 给界面里的“图片型水印候选”生成真实缩略图（DCT/8位 Flate Gray/RGB/CMYK）。
/// 不支持的类型明确返回错误，由界面显示“无缩略图”，不猜也不糊弄。
pub fn image_preview(
    doc: &Document,
    id: ObjectId,
    max_side: u32,
) -> Result<image::RgbaImage> {
    let s = doc.get_object(id)?.as_stream()?;
    let d = &s.dict;
    let w = d.get(b"Width")?.as_i64()?;
    let h = d.get(b"Height")?.as_i64()?;
    if w <= 0 || h <= 0 || w > 30000 || h > 30000 {
        bail!("{}", tf!("图片尺寸不合法: {}x{}", w, h));
    }
    let (w, h) = (w as u32, h as u32);
    let filters = stream_filters(d);
    if let Some(pos) = filters
        .iter()
        .position(|f| f.contains("DCT") || f.contains("JPX"))
    {
        if filters[pos].contains("JPX") {
            bail!("{}", tr("JPX 暂不支持缩略图"));
        }
        if pos + 1 != filters.len() {
            bail!("{}", tr("DCT 后还有未支持的过滤器"));
        }
        let bytes = if pos == 0 {
            s.content.clone()
        } else {
            decode_chain(&s.content, &filters[..pos])
                .map_err(|f| anyhow::anyhow!("{}", tf!("{} 过滤器暂不支持缩略图", f)))?
        };
        let img = image::load_from_memory(&bytes)?;
        return Ok(preview_sized(img, max_side));
    }
    if !matches!(d.get(b"DecodeParms"), Err(_) | Ok(Object::Null))
        || !matches!(d.get(b"Decode"), Err(_) | Ok(Object::Null))
        || !matches!(d.get(b"SMask"), Err(_) | Ok(Object::Null))
    {
        bail!("{}", tr("带 DecodeParms/Decode/SMask，暂不支持缩略图"));
    }
    let bits = d
        .get(b"BitsPerComponent")
        .ok()
        .and_then(|o| o.as_i64().ok())
        .unwrap_or(0);
    if bits != 8 {
        bail!("{}", tf!("位深 {} 暂不支持缩略图", bits));
    }
    let cs = stream_color_space(d);
    let Some(ch) = channels(&cs) else {
        bail!("{}", tf!("色彩空间 {} 暂不支持缩略图", cs));
    };
    let raw = if filters.is_empty() {
        s.content.clone()
    } else {
        decode_chain(&s.content, &filters)
            .map_err(|f| anyhow::anyhow!("{}", tf!("{} 过滤器暂不支持缩略图", f)))?
    };
    let need = (w as usize)
        .checked_mul(h as usize)
        .and_then(|n| n.checked_mul(ch))
        .ok_or_else(|| anyhow::anyhow!("{}", tr("图片尺寸溢出")))?;
    if raw.len() < need {
        bail!("{}", tr("像素数据长度不足"));
    }
    let mut rgba = Vec::with_capacity((w as usize) * (h as usize) * 4);
    match ch {
        1 => {
            for c in &raw[..need] {
                rgba.extend_from_slice(&[*c, *c, *c, 255]);
            }
        }
        3 => {
            for c in raw[..need].chunks_exact(3) {
                rgba.extend_from_slice(&[c[0], c[1], c[2], 255]);
            }
        }
        4 => {
            for c in raw[..need].chunks_exact(4) {
                let k = c[3] as u32;
                rgba.extend_from_slice(&[
                    ((255 - c[0] as u32) * (255 - k) / 255) as u8,
                    ((255 - c[1] as u32) * (255 - k) / 255) as u8,
                    ((255 - c[2] as u32) * (255 - k) / 255) as u8,
                    255,
                ]);
            }
        }
        _ => unreachable!(),
    }
    let img = image::RgbaImage::from_raw(w, h, rgba).ok_or_else(|| anyhow::anyhow!("{}", tr("缩略图重建失败")))?;
    Ok(preview_sized(image::DynamicImage::ImageRgba8(img), max_side))
}
