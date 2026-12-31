//! 图片转 PDF：JPEG 直接嵌入 DCT 码流（不重新压缩），其他格式解码后压入。
use crate::i18n::tr;
use crate::tf;
use anyhow::{bail, Context, Result};
use lopdf::{Dictionary, Document, Object, Stream};
use std::path::{Path, PathBuf};

use crate::pdfops::{A3, A4, A5, LETTER, MM_TO_PT};

fn jpeg_info(b: &[u8]) -> Option<(u32, u32, u8)> {
    if b.len() < 4 || b[0] != 0xFF || b[1] != 0xD8 {
        return None;
    }
    let mut i = 2usize;
    while i + 3 < b.len() {
        if b[i] != 0xFF {
            i += 1;
            continue;
        }
        let m = b[i + 1];
        if m == 0xD8 || m == 0x01 || (0xD0..=0xD7).contains(&m) {
            i += 2;
            continue;
        }
        if m == 0xDA {
            break;
        }
        let len = ((b[i + 2] as usize) << 8) | b[i + 3] as usize;
        if len < 2 || i + 2 + len > b.len() {
            return None;
        }
        if matches!(m, 0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF) {
            if i + 9 >= b.len() {
                return None;
            }
            let h = ((b[i + 5] as u32) << 8) | b[i + 6] as u32;
            let w = ((b[i + 7] as u32) << 8) | b[i + 8] as u32;
            let nc = b[i + 9];
            return Some((w, h, nc));
        }
        i += 2 + len;
    }
    None
}

fn jpeg_stream(bytes: &[u8], w: u32, h: u32, nc: u8) -> Stream {
    let mut d = Dictionary::new();
    d.set("Type", Object::Name(b"XObject".to_vec()));
    d.set("Subtype", Object::Name(b"Image".to_vec()));
    d.set("Width", Object::Integer(w as i64));
    d.set("Height", Object::Integer(h as i64));
    d.set("BitsPerComponent", Object::Integer(8));
    d.set("Filter", Object::Name(b"DCTDecode".to_vec()));
    match nc {
        1 => d.set("ColorSpace", Object::Name(b"DeviceGray".to_vec())),
        4 => {
            d.set("ColorSpace", Object::Name(b"DeviceCMYK".to_vec()));
            d.set(
                "Decode",
                Object::Array(
                    [1, 0, 1, 0, 1, 0, 1, 0]
                        .iter()
                        .map(|v| Object::Integer(*v))
                        .collect(),
                ),
            );
        }
        _ => d.set("ColorSpace", Object::Name(b"DeviceRGB".to_vec())),
    }
    Stream::new(d, bytes.to_vec())
}

fn raster_stream(bytes: &[u8]) -> Result<(Stream, u32, u32)> {
    let img = image::load_from_memory(bytes).context(tr("图片解码失败"))?;
    let (w, h) = (img.width(), img.height());
    let rgb: Vec<u8> = match img {
        image::DynamicImage::ImageRgba8(buf) => {
            let mut out = Vec::with_capacity((w * h * 3) as usize);
            for px in buf.as_raw().chunks_exact(4) {
                let a = px[3] as u32;
                out.push(((px[0] as u32 * a + 255 * (255 - a)) / 255) as u8);
                out.push(((px[1] as u32 * a + 255 * (255 - a)) / 255) as u8);
                out.push(((px[2] as u32 * a + 255 * (255 - a)) / 255) as u8);
            }
            out
        }
        other => other.to_rgb8().into_raw(),
    };
    let mut d = Dictionary::new();
    d.set("Type", Object::Name(b"XObject".to_vec()));
    d.set("Subtype", Object::Name(b"Image".to_vec()));
    d.set("Width", Object::Integer(w as i64));
    d.set("Height", Object::Integer(h as i64));
    d.set("BitsPerComponent", Object::Integer(8));
    d.set("ColorSpace", Object::Name(b"DeviceRGB".to_vec()));
    let mut s = Stream::new(d, rgb);
    s.compress().ok();
    Ok((s, w, h))
}

pub fn images_to_pdf(
    inputs: &[PathBuf],
    out: &Path,
    dpi: f32,
    page_spec: &str,
    margin_mm: f32,
) -> Result<usize> {
    if !dpi.is_finite() || dpi <= 0.0 {
        bail!("{}", tr("DPI 必须大于 0"));
    }
    if !margin_mm.is_finite() || margin_mm < 0.0 {
        bail!("{}", tr("边距不能为负数"));
    }
    for path in inputs {
        crate::safeio::refuse_overwrite(out, path, tr("输入图片（输出是生成的 PDF）"))?;
    }
    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();
    let mut kids: Vec<Object> = Vec::new();
    let m = margin_mm * MM_TO_PT;

    for path in inputs {
        let bytes = std::fs::read(path).with_context(|| tf!("读取 {} 失败", path.display()))?;
        let (stream, px_w, px_h) = match jpeg_info(&bytes) {
            Some((w, h, nc)) => (jpeg_stream(&bytes, w, h, nc), w as f32, h as f32),
            None => {
                let (s, w, h) = raster_stream(&bytes)?;
                (s, w as f32, h as f32)
            }
        };
        let img_id = doc.add_object(Object::Stream(stream));

        let (pw, ph) = match page_spec.to_ascii_lowercase().as_str() {
            "auto" => (px_w / dpi * 72.0, px_h / dpi * 72.0),
            "a4" => A4,
            "a3" => A3,
            "a5" => A5,
            "letter" => LETTER,
            other => bail!("{}", tf!("不认识的纸张: {}", other)),
        };
        let avail_w = (pw - 2.0 * m).max(10.0);
        let avail_h = (ph - 2.0 * m).max(10.0);
        let s = (avail_w / px_w).min(avail_h / px_h).min(1.0);
        let dw = px_w * s;
        let dh = px_h * s;
        let x = (pw - dw) / 2.0;
        let y = (ph - dh) / 2.0;

        let content = format!("q\n{dw:.3} 0 0 {dh:.3} {x:.3} {y:.3} cm\n/Im0 Do\nQ\n");
        let mut cstream = Stream::new(Dictionary::new(), content.into_bytes());
        cstream.compress().ok();
        let content_id = doc.add_object(Object::Stream(cstream));

        let mut xo = Dictionary::new();
        xo.set("Im0", Object::Reference(img_id));
        let mut res = Dictionary::new();
        res.set("XObject", Object::Dictionary(xo));

        let mut page = Dictionary::new();
        page.set("Type", Object::Name(b"Page".to_vec()));
        page.set("Parent", Object::Reference(pages_id));
        page.set(
            "MediaBox",
            Object::Array(vec![
                Object::Integer(0),
                Object::Integer(0),
                Object::Real(pw),
                Object::Real(ph),
            ]),
        );
        page.set("Resources", Object::Dictionary(res));
        page.set("Contents", Object::Reference(content_id));
        let pid = doc.add_object(page);
        kids.push(Object::Reference(pid));
    }

    if kids.is_empty() {
        bail!("{}", tr("没有可转换的图片"));
    }
    let count = kids.len() as i64;
    let mut pages = Dictionary::new();
    pages.set("Type", Object::Name(b"Pages".to_vec()));
    pages.set("Kids", Object::Array(kids));
    pages.set("Count", Object::Integer(count));
    doc.objects.insert(pages_id, Object::Dictionary(pages));

    let mut cat = Dictionary::new();
    cat.set("Type", Object::Name(b"Catalog".to_vec()));
    cat.set("Pages", Object::Reference(pages_id));
    let cat_id = doc.add_object(cat);
    doc.trailer.set("Root", Object::Reference(cat_id));
    crate::safeio::save_pdf(&mut doc, out)?;
    Ok(count as usize)
}
