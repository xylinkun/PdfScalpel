//! 回归测试：对应 2026-12 审查中复现过的问题。
//! 不依赖仓库内样张，全部现场构造最小 PDF。

use lopdf::{Dictionary, Document, Object, ObjectId, Stream};
use pdfscalpel::{bookmarks, images_export, jobs, meta, pagestudio, pdfops, stream, textops, watermark};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

static CNT: AtomicUsize = AtomicUsize::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let mut p = std::env::temp_dir();
    p.push(format!(
        "pdfscalpel_reg_{tag}_{}_{}",
        std::process::id(),
        CNT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&p).unwrap();
    p
}

fn font(doc: &mut Document) -> ObjectId {
    let mut f = Dictionary::new();
    f.set("Type", Object::Name(b"Font".to_vec()));
    f.set("Subtype", Object::Name(b"Type1".to_vec()));
    f.set("BaseFont", Object::Name(b"Helvetica".to_vec()));
    doc.add_object(f)
}

fn font_resources(font_id: ObjectId) -> Object {
    let mut fonts = Dictionary::new();
    fonts.set("F1", Object::Reference(font_id));
    let mut res = Dictionary::new();
    res.set("Font", Object::Dictionary(fonts));
    Object::Dictionary(res)
}

fn simple_pdf(pages: usize, content: &str) -> Document {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let font_id = font(&mut doc);
    let mut kids = Vec::new();
    for _ in 0..pages {
        let cid = doc.add_object(Stream::new(Dictionary::new(), content.as_bytes().to_vec()));
        let mut page = Dictionary::new();
        page.set("Type", Object::Name(b"Page".to_vec()));
        page.set("Parent", Object::Reference(pages_id));
        page.set(
            "MediaBox",
            Object::Array(vec![0.into(), 0.into(), 595.into(), 842.into()]),
        );
        page.set("Contents", Object::Reference(cid));
        page.set("Resources", font_resources(font_id));
        kids.push(Object::Reference(doc.add_object(page)));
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
    doc
}

fn box4(x0: f32, y0: f32, x1: f32, y1: f32) -> Object {
    Object::Array(vec![
        Object::Real(x0),
        Object::Real(y0),
        Object::Real(x1),
        Object::Real(y1),
    ])
}

fn assert_close(a: f32, b: f32) {
    assert!((a - b).abs() < 0.01, "expected {b}, got {a}");
}

fn page_ids(doc: &Document) -> Vec<ObjectId> {
    doc.get_pages().into_values().collect()
}

#[test]
fn crop_uses_existing_cropbox_and_respects_rotation() {
    // 0°: 以已有 CropBox 为基准，而不是从 MediaBox 重新裁一个更大的框。
    let mut doc = simple_pdf(1, "0 0 1 1 re f");
    let id = page_ids(&doc)[0];
    {
        let d = doc.get_dictionary_mut(id).unwrap();
        d.set("MediaBox", box4(0.0, 0.0, 400.0, 400.0));
        d.set("CropBox", box4(100.0, 100.0, 300.0, 300.0));
    }
    pdfops::crop_pages(&mut doc, 10.0, 20.0, 30.0, 40.0).unwrap();
    let c = pdfops::page_cropbox(&doc, id);
    assert_close(c.x0, 130.0);
    assert_close(c.x1, 260.0);
    assert_close(c.y0, 120.0);
    assert_close(c.y1, 290.0);

    // 90°：显示方向的“上/下/左/右”分别对应原页的左/右/下/上。
    let mut doc = simple_pdf(1, "0 0 1 1 re f");
    let id = page_ids(&doc)[0];
    {
        let d = doc.get_dictionary_mut(id).unwrap();
        d.set("MediaBox", box4(0.0, 0.0, 400.0, 400.0));
        d.set("CropBox", box4(100.0, 100.0, 300.0, 300.0));
        d.set("Rotate", Object::Integer(90));
    }
    pdfops::crop_pages(&mut doc, 10.0, 20.0, 30.0, 40.0).unwrap();
    let c = pdfops::page_cropbox(&doc, id);
    assert_close(c.x0, 110.0);
    assert_close(c.x1, 280.0);
    assert_close(c.y0, 130.0);
    assert_close(c.y1, 260.0);
}

#[test]
fn unify_scales_existing_cropbox_and_height_only_is_uniform() {
    let mut doc = simple_pdf(1, "0 0 1 1 re f");
    let id = page_ids(&doc)[0];
    {
        let d = doc.get_dictionary_mut(id).unwrap();
        d.set("MediaBox", box4(0.0, 0.0, 400.0, 400.0));
        d.set("CropBox", box4(100.0, 100.0, 300.0, 300.0));
    }
    pdfops::unify_size(&mut doc, None, Some(200.0)).unwrap();
    let mb = pdfops::page_mediabox(&doc, id);
    assert_close(mb.width(), 200.0);
    assert_close(mb.height(), 200.0);
    let c = pdfops::page_cropbox(&doc, id);
    assert_close(c.x0, 50.0);
    assert_close(c.x1, 150.0);
    assert_close(c.y0, 50.0);
    assert_close(c.y1, 150.0);

    // 只给高度也必须等比缩放（原实现只缩 y 会把内容拉变形）。
    let mut doc = simple_pdf(1, "0 0 1 1 re f");
    let id = page_ids(&doc)[0];
    doc.get_dictionary_mut(id)
        .unwrap()
        .set("MediaBox", box4(0.0, 0.0, 400.0, 200.0));
    pdfops::unify_size(&mut doc, None, Some(100.0)).unwrap();
    let mb = pdfops::page_mediabox(&doc, id);
    assert_close(mb.width(), 200.0);
    assert_close(mb.height(), 100.0);
}

#[test]
fn unify_nonuniform_on_rotated_page_scales_the_right_axis() {
    let mut doc = simple_pdf(1, "BT /F1 12 Tf (x) Tj ET");
    let id = page_ids(&doc)[0];
    {
        let d = doc.get_dictionary_mut(id).unwrap();
        d.set("MediaBox", box4(0.0, 0.0, 600.0, 800.0));
        d.set("Rotate", Object::Integer(90));
    }
    // 显示方向目标是 595 宽 × 842 高；旋转后显示的宽来自用户坐标 y，高来自 x。
    pdfops::unify_size(&mut doc, Some(595.0), Some(842.0)).unwrap();
    let mb = pdfops::page_mediabox(&doc, id);
    assert_close(mb.width(), 842.0);
    assert_close(mb.height(), 595.0);
    let content = String::from_utf8_lossy(&doc.get_page_content(id).unwrap()).into_owned();
    assert!(content.contains("1.403333 0 0 0.743750"), "旋转页非等比矩阵方向不对: {content}");
}

fn inherited_resources_pdf() -> Document {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let font_id = font(&mut doc);
    let cid = doc.add_object(Stream::new(
        Dictionary::new(),
        b"BT /F1 12 Tf 72 700 Td (Inherited) Tj ET".to_vec(),
    ));
    let mut page = Dictionary::new();
    page.set("Type", Object::Name(b"Page".to_vec()));
    page.set("Parent", Object::Reference(pages_id));
    page.set("Contents", Object::Reference(cid));
    let pid = doc.add_object(page);

    let mut gs = Dictionary::new();
    gs.set("Type", Object::Name(b"ExtGState".to_vec()));
    gs.set("ca", Object::Real(0.5));
    let gs_id = doc.add_object(gs);
    let mut gss = Dictionary::new();
    gss.set("GSwm", Object::Reference(gs_id));

    let mut res = Dictionary::new();
    res.set("Font", {
        let mut f = Dictionary::new();
        f.set("F1", Object::Reference(font_id));
        Object::Dictionary(f)
    });
    res.set("ExtGState", Object::Dictionary(gss));

    let mut pd = Dictionary::new();
    pd.set("Type", Object::Name(b"Pages".to_vec()));
    pd.set("Kids", Object::Array(vec![Object::Reference(pid)]));
    pd.set("Count", Object::Integer(1));
    pd.set("MediaBox", box4(0.0, 0.0, 595.0, 842.0));
    pd.set("Resources", Object::Dictionary(res));
    doc.objects.insert(pages_id, Object::Dictionary(pd));

    let mut cat = Dictionary::new();
    cat.set("Type", Object::Name(b"Catalog".to_vec()));
    cat.set("Pages", Object::Reference(pages_id));
    let cat_id = doc.add_object(cat);
    doc.trailer.set("Root", Object::Reference(cat_id));
    doc
}

#[test]
fn watermark_and_pagenum_keep_inherited_resources_and_avoid_name_collisions() {
    let mut doc = inherited_resources_pdf();
    let id = page_ids(&doc)[0];
    textops::watermark(&mut doc, "DRAFT", 48.0, 45.0, 0.15).unwrap();
    textops::page_numbers(&mut doc, "Page {n}", 10.0, "bottom-center", 1, 24.0).unwrap();

    let d = doc.get_dictionary(id).unwrap();
    let res = d.get(b"Resources").unwrap().as_dict().unwrap();
    let fonts = res.get(b"Font").unwrap().as_dict().unwrap();
    assert!(fonts.has(b"F1"), "原有字体 F1 必须保留");
    assert!(fonts.has(b"Fwm"), "应追加水印字体");
    assert!(fonts.has(b"Fnum"), "应追加页码字体");
    let gss = res.get(b"ExtGState").unwrap().as_dict().unwrap();
    assert!(gss.has(b"GSwm"), "原有 GSwm 不能被覆盖");
    assert!(gss.has(b"GSwm1"), "名字冲突时应另起新资源名");

    let content = String::from_utf8_lossy(&doc.get_page_content(id).unwrap()).into_owned();
    assert!(content.contains("/F1 12 Tf"), "原内容流引用应仍然有效");
    assert!(content.contains("/GSwm1 gs"), "水印内容应使用新资源名");
}

#[test]
fn info_and_meta_roundtrip_chinese_titles_and_support_clearing() {
    let dir = temp_dir("meta");
    let input = dir.join("in.pdf");
    let mut doc = simple_pdf(1, "BT /F1 12 Tf (x) Tj ET");
    let mut info = Dictionary::new();
    info.set("Title", lopdf::text_string("中文标题测试"));
    let info_id = doc.add_object(info);
    doc.trailer.set("Info", Object::Reference(info_id));
    doc.save(&input).unwrap();

    let text = jobs::run_info(&[input.clone()]);
    assert!(text.contains("中文标题测试"), "info 应正确解 UTF-16BE: {text}");
    assert!(!text.contains('\u{fffd}'), "不应出现替换字符: {text}");

    let tsv = dir.join("meta.tsv");
    meta::export(&[input.clone()], &tsv).unwrap();
    let s = std::fs::read_to_string(&tsv).unwrap();
    assert!(s.contains("中文标题测试"));

    let s2 = s.replace("中文标题测试", "新标题");
    std::fs::write(&tsv, s2).unwrap();
    meta::import(&tsv, Some(&dir)).unwrap();
    let text = jobs::run_info(&[input.clone()]);
    assert!(text.contains("新标题"), "导入后的中文标题应可读: {text}");

    let s3 = s.replace("中文标题测试", "");
    std::fs::write(&tsv, s3).unwrap();
    meta::import(&tsv, Some(&dir)).unwrap();
    let text = jobs::run_info(&[input.clone()]);
    assert!(!text.contains("新标题"), "TSV 留空应能清空旧字段: {text}");
    let _ = std::fs::remove_dir_all(&dir);
}

fn bookmark_doc() -> (Document, ObjectId) {
    let mut doc = simple_pdf(1, "BT /F1 12 Tf (x) Tj ET");
    let page_id = page_ids(&doc)[0];
    let root_id = doc.add_object(Dictionary::new());
    let action_id = {
        let mut a = Dictionary::new();
        a.set("S", Object::Name(b"GoTo".to_vec()));
        a.set(
            "D",
            Object::Array(vec![
                Object::Reference(page_id),
                Object::Name(b"FitH".to_vec()),
                Object::Integer(700),
            ]),
        );
        doc.add_object(a)
    };
    let item2_id = {
        let mut it = Dictionary::new();
        it.set("Title", Object::string_literal("Indirect action item"));
        it.set("Parent", Object::Reference(root_id));
        it.set("A", Object::Reference(action_id));
        doc.add_object(it)
    };
    let item1_id = {
        let mut it = Dictionary::new();
        it.set(
            "Title",
            Object::String(b"Caf\xe9 r\xe9sum\xe9".to_vec(), lopdf::StringFormat::Literal),
        );
        it.set("Parent", Object::Reference(root_id));
        it.set("Next", Object::Reference(item2_id));
        it.set(
            "Dest",
            Object::Array(vec![Object::Reference(page_id), Object::Name(b"Fit".to_vec())]),
        );
        doc.add_object(it)
    };
    {
        let r = doc.get_dictionary_mut(root_id).unwrap();
        r.set("Type", Object::Name(b"Outlines".to_vec()));
        r.set("First", Object::Reference(item1_id));
        r.set("Last", Object::Reference(item2_id));
        r.set("Count", Object::Integer(2));
    }
    doc.catalog_mut()
        .unwrap()
        .set("Outlines", Object::Reference(root_id));
    (doc, root_id)
}

#[test]
fn bookmarks_decode_pdfdocencoding_and_indirect_actions() {
    let (doc, _) = bookmark_doc();
    let rows = bookmarks::rows_from_document(&doc);
    assert_eq!(rows.len(), 2);
    let expected = lopdf::decode_text_string(&Object::String(
        b"Caf\xe9 r\xe9sum\xe9".to_vec(),
        lopdf::StringFormat::Literal,
    ))
    .unwrap();
    assert_eq!(rows[0].title, expected);
    assert!(!rows[0].title.contains('\u{fffd}'));
    assert_eq!(rows[0].page, Some(1));
    assert_eq!(rows[1].page, Some(1), "间接 /A 引用的目标页不能丢");
}

#[test]
fn outline_count_is_visible_descendants_not_immediate_children() {
    let mut doc = simple_pdf(1, "BT /F1 (x) Tj ET");
    let total = doc.get_pages().len() as u32;
    let row = |level: usize, title: &str, page: u32, collapse: bool| bookmarks::BmRow {
        level,
        title: title.into(),
        page: Some(page),
        collapse,
    };
    let rows = vec![
        row(1, "A", 1, false),
        row(2, "B", 1, false),
        row(3, "C", 1, false),
        row(2, "D", 1, false),
        row(1, "E", 1, true),
        row(2, "F", 1, false),
    ];
    bookmarks::apply_rows(&mut doc, &rows, false).unwrap();
    let root_id = doc.catalog().unwrap().get(b"Outlines").unwrap().as_reference().unwrap();
    let count_of = |doc: &Document, id: ObjectId| -> i64 {
        doc.get_dictionary(id)
            .unwrap()
            .get(b"Count")
            .unwrap()
            .as_i64()
            .unwrap()
    };
    assert_eq!(count_of(&doc, root_id), 5);
    let a = doc.get_dictionary(root_id).unwrap().get(b"First").unwrap().as_reference().unwrap();
    let e = doc.get_dictionary(a).unwrap().get(b"Next").unwrap().as_reference().unwrap();
    let b = doc.get_dictionary(a).unwrap().get(b"First").unwrap().as_reference().unwrap();
    assert_eq!(count_of(&doc, a), 3, "A 下面 B/C/D 都可见");
    assert_eq!(count_of(&doc, b), 1);
    assert_eq!(count_of(&doc, e), -1, "关闭节点 Count 为负，绝对值等于重新打开后的可见数");
    let _ = total;
}

fn add_image(
    doc: &mut Document,
    width: i64,
    height: i64,
    raw: &[u8],
    predictor: Option<Dictionary>,
) -> ObjectId {
    let mut s = Stream::new(Dictionary::new(), raw.to_vec());
    s.compress().unwrap();
    {
        let d = &mut s.dict;
        d.set("Type", Object::Name(b"XObject".to_vec()));
        d.set("Subtype", Object::Name(b"Image".to_vec()));
        d.set("Width", Object::Integer(width));
        d.set("Height", Object::Integer(height));
        d.set("ColorSpace", Object::Name(b"DeviceRGB".to_vec()));
        d.set("BitsPerComponent", Object::Integer(8));
        if let Some(p) = predictor {
            d.set("DecodeParms", Object::Dictionary(p));
        }
    }
    doc.add_object(Object::Stream(s))
}

#[test]
fn images_export_skips_predictor_and_uses_unique_names() {
    pdfscalpel::i18n::set_lang(pdfscalpel::i18n::Lang::ZhHans);
    let mut doc = simple_pdf(1, "q Q");
    let page_id = page_ids(&doc)[0];
    // 4x2 RGB，PNG Predictor 12，每行一个 0 号 filter 字节。
    let row0 = [255u8, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255];
    let row1 = [0u8, 0, 0, 255, 255, 0, 0, 255, 255, 255, 0, 255];
    let mut raw = Vec::new();
    raw.push(0);
    raw.extend_from_slice(&row0);
    raw.push(0);
    raw.extend_from_slice(&row1);
    let mut parms = Dictionary::new();
    parms.set("Predictor", Object::Integer(12));
    parms.set("Colors", Object::Integer(3));
    parms.set("BitsPerComponent", Object::Integer(8));
    parms.set("Columns", Object::Integer(4));
    let img_p = add_image(&mut doc, 4, 2, &raw, Some(parms));
    let img_a = add_image(&mut doc, 2, 2, &[255, 0, 0, 255, 0, 0, 255, 0, 0, 255, 0, 0], None);
    let img_b = add_image(&mut doc, 2, 2, &[0, 0, 255, 0, 0, 255, 0, 0, 255, 0, 0, 255], None);
    let content = b"q /ImP Do Q q /ImA Do Q q /ImB Do Q";
    let cid = doc.add_object(Stream::new(Dictionary::new(), content.to_vec()));
    let mut xo = Dictionary::new();
    xo.set("ImP", Object::Reference(img_p));
    xo.set("ImA", Object::Reference(img_a));
    xo.set("ImB", Object::Reference(img_b));
    let mut res = Dictionary::new();
    res.set("XObject", Object::Dictionary(xo));
    {
        let d = doc.get_dictionary_mut(page_id).unwrap();
        d.set("Contents", Object::Reference(cid));
        d.set("Resources", Object::Dictionary(res));
        d.set("MediaBox", box4(0.0, 0.0, 200.0, 200.0));
    }
    let dir = temp_dir("img");
    let input = dir.join("in.pdf");
    doc.save(&input).unwrap();
    let out = dir.join("out");
    let rep = images_export::run_export(&input, &out, "1-", 0).unwrap();
    assert!(rep.contains("DecodeParms") && rep.contains("Predictor"), "{rep}");
    assert!(rep.contains("导出 2 张"), "{rep}");
    let names: Vec<String> = std::fs::read_dir(&out)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
        .collect();
    assert_eq!(names.len(), 2, "两张同尺寸图片不能互相覆盖: {names:?}");
    assert!(names.iter().all(|n| n.contains("_obj")), "{names:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn image_watermark_candidate_carries_real_preview() {
    let mut doc = simple_pdf(2, "q /Im0 Do Q");
    let ids = page_ids(&doc);
    let red = [255u8, 0, 0, 255, 0, 0, 255, 0, 0, 255, 0, 0];
    let img = add_image(&mut doc, 2, 2, &red, None);
    // 两页使用同一个 Image XObject，并保持相同位置/资源名。
    for pid in &ids {
        let mut xo = Dictionary::new();
        xo.set("Im0", Object::Reference(img));
        let mut res = Dictionary::new();
        res.set("XObject", Object::Dictionary(xo));
        let d = doc.get_dictionary_mut(*pid).unwrap();
        d.set("Resources", Object::Dictionary(res));
    }
    let cands = watermark::detect(&doc, 2).unwrap();
    let c = cands
        .iter()
        .find(|c| c.kind == watermark::BlockKind::Image)
        .expect("应识别出图片型水印候选");
    assert_eq!(c.image_id, Some(img), "候选必须携带真实图片对象号，界面才能画缩略图");
    let preview = images_export::image_preview(&doc, img, 160).unwrap();
    assert_eq!(preview.dimensions(), (2, 2));
    assert_eq!(preview.get_pixel(0, 0).0, [255, 0, 0, 255]);
}

fn stamp() -> Object {
    let mut d = Dictionary::new();
    d.set("Type", Object::Name(b"Annot".to_vec()));
    d.set("Subtype", Object::Name(b"Stamp".to_vec()));
    d.set("Rect", box4(10.0, 10.0, 120.0, 60.0));
    d.set("Contents", Object::string_literal("APPROVED - not a watermark"));
    Object::Dictionary(d)
}

#[test]
fn wm_remove_keeps_annotations_unless_explicitly_requested_and_dryrun_counts_them() {
    let mut doc = simple_pdf(
        2,
        "BT /F1 12 Tf 72 700 Td (SECRET DRAFT) Tj ET 0 0 100 100 re f",
    );
    let ids = page_ids(&doc);
    doc.get_dictionary_mut(ids[0])
        .unwrap()
        .set("Annots", Object::Array(vec![stamp(), stamp()]));
    doc.get_dictionary_mut(ids[1])
        .unwrap()
        .set("Annots", Object::Array(vec![stamp()]));

    let mut opt = watermark::RemoveOptions {
        min_score: None,
        ids: None,
        text: Some("SECRET DRAFT".into()),
        include_review: false,
        include_logo: false,
        remove_annots: false,
        dry_run: true,
    };
    let rep = watermark::remove(&mut doc, &opt).unwrap();
    assert_eq!(rep.annots_removed, 0, "默认不能顺带删注释水印");

    opt.remove_annots = true;
    let rep = watermark::remove(&mut doc, &opt).unwrap();
    assert_eq!(rep.annots_removed, 3, "dry-run 应按实际注释数量计数（不是每页 +1）");
    assert!(doc.get_dictionary(ids[0]).unwrap().has(b"Annots"), "dry-run 不能改文档");

    opt.dry_run = false;
    opt.remove_annots = false;
    watermark::remove(&mut doc, &opt).unwrap();
    for id in &ids {
        assert!(doc.get_dictionary(*id).unwrap().has(b"Annots"), "默认删除文字不能碰注释");
    }

    // opt-in 时才真正删除
    let mut doc2 = simple_pdf(
        2,
        "BT /F1 12 Tf 72 700 Td (SECRET DRAFT) Tj ET 0 0 100 100 re f",
    );
    let ids2 = page_ids(&doc2);
    doc2.get_dictionary_mut(ids2[0])
        .unwrap()
        .set("Annots", Object::Array(vec![stamp(), stamp()]));
    doc2.get_dictionary_mut(ids2[1])
        .unwrap()
        .set("Annots", Object::Array(vec![stamp()]));
    let mut opt2 = watermark::RemoveOptions {
        min_score: None,
        ids: None,
        text: Some("SECRET DRAFT".into()),
        include_review: false,
        include_logo: false,
        remove_annots: true,
        dry_run: false,
    };
    let rep2 = watermark::remove(&mut doc2, &opt2).unwrap();
    assert_eq!(rep2.annots_removed, 3);
    opt2.remove_annots = false;
    let _ = opt2;
}

#[test]
fn destructive_actions_refuse_same_path_but_ordinary_edits_allow_it() {
    pdfscalpel::i18n::set_lang(pdfscalpel::i18n::Lang::ZhHans);
    let dir = temp_dir("policy");
    let path = dir.join("doc.pdf");
    simple_pdf(1, "BT /F1 12 Tf 72 700 Td (Overwrite test) Tj ET")
        .save(&path)
        .unwrap();
    let before = std::fs::read(&path).unwrap();

    // 普通编辑：显式 -o 指向输入文件应允许，并且原子写入后仍是合法 PDF。
    jobs::run_unify(&[path.clone()], None, None, Some("a4"), Some(&path)).unwrap();
    assert_ne!(before, std::fs::read(&path).unwrap());
    assert_eq!(Document::load(&path).unwrap().get_pages().len(), 1);
    let after_edit = std::fs::read(&path).unwrap();

    // 破坏性操作：拒绝同路径，原文件字节不变。
    let err = jobs::run_wm_remove(
        &path,
        &path,
        &[],
        None,
        Some("Overwrite"),
        false,
        false,
        false,
        false,
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("拒绝覆盖"), "{err}");
    assert_eq!(after_edit, std::fs::read(&path).unwrap());

    let args = stream::ReplaceArgs {
        input: &path,
        pattern: r"\(x\)",
        repl: "(y)",
        spec: "1-",
        out: &path,
        dry_run: false,
        expect: None,
        expand: false,
        preview: 3,
        render_check: false,
        width: 300,
        force: true,
    };
    let err = stream::run_replace(&args).unwrap_err().to_string();
    assert!(err.contains("拒绝覆盖"), "force 也不能放开危险操作: {err}");
    assert_eq!(after_edit, std::fs::read(&path).unwrap());

    let err = bookmarks::run_export(&path, &path).unwrap_err().to_string();
    assert!(err.contains("拒绝覆盖"), "{err}");
    assert_eq!(after_edit, std::fs::read(&path).unwrap());

    let tsv = dir.join("b.tsv");
    std::fs::write(&tsv, "序号\t层级\t标题\t页码\t折叠\n").unwrap();
    let b = dir.join("b.pdf");
    simple_pdf(1, "BT /F1 12 Tf (x) Tj ET").save(&b).unwrap();
    let before_b = std::fs::read(&b).unwrap();
    let err = bookmarks::run_import(&b, &tsv, &b, false).unwrap_err().to_string();
    assert!(err.contains("拒绝覆盖"), "{err}");
    assert_eq!(before_b, std::fs::read(&b).unwrap());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn page_plan_save_order_reorders_pages_and_validates() {
    let mut doc = simple_pdf(4, "");
    let ids = page_ids(&doc);
    for (i, id) in ids.iter().enumerate() {
        let text = format!("BT /F1 12 Tf 72 700 Td (Page {}) Tj ET", i + 1);
        let cid = doc.add_object(Stream::new(Dictionary::new(), text.into_bytes()));
        doc.get_dictionary_mut(*id)
            .unwrap()
            .set("Contents", Object::Reference(cid));
    }
    let dir = temp_dir("pagestudio");
    let input = dir.join("in.pdf");
    doc.save(&input).unwrap();
    let out = dir.join("out.pdf");
    let n = pagestudio::save_order(&input, &[2, 0, 3], &out).unwrap();
    assert_eq!(n, 3);
    let saved = Document::load(&out).unwrap();
    let saved_ids: Vec<ObjectId> = saved.get_pages().into_values().collect();
    assert_eq!(saved_ids.len(), 3);
    for (i, &original) in [2usize, 0, 3].iter().enumerate() {
        let content = String::from_utf8_lossy(&saved.get_page_content(saved_ids[i]).unwrap()).into_owned();
        assert!(content.contains(&format!("(Page {})", original + 1)), "第 {i} 页应为原第 {} 页: {content}", original + 1);
    }
    // 重复页/越界页拒绝；失败不能留下目标文件。
    let bad = dir.join("bad.pdf");
    assert!(pagestudio::save_order(&input, &[0, 0], &bad).is_err());
    assert!(!bad.exists());
    assert!(pagestudio::save_order(&input, &[], &bad).is_err());
    assert!(pagestudio::save_order(&input, &[9], &bad).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}
