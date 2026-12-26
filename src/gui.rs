//! PdfScalpel 图形界面（egui / eframe）。
//!
//! 界面只是薄薄一层：所有实际操作都走 jobs.rs，与命令行完全一致，
//! 因此不会出现「GUI 能做、CLI 做不到」或两边结果不同的情况。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::jobs;
use crate::pagestudio::{self, PagePlan};
use crate::render;
use crate::watermark;

#[derive(PartialEq, Eq, Clone, Copy)]
pub enum Tab {
    Inspect,
    Viewer,
    Page,
    Images,
    Meta,
    Watermark,
    Annotate,
    Stream,
    Bookmarks,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ViewerMode {
    Single,
    Double,
    Book,
}

const ROLE_FILTERS: [watermark::Role; 3] = [
    watermark::Role::Watermark,
    watermark::Role::NeedsReview,
    watermark::Role::LogoLike,
];
const KIND_FILTERS: [watermark::BlockKind; 5] = [
    watermark::BlockKind::Text,
    watermark::BlockKind::Image,
    watermark::BlockKind::Form,
    watermark::BlockKind::Vector,
    watermark::BlockKind::Other,
];

fn role_filter_index(role: watermark::Role) -> usize {
    match role {
        watermark::Role::Watermark => 0,
        watermark::Role::NeedsReview => 1,
        watermark::Role::LogoLike => 2,
    }
}

fn kind_filter_index(kind: watermark::BlockKind) -> usize {
    match kind {
        watermark::BlockKind::Text => 0,
        watermark::BlockKind::Image => 1,
        watermark::BlockKind::Form => 2,
        watermark::BlockKind::Vector => 3,
        watermark::BlockKind::Other => 4,
    }
}

/// 「内容 / 缩略图」列里的三类值，与界面实际显示的内容一一对应。
fn content_filter_index(c: &watermark::Candidate) -> usize {
    if c.kind == watermark::BlockKind::Image {
        1
    } else if c.kind == watermark::BlockKind::Form || c.text.is_empty() {
        2
    } else {
        0
    }
}

/// 去水印候选表格的列筛选器（类似 Access 数据表列头的下拉筛选）。
#[derive(Clone)]
pub struct WmFilters {
    pub role: [bool; 3],
    pub kind: [bool; 5],
    pub content: [bool; 3],
    pub text_query: String,
}

impl WmFilters {
    pub fn new() -> Self {
        Self {
            role: [true; 3],
            kind: [true; 5],
            content: [true; 3],
            text_query: String::new(),
        }
    }

    pub fn clear_all(&mut self) {
        *self = Self::new();
    }

    fn role_active(&self) -> bool {
        self.role.iter().any(|v| !*v)
    }

    fn kind_active(&self) -> bool {
        self.kind.iter().any(|v| !*v)
    }

    fn content_active(&self) -> bool {
        self.content.iter().any(|v| !*v) || !self.text_query.trim().is_empty()
    }

    fn any_active(&self) -> bool {
        self.role_active() || self.kind_active() || self.content_active()
    }

    pub fn matches(&self, c: &watermark::Candidate) -> bool {
        if !self.role[role_filter_index(c.role)] {
            return false;
        }
        if !self.kind[kind_filter_index(c.kind)] {
            return false;
        }
        if !self.content[content_filter_index(c)] {
            return false;
        }
        let q = self.text_query.trim().to_lowercase();
        if !q.is_empty() && !c.text.to_lowercase().contains(&q) {
            return false;
        }
        true
    }
}

/// 一个 PDF 在「页面工作台」里的独立编辑会话。
pub struct PageWork {
    pub plan: PagePlan,
    /// 缩略图缓存：下标是“原始页序号”。
    pub thumbs: Vec<Option<egui::TextureHandle>>,
    pub thumb_errors: Vec<Option<String>>,
    pub range_input: String,
    pub range_error: Option<String>,
    /// Shift 连选的锚点：原始页序号。
    pub anchor: Option<usize>,
    pub out_path: String,
    pub overwrite: bool,
    /// 最近一次保存时对应的页序；用来判断是否还有未保存变更。
    pub saved_order: Vec<usize>,
    /// 正在被拖动的原始页序号。
    pub dragging: Option<usize>,
    pub notice: Option<String>,
}

impl PageWork {
    pub fn new(file: &Path, total: usize) -> Self {
        let stem = file
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "document".into());
        let default_out = file.with_file_name(format!("{stem}_edited.pdf"));
        Self {
            plan: PagePlan::new(total),
            thumbs: vec![None; total],
            thumb_errors: vec![None; total],
            range_input: String::new(),
            range_error: None,
            anchor: None,
            out_path: default_out.display().to_string(),
            overwrite: false,
            saved_order: (0..total).collect(),
            dragging: None,
            notice: None,
        }
    }

    pub fn is_dirty(&self) -> bool {
        self.plan.order() != self.saved_order.as_slice()
    }

    fn rebase_after_overwrite(&mut self, total: usize) {
        self.plan = PagePlan::new(total);
        self.thumbs = vec![None; total];
        self.thumb_errors = vec![None; total];
        self.saved_order = (0..total).collect();
        self.anchor = None;
        self.dragging = None;
        self.range_input.clear();
        self.range_error = None;
        self.notice = Some(format!("已覆盖原文件并重置为新基线（{total} 页）"));
    }
}

pub struct AppState {
    pub files: Vec<PathBuf>,
    pub selected: usize,
    pub batch_all: bool,
    pub path_input: String,
    pub out_dir: String,
    pub tab: Tab,
    pub log: Vec<String>,

    // 页面处理
    pub paper: String,
    // 图片转 PDF 的纸张（与页面处理的 paper 分开，auto 与 a4 不能共用）
    pub img_paper: String,
    pub width_mm: String,
    pub height_mm: String,
    pub crop_top: String,
    pub crop_bottom: String,
    pub crop_left: String,
    pub crop_right: String,
    pub rotate_deg: String,
    pub pages: String,
    pub split_every: String,
    pub split_ranges: String,

    // 图片转 PDF
    pub dpi: String,
    pub margin_mm: String,

    // 属性 / 解密
    pub tsv_path: String,
    pub password: String,

    // 去水印
    pub cands: Vec<watermark::Candidate>,
    pub wm_filters: WmFilters,
    pub cand_file: Option<PathBuf>,
    pub cand_thumbs: Vec<Option<egui::TextureHandle>>,
    pub cand_thumb_errors: Vec<Option<String>>,
    pub cand_total: usize,
    pub marks: Vec<bool>,
    pub rm_min_score: String,
    pub rm_text: String,
    pub include_review: bool,
    pub include_logo: bool,
    pub remove_annots: bool,

    // 页面预览
    pub show_preview: bool,
    pub preview_width: String,
    pub page_pick: usize,
    pub thumb_key: u64,
    pub thumb: Option<egui::TextureHandle>,
    pub thumb_boxes: Vec<(usize, (f32, f32, f32, f32), bool)>,
    pub engine: Option<render::Engine>,
    pub engine_failed: bool,
    pub doc_rev: u64,

    // PDF 阅读器（单页渲染，resize 时按需重渲染）
    pub view_file: Option<PathBuf>,
    pub view_page: usize,
    pub view_total: usize,
    pub view_zoom: f32,
    pub view_mode: ViewerMode,
    pub view_tex: Option<egui::TextureHandle>,
    pub view_key: Option<(PathBuf, usize, u32, ViewerMode)>,
    pub view_error: Option<String>,

    // PdfPageStudio 页面工作台
    pub page_works: HashMap<PathBuf, PageWork>,
    pub work_thumb_w: f32,
    pub show_page_tools: bool,

    // 内容流面板
    pub st_pattern: String,
    pub st_with: String,
    pub st_pages: String,
    pub st_expect: String,
    pub st_out: String,
    pub st_expand: bool,
    pub st_render_check: bool,

    // 书签面板
    pub bm_edits: Vec<BmEdit>,
    pub bm_total: u32,
    pub bm_sel: usize,
    pub bm_out: String,
    pub bm_from: String,
    pub bm_loaded_from: String,

    // 图像导出
    pub ex_outdir: String,
    pub ex_pages: String,
    pub ex_min_px: String,

    // 加水印 / 页码
    pub wm_text: String,
    pub wm_size: String,
    pub wm_angle: String,
    pub wm_opacity: String,
    pub pn_format: String,
    pub pn_size: String,
    pub pn_pos: String,
    pub pn_start: String,
}

fn f(s: &str, d: f32) -> f32 {
    s.trim().replace('，', ",").parse().unwrap_or(d)
}
fn i(s: &str, d: i64) -> i64 {
    s.trim().parse().unwrap_or(d)
}
fn u(s: &str, d: usize) -> usize {
    s.trim().parse().unwrap_or(d)
}

fn pick_pdf_files(multi: bool) -> Vec<PathBuf> {
    let dialog = rfd::FileDialog::new().add_filter("PDF", &["pdf"]);
    if multi {
        dialog.pick_files().unwrap_or_default()
    } else {
        dialog.pick_file().into_iter().collect()
    }
}

fn open_pdf_dialog(st: &mut AppState, multi: bool) {
    let picked = pick_pdf_files(multi);
    if let Some(first) = picked.first().cloned() {
        st.add_files(picked);
        if matches!(st.tab, Tab::Viewer | Tab::Page) {
            if let Some(i) = st.files.iter().position(|p| p == &first) {
                st.selected = i;
            }
        }
    }
}

impl AppState {
    pub fn new_with(files: Vec<PathBuf>, tab: Option<Tab>, auto_detect: bool) -> Self {
        let mut st = AppState {
            files,
            selected: 0,
            batch_all: false,
            path_input: String::new(),
            out_dir: String::new(),
            tab: tab.unwrap_or(Tab::Viewer),
            log: Vec::new(),
            paper: "a4".into(),
            img_paper: "auto".into(),
            width_mm: String::new(),
            height_mm: String::new(),
            crop_top: "0".into(),
            crop_bottom: "0".into(),
            crop_left: "0".into(),
            crop_right: "0".into(),
            rotate_deg: "90".into(),
            pages: "1".into(),
            split_every: "1".into(),
            split_ranges: String::new(),
            dpi: "150".into(),
            margin_mm: "0".into(),
            tsv_path: String::new(),
            password: String::new(),
            cands: Vec::new(),
            wm_filters: WmFilters::new(),
            cand_file: None,
            cand_thumbs: Vec::new(),
            cand_thumb_errors: Vec::new(),
            cand_total: 0,
            marks: Vec::new(),
            rm_min_score: String::new(),
            rm_text: String::new(),
            include_review: false,
            include_logo: false,
            remove_annots: false,
            show_preview: true,
            preview_width: "900".into(),
            page_pick: 1,
            thumb_key: 0,
            thumb: None,
            thumb_boxes: Vec::new(),
            engine: None,
            engine_failed: false,
            doc_rev: 0,
            view_file: None,
            view_page: 1,
            view_total: 0,
            view_zoom: 1.0,
            view_mode: ViewerMode::Single,
            view_tex: None,
            view_key: None,
            view_error: None,
            page_works: HashMap::new(),
            work_thumb_w: 150.0,
            show_page_tools: false,
            st_pattern: String::new(),
            st_with: String::new(),
            st_pages: "1-".into(),
            st_expect: String::new(),
            st_out: String::new(),
            st_expand: false,
            st_render_check: false,
            bm_edits: Vec::new(),
            bm_total: 0,
            bm_sel: 0,
            bm_out: String::new(),
            bm_from: String::new(),
            bm_loaded_from: String::new(),
            ex_outdir: "./out".into(),
            ex_pages: "1-".into(),
            ex_min_px: "0".into(),
            wm_text: "DRAFT".into(),
            wm_size: "48".into(),
            wm_angle: "45".into(),
            wm_opacity: "0.15".into(),
            pn_format: "{n} / {total}".into(),
            pn_size: "10".into(),
            pn_pos: "bottom-center".into(),
            pn_start: "1".into(),
        };
        st.push_log(format!(
            "PdfScalpel 就绪。载入 {} 个文件；可直接把 PDF 拖进窗口。",
            st.files.len()
        ));
        if auto_detect {
            if let Some(f0) = st.one() {
                match jobs::run_wm_detect(&f0) {
                    Ok((txt, cands, total)) => {
                        st.push_log(txt);
                        let n = cands.len();
                        st.cands = cands;
                        st.cand_file = Some(f0.clone());
                        st.cand_thumbs = vec![None; n];
                        st.cand_thumb_errors = vec![None; n];
                        st.cand_total = total;
                        st.marks = vec![false; n];
                    }
                    Err(e) => st.push_log(format!("识别失败: {e}")),
                }
            }
        }
        st
    }

    pub fn push_log(&mut self, s: impl Into<String>) {
        for line in s.into().lines() {
            if !line.trim().is_empty() {
                self.log.push(line.to_string());
            }
        }
        if self.log.len() > 2000 {
            let cut = self.log.len() - 2000;
            self.log.drain(0..cut);
        }
    }

    pub fn act(&mut self, r: anyhow::Result<String>) {
        match r {
            Ok(s) => self.push_log(s),
            Err(e) => {
                self.push_log(format!("失败: {e}"));
                if let Some(src) = e.source() {
                    self.push_log(format!("  原因: {src}"));
                }
            }
        }
    }

    pub fn add_files(&mut self, mut v: Vec<PathBuf>) {
        if v.is_empty() {
            return;
        }
        v.retain(|p| p.exists());
        let before = self.files.len();
        for p in v {
            if !self.files.contains(&p) {
                self.files.push(p);
            }
        }
        self.push_log(format!("新增 {} 个文件", self.files.len() - before));
    }

    pub fn targets(&self) -> Vec<PathBuf> {
        if self.batch_all || self.files.len() <= 1 {
            self.files.clone()
        } else {
            self.files.get(self.selected.min(self.files.len() - 1)).into_iter().cloned().collect()
        }
    }

    pub fn one(&self) -> Option<PathBuf> {
        self.files.get(self.selected.min(self.files.len().saturating_sub(1))).cloned()
    }

    pub fn out(&self) -> Option<std::path::PathBuf> {
        let t = self.out_dir.trim();
        if t.is_empty() {
            None
        } else {
            Some(PathBuf::from(t))
        }
    }
}

fn num_field(ui: &mut egui::Ui, label: &str, v: &mut String, hint: &str) {
    ui.horizontal(|ui| {
        ui.label(label);
        ui.add(egui::TextEdit::singleline(v).desired_width(70.0).hint_text(hint));
    });
}

fn tab_button(ui: &mut egui::Ui, st: &mut AppState, t: Tab, text: &str) {
    if ui.selectable_label(st.tab == t, text).clicked() {
        st.tab = t;
    }
}

pub fn paint(ctx: &egui::Context, st: &mut AppState) {
    let dropped: Vec<PathBuf> = ctx.input(|i| {
        i.raw
            .dropped_files
            .iter()
            .filter_map(|f| f.path.clone())
            .collect()
    });
    if !dropped.is_empty() {
        st.add_files(dropped);
    }

    egui::TopBottomPanel::top("bar").show(ctx, |ui| {
        ui.horizontal(|ui| {
            ui.label("输出目录:");
            ui.add(
                egui::TextEdit::singleline(&mut st.out_dir)
                    .desired_width(220.0)
                    .hint_text("留空 = 原文件旁加后缀"),
            );
            ui.separator();
            ui.checkbox(&mut st.batch_all, "对全部文件批处理");
            ui.separator();
            tab_button(ui, st, Tab::Inspect, "查看");
            tab_button(ui, st, Tab::Page, "页面处理");
            tab_button(ui, st, Tab::Images, "图片转PDF");
            tab_button(ui, st, Tab::Meta, "属性/解密");
            tab_button(ui, st, Tab::Watermark, "去水印");
            tab_button(ui, st, Tab::Annotate, "加水印·页码");
            tab_button(ui, st, Tab::Stream, "内容流");
            tab_button(ui, st, Tab::Bookmarks, "书签");
            // 新标签追加在最后，不改变原有标签的顺序和位置。
            tab_button(ui, st, Tab::Viewer, "PDF阅读");
        });
    });

    egui::TopBottomPanel::bottom("log").resizable(true).default_height(210.0).show(ctx, |ui| {
        ui.horizontal(|ui| {
            ui.label("日志");
            if ui.small_button("清空").clicked() {
                st.log.clear();
            }
        });
        let n = st.log.len();
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .show(ui, |ui| {
                for l in &st.log {
                    ui.monospace(l);
                }
                if n > 0 {
                    let _ = n;
                }
            });
    });

    egui::SidePanel::left("files").default_width(250.0).show(ctx, |ui| {
        ui.heading("文件");
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut st.path_input)
                    .desired_width(150.0)
                    .hint_text("文件或目录路径"),
            );
            if ui.button("添加").clicked() {
                let p = st.path_input.trim().to_string();
                if !p.is_empty() {
                    match jobs::expand(&[PathBuf::from(&p)])
                        .or_else(|_| jobs::expand_images(&[PathBuf::from(&p)]))
                    {
                        Ok(v) => st.add_files(v),
                        Err(e) => st.push_log(format!("添加失败: {e}")),
                    }
                    st.path_input.clear();
                }
            }
        });
        ui.horizontal(|ui| {
            if ui.button("移除选中").clicked() && !st.files.is_empty() {
                st.files.remove(st.selected.min(st.files.len() - 1));
                if st.selected >= st.files.len() {
                    st.selected = st.files.len().saturating_sub(1);
                }
            }
            if ui.button("清空").clicked() {
                st.files.clear();
                st.selected = 0;
            }
            if ui.button("打开 PDF…").clicked() {
                open_pdf_dialog(st, true);
            }
        });
        ui.separator();
        egui::ScrollArea::vertical().show(ui, |ui| {
            let count = st.files.len();
            for idx in 0..count {
                let name = st
                    .files
                    .get(idx)
                    .and_then(|p| p.file_name().map(|s| s.to_string_lossy().to_string()))
                    .unwrap_or_default();
                if ui.selectable_label(idx == st.selected, name).clicked() {
                    st.selected = idx;
                }
            }
            if count == 0 {
                ui.weak("（把 PDF 直接拖进窗口）");
            }
        });
    });

    egui::CentralPanel::default().show(ctx, |ui| {
        if st.tab == Tab::Viewer {
            tab_viewer(ui, st);
        } else if st.tab == Tab::Page {
            tab_workbench(ui, st);
        } else {
            egui::ScrollArea::vertical().show(ui, |ui| match st.tab {
                Tab::Inspect => tab_inspect(ui, st),
                Tab::Page => {}
                Tab::Images => tab_images(ui, st),
                Tab::Meta => tab_meta(ui, st),
                Tab::Watermark => tab_watermark(ui, st),
                Tab::Annotate => tab_annotate(ui, st),
                Tab::Stream => tab_stream(ui, st),
                Tab::Bookmarks => tab_bookmarks(ui, st),
                Tab::Viewer => {}
            });
        }
    });
}

fn need_file(ui: &mut egui::Ui, st: &AppState) -> bool {
    if st.files.is_empty() {
        ui.colored_label(egui::Color32::from_rgb(200, 120, 40), "先在左侧添加文件");
        return true;
    }
    false
}

fn limit_texture_size(img: image::RgbaImage, max_side: u32) -> image::RgbaImage {
    let (w, h) = img.dimensions();
    if w.max(h) <= max_side {
        img
    } else {
        image::DynamicImage::ImageRgba8(img)
            .thumbnail(max_side, max_side)
            .to_rgba8()
    }
}

/// Ctrl + 滚轮（或触控板捏合）调整大小；只在指针位于该区域时生效，并消费滚动事件避免页面同时滚动。
fn apply_ctrl_wheel(ui: &egui::Ui, value: &mut f32, min: f32, max: f32) -> bool {
    let hovered = ui
        .input(|i| i.pointer.hover_pos())
        .is_some_and(|p| ui.max_rect().contains(p));
    if !hovered {
        return false;
    }
    let delta = ui.input(|i| {
        if !(i.modifiers.command || i.modifiers.ctrl) {
            return 0.0;
        }
        if i.raw_scroll_delta.y.abs() > 0.001 {
            i.raw_scroll_delta.y
        } else {
            i.smooth_scroll_delta.y
        }
    });
    if delta.abs() > 0.001 {
        let factor = (delta * 0.0015).exp();
        *value = (*value * factor).clamp(min, max);
        ui.input_mut(|i| {
            i.raw_scroll_delta.y = 0.0;
            i.smooth_scroll_delta.y = 0.0;
        });
        return true;
    }
    false
}

fn ensure_page_work(st: &mut AppState, file: &Path) {
    if st.page_works.contains_key(file) {
        return;
    }
    match crate::pdfops::load(file) {
        Ok(doc) => {
            let total = doc.get_pages().len();
            if total == 0 {
                st.push_log(format!("页面工作台：{} 没有页面", file.display()));
            } else {
                st.page_works
                    .insert(file.to_path_buf(), PageWork::new(file, total));
            }
        }
        Err(e) => st.push_log(format!("页面工作台打开 {} 失败: {e}", file.display())),
    }
}

fn ensure_work_thumbnails(st: &mut AppState, file: &Path, ctx: &egui::Context) {
    let need: Vec<usize> = match st.page_works.get(file) {
        Some(w) => w
            .plan
            .order()
            .iter()
            .copied()
            .filter(|&o| {
                o < w.thumbs.len() && w.thumbs[o].is_none() && w.thumb_errors[o].is_none()
            })
            .take(2)
            .collect(),
        None => return,
    };
    if need.is_empty() || !ensure_engine(st) {
        return;
    }
    let loaded: std::result::Result<Vec<image::RgbaImage>, String> = {
        let eng = st.engine.as_ref().expect("engine");
        match eng.load(file) {
            Ok(doc) => need
                .iter()
                .map(|&o| eng.render_rgba(&doc, o, 360).map_err(|e| e.to_string()))
                .collect(),
            Err(e) => Err(e.to_string()),
        }
    };
    let Some(work) = st.page_works.get_mut(file) else {
        return;
    };
    let max_tex = ctx
        .input(|i| i.raw.max_texture_side)
        .unwrap_or(2048)
        .clamp(256, 8192) as u32;
    let mut made = false;
    match loaded {
        Ok(images) => {
            for (orig, img) in need.into_iter().zip(images) {
                let img = limit_texture_size(img, max_tex);
                let (w, h) = (img.width() as usize, img.height() as usize);
                let ci = egui::ColorImage::from_rgba_unmultiplied([w, h], img.as_raw());
                let tex = ctx.load_texture(
                    format!("work_thumb_{}_{}", file.display(), orig),
                    ci,
                    egui::TextureOptions::LINEAR,
                );
                work.thumbs[orig] = Some(tex);
                work.thumb_errors[orig] = None;
                made = true;
            }
        }
        Err(e) => {
            for orig in need {
                work.thumb_errors[orig] = Some(e.clone());
            }
        }
    }
    if made {
        ctx.request_repaint();
    }
}

fn insertion_slot(pointer: egui::Pos2, rects: &[(usize, egui::Rect)], len: usize) -> usize {
    if rects.is_empty() {
        return 0;
    }
    let mut best = 0usize;
    let mut best_d = f32::INFINITY;
    for (i, (_, r)) in rects.iter().enumerate() {
        let d = r.center().distance_sq(pointer);
        if d < best_d {
            best_d = d;
            best = i;
        }
    }
    let r = rects[best].1;
    (if pointer.x < r.center().x { best } else { best + 1 }).min(len)
}

fn workbench_left(ui: &mut egui::Ui, work: &mut PageWork) {
    ui.strong("快速选择");
    ui.weak("先选择页面，再执行操作。");
    let total = work.plan.order().len();
    const LABELS: [&str; 9] = [
        "首页", "末页", "首尾", "前 2 页", "后 2 页", "奇数页", "偶数页", "全选", "反选",
    ];
    egui::Grid::new("page_quick_select")
        .num_columns(3)
        .spacing([4.0, 4.0])
        .show(ui, |ui| {
            for (i, label) in LABELS.iter().enumerate() {
                if ui
                    .add_sized([46.0, 26.0], egui::Button::new(*label))
                    .clicked()
                {
                    work.range_error = None;
                    let positions: Vec<usize> = match i {
                        0 => vec![0],
                        1 => vec![total - 1],
                        2 => {
                            if total == 1 {
                                vec![0]
                            } else {
                                vec![0, total - 1]
                            }
                        }
                        3 => (0..total.min(2)).collect(),
                        4 => (total.saturating_sub(2)..total).collect(),
                        5 => (0..total).step_by(2).collect(),
                        6 => (1..total).step_by(2).collect(),
                        7 => (0..total).collect(),
                        _ => Vec::new(),
                    };
                    if i == 7 {
                        work.plan.select_all();
                        work.anchor = work.plan.order().first().copied();
                    } else if i == 8 {
                        work.plan.invert_selection();
                        work.anchor = None;
                    } else {
                        work.plan.select_positions(&positions);
                        work.anchor = positions
                            .first()
                            .and_then(|&p| work.plan.order().get(p).copied());
                    }
                }
                if (i + 1) % 3 == 0 {
                    ui.end_row();
                }
            }
        });
    ui.separator();
    ui.strong("自定义范围");
    let mut apply = false;
    ui.horizontal(|ui| {
        let resp = ui.add(
            egui::TextEdit::singleline(&mut work.range_input)
                .desired_width(84.0)
                .hint_text("1-3,5,8-"),
        );
        if ui.button("选择").clicked() {
            apply = true;
        }
        if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            apply = true;
        }
    });
    if apply {
        match pagestudio::parse_page_range(work.range_input.trim(), total) {
            Ok(positions) => {
                work.plan.select_positions(&positions);
                work.anchor = positions
                    .first()
                    .and_then(|&p| work.plan.order().get(p).copied());
                work.range_error = None;
            }
            Err(e) => work.range_error = Some(e),
        }
    }
    ui.weak("支持 1-3,5,8-；-1=末页；-2--1=最后两页。回车或点「选择」生效。");
    if let Some(err) = &work.range_error {
        ui.colored_label(egui::Color32::from_rgb(220, 90, 60), err);
    }
    ui.separator();
    ui.weak("快捷键：Ctrl+Z 撤销 / Ctrl+Y 重做 / Ctrl+S 保存 / Del 删除所选");
}

fn workbench_center(
    ui: &mut egui::Ui,
    work: &mut PageWork,
    mut thumb_w: f32,
    engine_ok: bool,
) -> f32 {
    apply_ctrl_wheel(ui, &mut thumb_w, 96.0, 240.0);
    let order = work.plan.order().to_vec();
    let total = order.len();
    let selected = work.plan.selected().clone();
    let selected_count = work.plan.selected().len();
    ui.horizontal(|ui| {
        ui.strong("页面");
        ui.label(format!("共 {total} 页"));
        ui.strong(format!("已选 {selected_count} 页"));
    });
    ui.horizontal(|ui| {
        ui.label("缩略图大小");
        ui.add(egui::Slider::new(&mut thumb_w, 96.0..=240.0).show_value(false));
        ui.weak("Ctrl+滚轮");
    });
    ui.weak("点击缩略图选择；Shift 连选，Ctrl 增减；拖动可调整顺序；Ctrl+滚轮改变缩略图大小。保存前不会修改原文件。");
    let loaded = order
        .iter()
        .filter(|&&o| work.thumbs.get(o).and_then(|t| t.as_ref()).is_some())
        .count();
    let failed = order
        .iter()
        .filter(|&&o| work.thumb_errors.get(o).and_then(|e| e.as_ref()).is_some())
        .count();
    if !engine_ok {
        ui.colored_label(
            egui::Color32::from_rgb(220, 140, 40),
            "未找到 pdfium：缩略图不可用，但仍可选择、调整页序并保存。",
        );
    } else if loaded + failed < total {
        ui.weak(format!("正在渲染缩略图 {}/{}", loaded + failed, total));
        ui.ctx().request_repaint();
    }
    let blue = egui::Color32::from_rgb(37, 99, 235);
    let sel_bg = egui::Color32::from_rgb(239, 246, 255);
    let border = egui::Color32::from_rgb(203, 213, 225);
    let sub_text = egui::Color32::from_rgb(100, 116, 139);
    let mut card_rects: Vec<(usize, egui::Rect)> = Vec::new();
    let mut click_actions: Vec<(usize, egui::Modifiers)> = Vec::new();
    let mut drag_start: Option<usize> = None;
    if work.dragging.is_some() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    }
    egui::ScrollArea::vertical()
        .id_salt("page_studio_grid")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(12.0, 14.0);
            ui.horizontal_wrapped(|ui| {
                for (pos, &orig) in order.iter().enumerate() {
                    let is_selected = selected.contains(&orig);
                    let aspect = work
                        .thumbs
                        .get(orig)
                        .and_then(|t| t.as_ref())
                        .map(|t| {
                            let s = t.size_vec2();
                            s.y / s.x.max(1.0)
                        })
                        .unwrap_or(1.414);
                    let pad = 4.0;
                    let card_w = thumb_w.clamp(96.0, 240.0);
                    let inner_w = (card_w - pad * 2.0).max(20.0);
                    let inner_h = (inner_w * aspect).clamp(inner_w * 0.45, inner_w * 2.5);
                    let card_h = inner_h + pad * 2.0 + 26.0;
                    let (rect, response) = ui.allocate_exact_size(
                        egui::vec2(card_w, card_h),
                        egui::Sense::click_and_drag(),
                    );
                    let painter = ui.painter();
                    painter.rect_filled(
                        rect,
                        5.0,
                        if is_selected { sel_bg } else { egui::Color32::WHITE },
                    );
                    painter.rect_stroke(
                        rect,
                        5.0,
                        egui::Stroke::new(
                            if is_selected { 2.0_f32 } else { 1.0_f32 },
                            if is_selected { blue } else { border },
                        ),
                    );
                    let img_rect = egui::Rect::from_min_size(
                        rect.min + egui::vec2(pad, pad),
                        egui::vec2(inner_w, inner_h),
                    );
                    let thumb_err = work
                        .thumb_errors
                        .get(orig)
                        .and_then(|e| e.as_ref());
                    if let Some(tex) = work.thumbs.get(orig).and_then(|t| t.as_ref()) {
                        painter.image(
                            tex.id(),
                            img_rect,
                            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                            egui::Color32::WHITE,
                        );
                    } else {
                        painter.rect_filled(
                            img_rect,
                            2.0,
                            egui::Color32::from_rgb(241, 245, 249),
                        );
                        let msg = if thumb_err.is_some() || !engine_ok {
                            "无预览"
                        } else {
                            "加载中…"
                        };
                        painter.text(
                            img_rect.center(),
                            egui::Align2::CENTER_CENTER,
                            msg,
                            egui::FontId::proportional(12.0),
                            sub_text,
                        );
                    }
                    painter.text(
                        egui::pos2(rect.center().x, rect.max.y - 15.0),
                        egui::Align2::CENTER_CENTER,
                        if is_selected {
                            format!("{}  已选", pos + 1)
                        } else {
                            format!("{}", pos + 1)
                        },
                        egui::FontId::proportional(13.0),
                        if is_selected { blue } else { sub_text },
                    );
                    if is_selected {
                        let c = egui::pos2(rect.max.x - 14.0, rect.min.y + 14.0);
                        painter.circle_filled(c, 9.0, blue);
                        painter.text(
                            c,
                            egui::Align2::CENTER_CENTER,
                            "✓",
                            egui::FontId::proportional(12.0),
                            egui::Color32::WHITE,
                        );
                    }
                    let hover = match thumb_err {
                        Some(e) => format!("原第 {} 页\n无预览：{e}", orig + 1),
                        None => format!("原第 {} 页", orig + 1),
                    };
                    let response = response.on_hover_text(hover);
                    if response.clicked() {
                        let mods = ui.input(|i| i.modifiers);
                        click_actions.push((orig, mods));
                    }
                    if response.drag_started() {
                        drag_start = Some(orig);
                    }
                    card_rects.push((orig, rect));
                }
            });
        });
    for (orig, mods) in click_actions {
        let Some(pos) = work.plan.position_of(orig) else {
            continue;
        };
        if mods.shift {
            if let Some(anchor_pos) = work.anchor.and_then(|a| work.plan.position_of(a)) {
                let (lo, hi) = if anchor_pos <= pos {
                    (anchor_pos, pos)
                } else {
                    (pos, anchor_pos)
                };
                let positions: Vec<usize> = (lo..=hi).collect();
                work.plan.select_positions(&positions);
            } else {
                work.plan.select_positions(&[pos]);
                work.anchor = Some(orig);
            }
        } else if mods.command {
            work.plan.toggle_original(orig);
            work.anchor = Some(orig);
        } else {
            work.plan.select_positions(&[pos]);
            work.anchor = Some(orig);
        }
    }
    if let Some(orig) = drag_start {
        if work.plan.order().contains(&orig) {
            work.dragging = Some(orig);
        }
    }
    if let Some(orig) = work.dragging {
        let pointer = ui.input(|i| i.pointer.latest_pos());
        let slot = pointer.map(|p| insertion_slot(p, &card_rects, work.plan.order().len()));
        let released = ui.input(|i| i.pointer.any_released());
        if released {
            work.dragging = None;
            if let Some(slot) = slot {
                let res = if work.plan.selected().contains(&orig) {
                    work.plan.move_selected_to_slot(slot)
                } else {
                    work.plan.move_single_to_slot(orig, slot)
                };
                if let Err(e) = res {
                    work.notice = Some(format!("移动失败: {e}"));
                }
            }
        } else if let Some(slot) = slot {
            ui.label(format!(
                "正在拖动原第 {} 页：松开会放到第 {} 个位置",
                orig + 1,
                slot + 1
            ));
            ui.ctx().request_repaint();
        }
    }
    thumb_w
}

fn page_work_error(work: &mut PageWork, msg: impl Into<String>) {
    work.notice = Some(msg.into());
}

fn workbench_try_save(work: &mut PageWork, file: &Path) {
    let target = if work.overwrite {
        file.to_path_buf()
    } else {
        let s = work.out_path.trim();
        if s.is_empty() {
            page_work_error(work, "请填写输出路径");
            return;
        }
        PathBuf::from(s)
    };
    if !work.overwrite && crate::safeio::same_file(&target, file) {
        page_work_error(work, "要覆盖原文件，请选择「覆盖原文件」并确认");
        return;
    }
    if work.overwrite {
        let r = rfd::MessageDialog::new()
            .set_title("确认覆盖原文件")
            .set_description(format!("将覆盖原文件且无法恢复：\n{}", file.display()))
            .set_buttons(rfd::MessageButtons::YesNo)
            .set_level(rfd::MessageLevel::Warning)
            .show();
        if r != rfd::MessageDialogResult::Yes {
            return;
        }
    } else if target.exists() {
        let r = rfd::MessageDialog::new()
            .set_title("确认替换目标文件")
            .set_description(format!("目标文件已存在，是否替换？\n{}", target.display()))
            .set_buttons(rfd::MessageButtons::YesNo)
            .set_level(rfd::MessageLevel::Warning)
            .show();
        if r != rfd::MessageDialogResult::Yes {
            return;
        }
    }
    match pagestudio::save_order(file, work.plan.order(), &target) {
        Ok(n) => {
            if work.overwrite {
                work.rebase_after_overwrite(n);
            } else {
                work.saved_order = work.plan.order().to_vec();
            }
            work.notice = Some(format!("已保存 {n} 页 -> {}", target.display()));
        }
        Err(e) => page_work_error(work, format!("保存失败: {e}")),
    }
}

fn workbench_extract(work: &mut PageWork, file: &Path) {
    let selected = work.plan.selected().clone();
    if selected.is_empty() {
        page_work_error(work, "请先选择要提取的页面");
        return;
    }
    let order: Vec<usize> = work
        .plan
        .order()
        .iter()
        .copied()
        .filter(|p| selected.contains(p))
        .collect();
    let stem = file
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "document".into());
    let default = file.with_file_name(format!("{stem}_selected.pdf"));
    let picked = rfd::FileDialog::new()
        .add_filter("PDF", &["pdf"])
        .set_directory(file.parent().unwrap_or_else(|| Path::new(".")))
        .set_file_name(default.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default())
        .save_file();
    let Some(target) = picked else {
        return;
    };
    if crate::safeio::same_file(&target, file) {
        page_work_error(work, "提取只能另存为新文件，不能覆盖原文");
        return;
    }
    match pagestudio::save_order(file, &order, &target) {
        Ok(n) => work.notice = Some(format!("已提取 {n} 页 -> {}", target.display())),
        Err(e) => page_work_error(work, format!("提取失败: {e}")),
    }
}

fn workbench_right(ui: &mut egui::Ui, work: &mut PageWork, file: &Path) {
    ui.strong("页面操作");
    ui.weak("对当前选择生效；操作可撤销。");
    ui.horizontal(|ui| {
        if ui
            .add_enabled(work.plan.can_undo(), egui::Button::new("撤销"))
            .clicked()
        {
            if work.plan.undo() {
                work.anchor = None;
            }
        }
        if ui
            .add_enabled(work.plan.can_redo(), egui::Button::new("重做"))
            .clicked()
        {
            if work.plan.redo() {
                work.anchor = None;
            }
        }
        if ui
            .add_enabled(work.plan.is_modified(), egui::Button::new("还原"))
            .clicked()
        {
            work.plan.reset();
            work.anchor = None;
        }
    });
    ui.separator();
    let has_sel = !work.plan.selected().is_empty();
    let mut action = "";
    if ui
        .add_enabled(
            has_sel,
            egui::Button::new(
                egui::RichText::new("删除所选").color(egui::Color32::from_rgb(185, 28, 28)),
            )
            .fill(egui::Color32::from_rgb(254, 226, 226)),
        )
        .on_hover_text("至少保留 1 页；快捷键 Del")
        .clicked()
    {
        action = "delete";
    }
    if ui
        .add_enabled(has_sel, egui::Button::new("仅保留所选"))
        .clicked()
    {
        action = "keep";
    }
    if ui
        .add_enabled(has_sel, egui::Button::new("提取所选为新 PDF…"))
        .clicked()
    {
        action = "extract";
    }
    ui.horizontal(|ui| {
        if ui
            .add_enabled(has_sel, egui::Button::new("移到开头"))
            .clicked()
        {
            action = "start";
        }
        if ui
            .add_enabled(has_sel, egui::Button::new("移到末尾"))
            .clicked()
        {
            action = "end";
        }
    });
    match action {
        "delete" => match work.plan.delete_selected() {
            Ok(_) => work.anchor = None,
            Err(e) => page_work_error(work, e),
        },
        "keep" => match work.plan.keep_only_selected() {
            Ok(_) => work.anchor = None,
            Err(e) => page_work_error(work, e),
        },
        "extract" => workbench_extract(work, file),
        "start" => match work.plan.move_selected_to_start() {
            Ok(_) => {}
            Err(e) => page_work_error(work, e),
        },
        "end" => match work.plan.move_selected_to_end() {
            Ok(_) => {}
            Err(e) => page_work_error(work, e),
        },
        _ => {}
    }
    ui.weak("例：选「末页」→ 删除所选；选「后 2 页」→ 删除所选；选「首尾」→ 删除所选。");
    ui.separator();
    ui.strong("输出与保存");
    let mut overwrite_changed = false;
    ui.add_enabled_ui(!work.overwrite, |ui| {
        ui.label("输出文件名");
        ui.add(egui::TextEdit::singleline(&mut work.out_path).desired_width(210.0));
        if ui.small_button("另存为…").clicked() {
            let stem = file
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "document".into());
            if let Some(p) = rfd::FileDialog::new()
                .add_filter("PDF", &["pdf"])
                .set_directory(file.parent().unwrap_or_else(|| Path::new(".")))
                .set_file_name(format!("{stem}_edited.pdf"))
                .save_file()
            {
                work.out_path = p.display().to_string();
                work.overwrite = false;
            }
        }
    });
    if ui
        .radio_value(&mut work.overwrite, false, "另存为新文件（推荐）")
        .changed()
    {
        overwrite_changed = true;
    }
    if ui
        .radio_value(&mut work.overwrite, true, "覆盖原文件")
        .changed()
    {
        overwrite_changed = true;
    }
    let _ = overwrite_changed;
    if work.overwrite {
        ui.colored_label(
            egui::Color32::from_rgb(185, 28, 28),
            "保存前会再次确认：将覆盖原文件且无法恢复。",
        );
    }
    let save_clicked = ui
        .add_sized(
            [ui.available_width(), 36.0],
            egui::Button::new(
                egui::RichText::new("保存 PDF").color(egui::Color32::WHITE).strong(),
            )
            .fill(egui::Color32::from_rgb(37, 99, 235)),
        )
        .clicked();
    if save_clicked {
        workbench_try_save(work, file);
    }
    if let Some(notice) = &work.notice {
        ui.label(notice);
    }
    ui.separator();
    ui.strong("操作记录");
    let history = work.plan.history();
    if history.is_empty() {
        ui.weak("尚未修改。删除、移动等操作会显示在这里，可逐步撤销。");
    } else {
        for line in history.iter().rev().take(8) {
            ui.label(line);
        }
    }
}

fn tab_workbench(ui: &mut egui::Ui, st: &mut AppState) {
    // 左侧文件列表里已移除的文档，对应的工作台会话也一并释放。
    let files_now = st.files.clone();
    st.page_works.retain(|p, _| files_now.iter().any(|f| f == p));
    if st.files.is_empty() {
        ui.heading("PDF 页面工作台");
        ui.colored_label(egui::Color32::from_rgb(220, 140, 40), "还没有打开 PDF。");
        if ui.button("打开 PDF…").clicked() {
            open_pdf_dialog(st, true);
        }
        ui.weak("也可以把多个 PDF 拖进窗口，每个文件会有独立的页面计划与撤销历史。");
        return;
    }
    ui.horizontal_wrapped(|ui| {
        let n = st.files.len();
        for i in 0..n {
            let p = st.files[i].clone();
            let name = p
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            let dirty = st.page_works.get(&p).map(|w| w.is_dirty()).unwrap_or(false);
            let label = if dirty {
                format!("{name} •")
            } else {
                name
            };
            if ui.selectable_label(st.selected == i, label).clicked() {
                st.selected = i;
            }
        }
        if ui.button("打开 PDF…").clicked() {
            open_pdf_dialog(st, true);
        }
        if ui.button("页面几何 / 合并工具…").clicked() {
            st.show_page_tools = true;
        }
    });
    ui.separator();
    let file = match st.one() {
        Some(f) => f,
        None => return,
    };
    ensure_page_work(st, &file);
    if !st.page_works.contains_key(&file) {
        ui.weak("当前文件无法作为页面计划打开，详见日志。");
        return;
    }
    let ctx = ui.ctx().clone();
    ensure_work_thumbnails(st, &file, &ctx);
    let engine_ok = st.engine.is_some();

    // 键盘快捷键：仅在当前没有文本输入框获得焦点时生效。
    if !ui.ctx().wants_keyboard_input() {
        let (undo, redo, save, del) = ui.input(|i| {
            let cmd = i.modifiers.command;
            (
                cmd && i.key_pressed(egui::Key::Z),
                cmd && i.key_pressed(egui::Key::Y),
                cmd && i.key_pressed(egui::Key::S),
                i.key_pressed(egui::Key::Delete),
            )
        });
        if let Some(work) = st.page_works.get_mut(&file) {
            if undo && work.plan.undo() {
                work.anchor = None;
            }
            if redo && work.plan.redo() {
                work.anchor = None;
            }
            if del {
                if let Err(e) = work.plan.delete_selected() {
                    page_work_error(work, e);
                }
            }
            if save {
                workbench_try_save(work, &file);
            }
        }
    }

    let total_w = ui.available_width().max(600.0);
    let left_w = 176.0f32;
    let right_w = 264.0f32;
    let mid_w = (total_w - left_w - right_w - 28.0).max(220.0);
    let h = ui.available_height().max(320.0);
    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(
            egui::vec2(left_w, h),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                panel_card().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    if let Some(work) = st.page_works.get_mut(&file) {
                        workbench_left(ui, work);
                    }
                });
            },
        );
        ui.separator();
        let mut new_thumb_w = st.work_thumb_w;
        ui.allocate_ui_with_layout(
            egui::vec2(mid_w, h),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                if let Some(work) = st.page_works.get_mut(&file) {
                    new_thumb_w = workbench_center(ui, work, st.work_thumb_w, engine_ok);
                }
            },
        );
        ui.separator();
        ui.allocate_ui_with_layout(
            egui::vec2(right_w, h),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                panel_card().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    if let Some(work) = st.page_works.get_mut(&file) {
                        workbench_right(ui, work, &file);
                    }
                });
            },
        );
        st.work_thumb_w = new_thumb_w;
    });
    if st.show_page_tools {
        let mut open = true;
        egui::Window::new("页面几何 / 批量拆分 / 合并工具")
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_width(580.0)
            .show(ui.ctx(), |ui| {
                egui::ScrollArea::vertical().max_height(520.0).show(ui, |ui| {
                    page_geometry_tools(ui, st);
                });
            });
        st.show_page_tools = open;
    }
}

fn spread_start(mode: ViewerMode, page: usize, total: usize) -> usize {
    let page = page.clamp(1, total.max(1));
    match mode {
        ViewerMode::Single => page,
        ViewerMode::Double => {
            if page % 2 == 1 { page } else { (page - 1).max(1) }
        }
        ViewerMode::Book => {
            if page <= 1 {
                1
            } else if page % 2 == 0 {
                page
            } else {
                page - 1
            }
        }
    }
}

/// 当前视图起始页对应的页面（1-based）。
fn spread_pages(mode: ViewerMode, start: usize, total: usize) -> Vec<usize> {
    let start = spread_start(mode, start, total);
    match mode {
        ViewerMode::Single => vec![start],
        ViewerMode::Double => {
            if start + 1 <= total {
                vec![start, start + 1]
            } else {
                vec![start]
            }
        }
        ViewerMode::Book => {
            if start == 1 {
                vec![1]
            } else if start + 1 <= total {
                vec![start, start + 1]
            } else {
                vec![start]
            }
        }
    }
}

fn next_spread_start(mode: ViewerMode, start: usize, total: usize) -> Option<usize> {
    let start = spread_start(mode, start, total);
    let next = match mode {
        ViewerMode::Single => start + 1,
        ViewerMode::Double => start + 2,
        ViewerMode::Book => {
            if start == 1 {
                2
            } else {
                start + 2
            }
        }
    };
    (next <= total && next > start).then_some(next)
}

fn prev_spread_start(mode: ViewerMode, start: usize, total: usize) -> Option<usize> {
    let start = spread_start(mode, start, total);
    if start <= 1 {
        return None;
    }
    match mode {
        ViewerMode::Single => Some(start - 1),
        ViewerMode::Double => Some((start - 2).max(1)),
        ViewerMode::Book => Some(if start == 2 { 1 } else { (start - 2).max(1) }),
    }
}

fn visible_range_label(mode: ViewerMode, start: usize, total: usize) -> String {
    let pages = spread_pages(mode, start, total);
    match (pages.first(), pages.last()) {
        (Some(a), Some(b)) if a != b => format!("第 {a}–{b} / {total} 页"),
        (Some(a), _) => format!("第 {a} / {total} 页"),
        _ => format!("0 / {total} 页"),
    }
}

fn render_viewer_spread(
    eng: &render::Engine,
    doc: &pdfium_render::prelude::PdfDocument<'_>,
    mode: ViewerMode,
    start: usize,
    total: usize,
    target_width: u32,
    gap: u32,
) -> anyhow::Result<image::RgbaImage> {
    let pages = spread_pages(mode, start, total);
    if mode == ViewerMode::Single {
        return eng.render_rgba(doc, pages[0] - 1, target_width);
    }
    let (left_idx, right_idx) = if mode == ViewerMode::Book && spread_start(mode, start, total) == 1 {
        (None, Some(1))
    } else {
        (pages.first().copied(), pages.get(1).copied())
    };
    let left = match left_idx {
        Some(p) => Some(eng.render_rgba(doc, p - 1, target_width)?),
        None => None,
    };
    let right = match right_idx {
        Some(p) => Some(eng.render_rgba(doc, p - 1, target_width)?),
        None => None,
    };
    let h = left
        .as_ref()
        .map(|i| i.height())
        .unwrap_or(0)
        .max(right.as_ref().map(|i| i.height()).unwrap_or(0))
        .max(1);
    let canvas_w = target_width.saturating_mul(2).saturating_add(gap);
    let mut canvas = image::RgbaImage::from_pixel(
        canvas_w,
        h,
        image::Rgba([226, 230, 236, 255]),
    );
    if let Some(img) = left {
        let y = ((h as i64 - img.height() as i64) / 2).max(0);
        image::imageops::replace(&mut canvas, &img, 0, y);
    }
    if let Some(img) = right {
        let y = ((h as i64 - img.height() as i64) / 2).max(0);
        image::imageops::replace(&mut canvas, &img, (target_width + gap) as i64, y);
    }
    Ok(canvas)
}

fn tab_viewer(ui: &mut egui::Ui, st: &mut AppState) {
    ui.heading("PDF 阅读");
    if st.files.is_empty() {
        ui.colored_label(
            egui::Color32::from_rgb(220, 140, 40),
            "还没有打开 PDF。",
        );
        if ui.button("打开 PDF…").clicked() {
            open_pdf_dialog(st, false);
        }
        ui.weak("也可以把 PDF 拖进窗口，或在左侧输入路径后点「添加」。");
        return;
    }
    let file = match st.one() {
        Some(f) => f,
        None => return,
    };
    if st.view_file.as_ref() != Some(&file) {
        st.view_file = Some(file.clone());
        st.view_page = 1;
        st.view_total = 0;
        st.view_tex = None;
        st.view_key = None;
        st.view_error = None;
    }
    if !ensure_engine(st) {
        ui.colored_label(
            egui::Color32::from_rgb(220, 140, 40),
            "PDF 阅读需要 pdfium 动态库。把 pdfium.dll 放到程序旁的 libs/ 目录、项目 libs/ 目录，",
        );
        ui.weak("或设置环境变量 PDFIUM_LIBRARY_PATH 指向完整路径。其余功能不依赖它。");
        if ui.button("重试加载 pdfium").clicked() {
            st.engine_failed = false;
            st.view_key = None;
        }
        return;
    }
    let total = {
        let eng = st.engine.as_ref().expect("engine");
        match eng.load(&file) {
            Ok(doc) => doc.pages().len() as usize,
            Err(e) => {
                ui.colored_label(
                    egui::Color32::from_rgb(220, 140, 40),
                    format!("该文件无法用 pdfium 打开（可能已加密）: {e}"),
                );
                return;
            }
        }
    };
    if total == 0 {
        ui.weak("这个 PDF 没有页面。");
        return;
    }
    st.view_total = total;
    st.view_page = spread_start(st.view_mode, st.view_page, total);
    apply_ctrl_wheel(ui, &mut st.view_zoom, 0.25, 3.0);

    // 左/右方向键翻页（阅读页没有文本输入框，不会抢输入焦点）。
    let (go_prev, go_next) = ui.input(|i| {
        (
            i.key_pressed(egui::Key::ArrowLeft) || i.key_pressed(egui::Key::PageUp),
            i.key_pressed(egui::Key::ArrowRight) || i.key_pressed(egui::Key::PageDown),
        )
    });
    if go_prev {
        if let Some(p) = prev_spread_start(st.view_mode, st.view_page, total) {
            st.view_page = p;
        }
    }
    if go_next {
        if let Some(p) = next_spread_start(st.view_mode, st.view_page, total) {
            st.view_page = p;
        }
    }

    ui.horizontal(|ui| {
        if ui.button("◀ 上一页").clicked() {
            if let Some(p) = prev_spread_start(st.view_mode, st.view_page, total) {
                st.view_page = p;
            }
        }
        if ui.button("下一页 ▶").clicked() {
            if let Some(p) = next_spread_start(st.view_mode, st.view_page, total) {
                st.view_page = p;
            }
        }
        ui.label(visible_range_label(st.view_mode, st.view_page, total));
        ui.separator();
        ui.label("视图");
        let old_mode = st.view_mode;
        ui.selectable_value(&mut st.view_mode, ViewerMode::Single, "单页");
        ui.selectable_value(&mut st.view_mode, ViewerMode::Double, "双页");
        ui.selectable_value(&mut st.view_mode, ViewerMode::Book, "书籍");
        if st.view_mode != old_mode {
            st.view_page = spread_start(st.view_mode, st.view_page, total);
            st.view_error = None;
        }
        ui.separator();
        ui.label("缩放");
        if ui.button("−").clicked() {
            st.view_zoom = (st.view_zoom - 0.1).clamp(0.25, 3.0);
        }
        ui.add(egui::Slider::new(&mut st.view_zoom, 0.25..=3.0).show_value(false));
        if ui.button("＋").clicked() {
            st.view_zoom = (st.view_zoom + 0.1).clamp(0.25, 3.0);
        }
        if ui.button("适应宽度").clicked() {
            st.view_zoom = 1.0;
        }
        ui.label(format!("{:.0}%", st.view_zoom * 100.0));
    });
    st.view_page = spread_start(st.view_mode, st.view_page, total);
    ui.weak("单页 / 双页 / 书籍视图；缩放 100% = 适应可用宽度；Ctrl+滚轮缩放；左/右方向键翻页。");

    let ppp = ui.ctx().pixels_per_point().max(0.5);
    let avail_w = ui.available_width().max(160.0);
    let gap_pt = if st.view_mode == ViewerMode::Single { 0.0 } else { 12.0 };
    let page_avail = if st.view_mode == ViewerMode::Single {
        avail_w
    } else {
        ((avail_w - gap_pt) / 2.0).max(120.0)
    };
    let target = (((page_avail * ppp * st.view_zoom) / 16.0).round().max(1.0) * 16.0)
        .clamp(120.0, 4096.0) as u32;
    let gap = (gap_pt * ppp).round() as u32;
    let key = (file.clone(), st.view_page, target, st.view_mode);
    if st.view_key.as_ref() != Some(&key) {
        st.view_key = Some(key);
        st.view_error = None;
        let rendered = {
            let eng = st.engine.as_ref().expect("engine");
            eng.load(&file)
                .and_then(|doc| {
                    render_viewer_spread(
                        eng,
                        &doc,
                        st.view_mode,
                        st.view_page,
                        total,
                        target,
                        gap,
                    )
                })
        };
        match rendered {
            Ok(img) => {
                let max_tex = ui
                    .ctx()
                    .input(|i| i.raw.max_texture_side)
                    .unwrap_or(2048)
                    .clamp(256, 8192) as u32;
                let img = limit_texture_size(img, max_tex);
                let (w, h) = (img.width() as usize, img.height() as usize);
                let ci = egui::ColorImage::from_rgba_unmultiplied([w, h], img.as_raw());
                st.view_tex = Some(ui.ctx().load_texture(
                    "pdf_viewer_page",
                    ci,
                    egui::TextureOptions::LINEAR,
                ));
            }
            Err(e) => {
                st.view_tex = None;
                st.view_error = Some(format!("渲染失败: {e}"));
            }
        }
    }
    ui.separator();
    if let Some(err) = &st.view_error {
        ui.colored_label(egui::Color32::from_rgb(220, 90, 60), err);
    }
    egui::ScrollArea::both()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if let Some(tex) = st.view_tex.as_ref() {
                let size = tex.size_vec2() / ppp;
                ui.add(egui::Image::from_texture(tex).fit_to_exact_size(size));
            }
        });
}

fn tab_inspect(ui: &mut egui::Ui, st: &mut AppState) {
    if need_file(ui, st) {
        return;
    }
    ui.heading("查看");
    ui.horizontal(|ui| {
        if ui.button("基本信息").clicked() {
            let t = st.targets();
            st.push_log(jobs::run_info(&t));
        }
        if ui.button("结构自检").clicked() {
            let t = st.targets();
            st.push_log(jobs::run_check(&t));
        }
        if ui.button("字体清单").clicked() {
            let t = st.targets();
            st.push_log(jobs::run_fonts(&t));
        }
    });
    if let Some(f) = st.one() {
        ui.label(format!(
            "当前目标: {}（{}）",
            f.display(),
            if st.batch_all { "全部文件" } else { "仅选中" }
        ));
    }
}

fn page_geometry_tools(ui: &mut egui::Ui, st: &mut AppState) {
    if need_file(ui, st) {
        return;
    }
    ui.weak("这是批量几何/拆分/合并工具；单文件的删除、仅保留、提取所选和页序移动请直接用页面工作台上的编辑计划。");
    ui.heading("统一页面尺寸");
    ui.horizontal(|ui| {
        ui.label("纸张:");
        ui.add(egui::TextEdit::singleline(&mut st.paper).desired_width(60.0).hint_text("a4/a3/a5/letter"));
        num_field(ui, "宽 mm", &mut st.width_mm, "可空");
        num_field(ui, "高 mm", &mut st.height_mm, "可空");
        if ui.button("执行").clicked() {
            let t = st.targets();
            let w = if st.width_mm.trim().is_empty() { None } else { Some(f(&st.width_mm, 0.0)) };
            let h = if st.height_mm.trim().is_empty() { None } else { Some(f(&st.height_mm, 0.0)) };
            // 填了宽或高就按宽高处理，不再让默认的 paper="a4" 覆盖 width_mm。
            let paper = if w.is_none() && h.is_none() { Some(st.paper.as_str()) } else { None };
            let r = jobs::run_unify(&t, w, h, paper, st.out().as_deref());
            st.act(r);
        }
    });

    ui.separator();
    ui.heading("裁剪 / 旋转");
    ui.horizontal(|ui| {
        num_field(ui, "上", &mut st.crop_top, "mm");
        num_field(ui, "下", &mut st.crop_bottom, "mm");
        num_field(ui, "左", &mut st.crop_left, "mm");
        num_field(ui, "右", &mut st.crop_right, "mm");
        if ui.button("裁剪").clicked() {
            let t = st.targets();
            st.act(jobs::run_crop(
                &t,
                f(&st.crop_top, 0.0),
                f(&st.crop_bottom, 0.0),
                f(&st.crop_left, 0.0),
                f(&st.crop_right, 0.0),
                st.out().as_deref(),
            ));
        }
    });
    ui.horizontal(|ui| {
        num_field(ui, "旋转角度", &mut st.rotate_deg, "度");
        if ui.button("旋转").clicked() {
            let t = st.targets();
            st.act(jobs::run_rotate(&t, i(&st.rotate_deg, 90), st.out().as_deref()));
        }
    });

    ui.separator();
    ui.heading("批量拆分");
    ui.horizontal(|ui| {
        num_field(ui, "每份页数", &mut st.split_every, "N");
        ui.label("或区间:");
        ui.add(egui::TextEdit::singleline(&mut st.split_ranges).desired_width(140.0).hint_text("1-10,11-20"));
        if ui.button("拆分").clicked() {
            if let Some(f0) = st.one() {
                let dir = st.out().unwrap_or_else(|| f0.parent().unwrap_or(std::path::Path::new(".")).to_path_buf());
                let every = if st.split_ranges.trim().is_empty() { Some(u(&st.split_every, 1)) } else { None };
                st.act(jobs::run_split(&f0, every, Some(&st.split_ranges), &dir));
            }
        }
    });

    ui.separator();
    ui.heading("合并（按左侧列表顺序）");
    if ui.button("合并全部文件").clicked() && st.files.len() > 1 {
        let files = st.files.clone();
        let out = st
            .out()
            .map(|o| if o.is_dir() { o.join("merged.pdf") } else { o })
            .unwrap_or_else(|| files[0].with_file_name("merged.pdf"));
        st.act(jobs::run_merge(&files, &out));
    }
}

fn tab_images(ui: &mut egui::Ui, st: &mut AppState) {
    ui.heading("图片转 PDF");
    if st.files.is_empty() {
        ui.weak("把图片或图片目录加到左侧");
    }
    ui.horizontal(|ui| {
        num_field(ui, "DPI", &mut st.dpi, "150");
        ui.label("纸张:");
        ui.add(egui::TextEdit::singleline(&mut st.img_paper).desired_width(60.0).hint_text("auto/a4"));
        num_field(ui, "边距 mm", &mut st.margin_mm, "0");
        if ui.button("生成").clicked() && !st.files.is_empty() {
            let files = st.files.clone();
            let out = st
                .out()
                .map(|o| if o.is_dir() { o.join("images.pdf") } else { o })
                .unwrap_or_else(|| files[0].with_file_name("images.pdf"));
            st.act(jobs::run_images2pdf(
                &files,
                &out,
                f(&st.dpi, 150.0),
                if st.img_paper.trim().is_empty() { "auto" } else { st.img_paper.trim() },
                f(&st.margin_mm, 0.0),
            ));
        }
    });

    ui.separator();
    ui.heading("导出内嵌图像（无损）");
    ui.horizontal(|ui| {
        ui.label("输出目录:");
        ui.add(egui::TextEdit::singleline(&mut st.ex_outdir).desired_width(220.0));
        ui.label("页范围:");
        ui.add(egui::TextEdit::singleline(&mut st.ex_pages).desired_width(80.0));
        ui.label("最小像素:");
        ui.add(egui::TextEdit::singleline(&mut st.ex_min_px).desired_width(60.0).hint_text("0"));
        if ui.button("导出").clicked() {
            if let Some(f0) = st.one() {
                let dir = std::path::PathBuf::from(if st.ex_outdir.trim().is_empty() { "./out" } else { st.ex_outdir.trim() });
                let spec = spec_or(&st.ex_pages);
                let min_px: u32 = st.ex_min_px.trim().parse().unwrap_or(0);
                st.act(jobs::run_images_export(&f0, &dir, &spec, min_px));
            }
        }
    });
    ui.weak("JPEG/JP2 走原码流直写；ASCII85/ASCIIHex/Flate 链解开后重建 PNG；ICC、调色板、传真编码会明确跳过并说明原因。");
}

fn tab_meta(ui: &mut egui::Ui, st: &mut AppState) {
    if need_file(ui, st) {
        return;
    }
    ui.heading("文件属性");
    ui.horizontal(|ui| {
        if ui.button("导出 TSV").clicked() {
            let t = st.targets();
            let out = st
                .out()
                .map(|o| if o.is_dir() { o.join("pdfmeta.tsv") } else { o })
                .unwrap_or_else(|| PathBuf::from("pdfmeta.tsv"));
            st.act(jobs::run_meta_export(&t, &out));
        }
        ui.label("导入:");
        ui.add(egui::TextEdit::singleline(&mut st.tsv_path).desired_width(220.0).hint_text("meta.tsv 路径"));
        if ui.button("应用").clicked() && !st.tsv_path.trim().is_empty() {
            st.act(jobs::run_meta_import(&PathBuf::from(st.tsv_path.trim()), st.out().as_deref()));
        }
    });

    ui.separator();
    ui.heading("解密");
    ui.horizontal(|ui| {
        ui.label("口令:");
        ui.add(egui::TextEdit::singleline(&mut st.password).desired_width(160.0).password(true));
        if ui.button("解密并另存").clicked() {
            let t = st.targets();
            let pwd = st.password.clone();
            st.act(jobs::run_decrypt(&t, &pwd, st.out().as_deref()));
        }
    });
}

fn detect_wm(st: &mut AppState) {
    if let Some(f0) = st.one() {
        match jobs::run_wm_detect(&f0) {
            Ok((txt, cands, total)) => {
                st.push_log(txt);
                st.cands = cands;
                let n = st.cands.len();
                st.cand_file = Some(f0.clone());
                st.cand_thumbs = vec![None; n];
                st.cand_thumb_errors = vec![None; n];
                st.cand_total = total;
                st.marks = vec![false; st.cands.len()];
            }
            Err(e) => st.push_log(format!("识别失败: {e}")),
        }
    }
}

/// 换了选中的文件就丢掉上一个文件的候选、勾选和缩略图，避免张冠李戴。
fn sync_wm_source(st: &mut AppState) {
    let cur = st.one();
    if st.cand_file != cur {
        st.cands.clear();
        st.marks.clear();
        st.cand_thumbs.clear();
        st.cand_thumb_errors.clear();
        st.cand_total = 0;
        st.wm_filters.clear_all();
        st.cand_file = cur;
    }
}

/// 图片型候选：直接从源 PDF 的 XObject 解码真实缩略图并缓存为 egui 纹理。
fn ensure_cand_thumbs(st: &mut AppState, ctx: &egui::Context) {
    let n = st.cands.len();
    if st.cand_thumbs.len() != n {
        st.cand_thumbs = vec![None; n];
    }
    if st.cand_thumb_errors.len() != n {
        st.cand_thumb_errors = vec![None; n];
    }
    let mut need: Vec<(usize, lopdf::ObjectId)> = Vec::new();
    for (i, c) in st.cands.iter().enumerate() {
        if c.kind != watermark::BlockKind::Image {
            continue;
        }
        if st.cand_thumbs[i].is_some() || st.cand_thumb_errors[i].is_some() {
            continue;
        }
        match c.image_id {
            Some(oid) => need.push((i, oid)),
            None => st.cand_thumb_errors[i] = Some("该图片候选缺少对象号".into()),
        }
    }
    if need.is_empty() {
        return;
    }
    let file = match st.cand_file.clone().or_else(|| st.one()) {
        Some(f) => f,
        None => return,
    };
    let doc = match lopdf::Document::load(&file) {
        Ok(d) => d,
        Err(e) => {
            for (i, _) in need {
                st.cand_thumb_errors[i] = Some(format!("读取源 PDF 失败: {e}"));
            }
            return;
        }
    };
    for (i, oid) in need {
        match crate::images_export::image_preview(&doc, oid, 160) {
            Ok(img) => {
                let (w, h) = (img.width() as usize, img.height() as usize);
                let ci = egui::ColorImage::from_rgba_unmultiplied([w, h], img.as_raw());
                let tex = ctx.load_texture(
                    format!("cand_thumb_{i}_{}_{}", oid.0, oid.1),
                    ci,
                    egui::TextureOptions::LINEAR,
                );
                st.cand_thumbs[i] = Some(tex);
                st.cand_thumb_errors[i] = None;
            }
            Err(e) => st.cand_thumb_errors[i] = Some(e.to_string()),
        }
    }
}

fn filter_header_text(name: &str, active: bool) -> egui::RichText {
    if active {
        egui::RichText::new(format!("{name} ▼ ●")).color(egui::Color32::from_rgb(70, 160, 240))
    } else {
        egui::RichText::new(format!("{name} ▼"))
    }
}

fn role_filter_menu(ui: &mut egui::Ui, f: &mut WmFilters) {
    ui.set_min_width(190.0);
    ui.strong("按角色筛选");
    if ui.button("全选（清除本列筛选）").clicked() {
        f.role = [true; 3];
    }
    ui.separator();
    for (i, role) in ROLE_FILTERS.iter().enumerate() {
        ui.checkbox(&mut f.role[i], role.label());
    }
}

fn kind_filter_menu(ui: &mut egui::Ui, f: &mut WmFilters) {
    ui.set_min_width(190.0);
    ui.strong("按类型筛选");
    if ui.button("全选（清除本列筛选）").clicked() {
        f.kind = [true; 5];
    }
    ui.separator();
    for (i, kind) in KIND_FILTERS.iter().enumerate() {
        ui.checkbox(&mut f.kind[i], kind.label());
    }
}

fn content_filter_menu(ui: &mut egui::Ui, f: &mut WmFilters) {
    ui.set_min_width(250.0);
    ui.strong("按内容 / 缩略图筛选");
    if ui.button("重置本列").clicked() {
        f.content = [true; 3];
        f.text_query.clear();
    }
    ui.separator();
    for (i, label) in ["文字内容", "图片缩略图", "无文本（表单/矢量）"].iter().enumerate() {
        ui.checkbox(&mut f.content[i], *label);
    }
    ui.separator();
    ui.label("文字包含（不区分大小写）");
    ui.add(
        egui::TextEdit::singleline(&mut f.text_query)
            .desired_width(230.0)
            .hint_text("例如 DRAFT / 内部"),
    );
    ui.weak("图片与表单候选没有文本，填了关键词就不会命中。");
}

fn tab_watermark(ui: &mut egui::Ui, st: &mut AppState) {
    sync_wm_source(st);
    ui.heading("识别与去除水印");
    if need_file(ui, st) {
        return;
    }
    ui.horizontal(|ui| {
        if ui.button("识别候选").clicked() {
            detect_wm(st);
        }
        if ui.button("重新识别").clicked() {
            detect_wm(st);
        }
        ui.checkbox(&mut st.show_preview, "页面预览+候选框");
    });

    if st.cands.is_empty() {
        ui.weak("点「识别候选」后，这里列出每一条判定结果；默认全部不勾选。");
        return;
    }
    let ctx = ui.ctx().clone();
    ensure_cand_thumbs(st, &ctx);
    let visible_idx: Vec<usize> = st
        .cands
        .iter()
        .enumerate()
        .filter(|(_, c)| st.wm_filters.matches(c))
        .map(|(i, _)| i)
        .collect();
    ui.horizontal(|ui| {
        ui.label(format!(
            "显示 {} / {} 个候选（当前文档 {} 页）",
            visible_idx.len(),
            st.cands.len(),
            st.cand_total
        ));
        if st.wm_filters.any_active() {
            ui.colored_label(egui::Color32::from_rgb(70, 160, 240), "筛选生效");
            if ui.button("清除全部筛选").clicked() {
                st.wm_filters.clear_all();
            }
        }
    });
    egui::Grid::new("cands").num_columns(7).spacing([10.0, 6.0]).show(ui, |ui| {
        ui.strong("选");
        ui.strong("编号");
        let role_active = st.wm_filters.role_active();
        let kind_active = st.wm_filters.kind_active();
        let content_active = st.wm_filters.content_active();
        ui.menu_button(filter_header_text("角色", role_active), |ui| {
            role_filter_menu(ui, &mut st.wm_filters);
        });
        ui.menu_button(filter_header_text("类型", kind_active), |ui| {
            kind_filter_menu(ui, &mut st.wm_filters);
        });
        ui.menu_button(
            filter_header_text("内容 / 缩略图", content_active),
            |ui| {
                content_filter_menu(ui, &mut st.wm_filters);
            },
        );
        ui.strong("页/总");
        ui.strong("分数");
        ui.end_row();
        for &idx in &visible_idx {
            let c = &st.cands[idx];
            let mark = st.marks.get_mut(idx);
            if let Some(m) = mark {
                ui.checkbox(m, "");
            } else {
                ui.label("");
            }
            ui.label(format!("#{}", c.id));
            ui.label(c.role.label());
            ui.label(c.kind.label());
            match c.kind {
                watermark::BlockKind::Image => {
                    if let Some(tex) = st.cand_thumbs.get(idx).and_then(|t| t.as_ref()) {
                        let s = tex.size_vec2();
                        let k = (120.0 / s.x.max(1.0))
                            .min(96.0 / s.y.max(1.0))
                            .min(1.0);
                        let size = egui::vec2((s.x * k).max(1.0), (s.y * k).max(1.0));
                        ui.add(egui::Image::from_texture(tex).fit_to_exact_size(size));
                    } else if let Some(err) = st.cand_thumb_errors.get(idx).and_then(|e| e.as_ref()) {
                        ui.label("无缩略图").on_hover_text(err.as_str());
                    } else {
                        ui.label("…");
                    }
                }
                watermark::BlockKind::Form => {
                    ui.label("表单对象（见页面预览框）");
                }
                _ => {
                    if c.text.is_empty() {
                        ui.label("矢量图形（见页面预览框）");
                    } else {
                        let shown: String = if c.text.chars().count() > 90 {
                            c.text.chars().take(90).collect::<String>() + "…"
                        } else {
                            c.text.clone()
                        };
                        ui.label(format!("“{shown}”")).on_hover_text(c.text.as_str());
                    }
                }
            }
            ui.label(format!("{}/{}", c.pages.len(), st.cand_total));
            ui.label(format!("{}", c.score));
            ui.end_row();
            ui.label("");
            ui.weak(format!(
                "位置 ({:.0}%, {:.0}%)  理由: {}",
                c.pos.0 * 100.0,
                c.pos.1 * 100.0,
                c.reasons.join("、")
            ));
            for _ in 0..5 {
                ui.label("");
            }
            ui.end_row();
        }
    });
    if visible_idx.is_empty() {
        ui.weak("筛选后没有匹配的候选。点列头可调整筛选，或点「清除全部筛选」。");
    }

    ui.separator();
    if st.show_preview {
        if let Some(f0) = st.one() {
            preview_panel(ui, st, &f0);
        }
    }
    let chosen: Vec<usize> = st
        .marks
        .iter()
        .enumerate()
        .filter(|(_, m)| **m)
        .map(|(i, _)| i + 1)
        .collect();
    let hidden_selected = st
        .marks
        .iter()
        .enumerate()
        .filter(|(i, m)| **m && !visible_idx.contains(i))
        .count();
    if hidden_selected > 0 {
        ui.colored_label(
            egui::Color32::from_rgb(220, 140, 60),
            format!(
                "已勾选 {} 项（其中 {} 项被筛选隐藏，删除仍会包含）",
                chosen.len(),
                hidden_selected
            ),
        );
    } else {
        ui.label(format!("已勾选 {} 项", chosen.len()));
    }
    ui.horizontal(|ui| {
        let ids = chosen.clone();
        if ui.button("预览所选").clicked() {
            if let Some(f0) = st.one() {
                st.act(jobs::run_wm_remove(
                    &f0, &f0, &ids, None, None, st.include_review, st.include_logo, st.remove_annots, true,
                ));
            }
        }
        if ui.button("删除所选").clicked() {
            if let Some(f0) = st.one() {
                let out = f0.with_file_name(format!(
                    "{}_clean.pdf",
                    f0.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()
                ));
                st.act(jobs::run_wm_remove(
                    &f0, &out, &ids, None, None, st.include_review, st.include_logo, st.remove_annots, false,
                ));
                st.doc_rev += 1;
                st.cands.clear();
                st.marks.clear();
            }
        }
    });
    ui.horizontal(|ui| {
        num_field(ui, "按阈值", &mut st.rm_min_score, "如 70");
        ui.label("按文字:");
        ui.add(egui::TextEdit::singleline(&mut st.rm_text).desired_width(140.0).hint_text("传统文字水印"));
        ui.checkbox(&mut st.include_review, "含需确认项");
        ui.checkbox(&mut st.include_logo, "含疑似logo");
        ui.checkbox(&mut st.remove_annots, "同时删除注释水印");
        if ui.button("执行").clicked() {
            if let Some(f0) = st.one() {
                let out = f0.with_file_name(format!(
                    "{}_clean.pdf",
                    f0.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()
                ));
                let ms = if st.rm_min_score.trim().is_empty() { None } else { Some(i(&st.rm_min_score, 70) as i32) };
                let txt = if st.rm_text.trim().is_empty() { None } else { Some(st.rm_text.clone()) };
                st.act(jobs::run_wm_remove(
                    &f0,
                    &out,
                    &[],
                    ms,
                    txt.as_deref(),
                    st.include_review,
                    st.include_logo,
                    st.remove_annots,
                    false,
                ));
                st.doc_rev += 1;
                st.cands.clear();
                st.marks.clear();
            }
        }
    });
    ui.colored_label(
        egui::Color32::from_rgb(200, 120, 40),
        "提示：重复不等于水印。疑似 logo/页眉默认保护，需要你显式勾选。",
    );
}

fn tab_annotate(ui: &mut egui::Ui, st: &mut AppState) {
    if need_file(ui, st) {
        return;
    }
    ui.heading("添加文字水印");
    ui.horizontal(|ui| {
        ui.label("文字:");
        ui.add(egui::TextEdit::singleline(&mut st.wm_text).desired_width(180.0));
        num_field(ui, "字号", &mut st.wm_size, "48");
        num_field(ui, "角度", &mut st.wm_angle, "45");
        num_field(ui, "透明度", &mut st.wm_opacity, "0.15");
        if ui.button("添加").clicked() {
            if let Some(f0) = st.one() {
                let out = f0.with_file_name(format!(
                    "{}_wm.pdf",
                    f0.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()
                ));
                let text = st.wm_text.clone();
                st.act(jobs::run_add_watermark(
                    &f0,
                    &text,
                    f(&st.wm_size, 48.0),
                    f(&st.wm_angle, 45.0),
                    f(&st.wm_opacity, 0.15),
                    &out,
                ));
            }
        }
    });
    ui.colored_label(
        egui::Color32::from_rgb(200, 120, 40),
        "当前水印字体为内置 Helvetica，中文会被替换成 ?。",
    );

    ui.separator();
    ui.heading("添加页码");
    ui.horizontal(|ui| {
        ui.label("格式:");
        ui.add(egui::TextEdit::singleline(&mut st.pn_format).desired_width(140.0).hint_text("{n} / {total}"));
        num_field(ui, "字号", &mut st.pn_size, "10");
        ui.label("位置:");
        ui.add(egui::TextEdit::singleline(&mut st.pn_pos).desired_width(120.0).hint_text("bottom-center"));
        num_field(ui, "起始", &mut st.pn_start, "1");
        if ui.button("添加").clicked() {
            if let Some(f0) = st.one() {
                let out = f0.with_file_name(format!(
                    "{}_num.pdf",
                    f0.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()
                ));
                st.act(jobs::run_page_num(
                    &f0,
                    &out,
                    &st.pn_format,
                    f(&st.pn_size, 10.0),
                    &st.pn_pos,
                    u(&st.pn_start, 1) as u32,
                    24.0,
                ));
            }
        }
    });
}

fn ensure_engine(st: &mut AppState) -> bool {
    if st.engine.is_some() {
        return true;
    }
    if st.engine_failed {
        return false;
    }
    match render::Engine::try_open(None) {
        Some(e) => {
            st.push_log(format!("pdfium 已就绪: {}", e.lib.display()));
            st.engine = Some(e);
            true
        }
        None => {
            st.engine_failed = true;
            st.push_log(render::missing_hint());
            false
        }
    }
}

/// 渲染页面缩略图并把候选框画上去。没有 painter（自检环境）时直接跳过。
fn preview_panel(ui: &mut egui::Ui, st: &mut AppState, file: &std::path::Path) {
    if !ensure_engine(st) {
        return;
    }
    let width = st.preview_width.trim().parse::<u32>().unwrap_or(900).clamp(200, 4000);
    let total = {
        match st.engine.as_ref().and_then(|e| e.load(file).ok()).map(|d| d.pages().len() as usize) {
            Some(t) => t,
            None => {
                ui.colored_label(egui::Color32::from_rgb(200, 120, 40), "该文件无法用 pdfium 打开（可能已加密）");
                return;
            }
        }
    };
    if st.page_pick == 0 || st.page_pick > total {
        st.page_pick = 1;
    }

    ui.horizontal(|ui| {
        if ui.button("◀ 上一页").clicked() && st.page_pick > 1 {
            st.page_pick -= 1;
        }
        ui.label(format!("预览第 {}/{} 页", st.page_pick, total));
        if ui.button("下一页 ▶").clicked() && st.page_pick < total {
            st.page_pick += 1;
        }
        num_field(ui, "宽度", &mut st.preview_width, "px");
        if ui.button("重画").clicked() {
            st.thumb_key = 0;
        }
    });

    let marks = st.marks.clone();
    let boxes: Vec<(usize, (f32, f32, f32, f32), bool)> = st
        .cands
        .iter()
        .enumerate()
        .filter_map(|(i, c)| {
            c.page_boxes
                .iter()
                .find(|(pg, _)| *pg == st.page_pick as u32)
                .map(|(_, b)| (c.id, *b, marks.get(i).copied().unwrap_or(false)))
        })
        .collect();

    let key = {
        let mut h: u64 = 0xcbf29ce484222325;
        for b in file.to_string_lossy().as_bytes() {
            h = (h ^ *b as u64).wrapping_mul(0x100000001b3);
        }
        h ^ ((st.page_pick as u64) << 8) ^ ((width as u64) << 24) ^ (st.doc_rev << 40)
    };

    if st.thumb_key != key || st.thumb.is_none() {
        let eng = st.engine.as_ref().expect("engine");
        match eng.load(file).and_then(|d| eng.render_rgba(&d, st.page_pick - 1, width)) {
            Ok(img) => {
                let (w, h) = (img.width() as usize, img.height() as usize);
                let ci = egui::ColorImage::from_rgba_unmultiplied([w, h], img.as_raw());
                let tex = ui.ctx().load_texture(
                    "page_thumb",
                    ci,
                    egui::TextureOptions::default(),
                );
                st.thumb = Some(tex);
                st.thumb_key = key;
                st.thumb_boxes = boxes.clone();
            }
            Err(e) => {
                st.push_log(format!("预览失败: {e}"));
                return;
            }
        }
    }

    let Some(tex) = st.thumb.clone() else { return };
    let tsize = tex.size_vec2();
    let aspect = tsize.x.max(1.0) / tsize.y.max(1.0);
    let max_w = (ui.available_width() - 16.0).min(420.0);
    let size = egui::vec2(max_w, max_w / aspect);
    let (rect, _resp) = ui.allocate_exact_size(size, egui::Sense::hover());
    ui.put(rect, egui::Image::from_texture(&tex).fit_to_exact_size(size));
    {
        let painter = ui.painter();
        for (id, (x0, y0, x1, y1), chosen) in &boxes {
            // PDF 归一化坐标原点在左下，界面原点在左上，需要翻 y
            let p0 = rect.min + egui::vec2(x0 * rect.width(), (1.0 - y1) * rect.height());
            let p1 = rect.min + egui::vec2(x1 * rect.width(), (1.0 - y0) * rect.height());
            let r = egui::Rect::from_min_max(p0, p1);
            let color = if *chosen {
                egui::Color32::from_rgb(235, 70, 70)
            } else {
                egui::Color32::from_rgb(70, 160, 240)
            };
            painter.rect_stroke(r, 2.0_f32, egui::Stroke::new(2.0_f32, color));
            painter.text(
                r.left_top() + egui::vec2(3.0, 11.0),
                egui::Align2::LEFT_TOP,
                format!("#{id}"),
                egui::FontId::proportional(12.0),
                color,
            );
        }
    }
    ui.label(format!(
        "蓝框=未勾选候选，红框=已选待删除；共 {} 个候选落在此页",
        boxes.len()
    ));
}


/// 界面里可编辑的一行书签。页码用字符串存，便于区分"留空=不跳转"与"填错了"
#[derive(Debug, Clone)]
pub struct BmEdit {
    pub level: usize,
    pub title: String,
    pub page: String,
    pub collapse: bool,
}

impl BmEdit {
    pub fn from_row(r: &crate::bookmarks::BmRow) -> Self {
        BmEdit {
            level: r.level,
            title: r.title.clone(),
            page: r.page.map(|p| p.to_string()).unwrap_or_default(),
            collapse: r.collapse,
        }
    }

    /// 页码留空视为"不跳转"；填了但不是数字则报错，不静默丢弃跳转
    pub fn to_row(&self) -> Result<crate::bookmarks::BmRow, String> {
        let t = self.page.trim();
        let page = if t.is_empty() {
            None
        } else {
            Some(t.parse::<u32>().map_err(|_| {
                format!("「{}」的页码「{}」不是数字", self.title, self.page)
            })?)
        };
        Ok(crate::bookmarks::BmRow {
            level: self.level,
            title: self.title.clone(),
            page,
            collapse: self.collapse,
        })
    }
}

pub fn edits_to_rows(edits: &[BmEdit]) -> (Vec<crate::bookmarks::BmRow>, Vec<String>) {
    let mut rows = Vec::new();
    let mut errs = Vec::new();
    for e in edits {
        match e.to_row() {
            Ok(r) => rows.push(r),
            Err(m) => errs.push(m),
        }
    }
    (rows, errs)
}

fn tab_stream(ui: &mut egui::Ui, st: &mut AppState) {
    if need_file(ui, st) {
        return;
    }
    ui.heading("内容流：查看与正则替换");
    ui.colored_label(
        egui::Color32::from_rgb(220, 140, 40),
        "这是全工具风险最高的操作：直接改写绘制指令。先「预览命中」再「执行替换」，输出文件不得等于输入。",
    );

    ui.horizontal(|ui| {
        ui.label("页范围:");
        ui.add(egui::TextEdit::singleline(&mut st.st_pages).desired_width(90.0).hint_text("1- 或 3-8"));
        ui.label("断言命中数:");
        ui.add(
            egui::TextEdit::singleline(&mut st.st_expect)
                .desired_width(60.0)
                .hint_text("如 120"),
        );
        ui.hyperlink("留空=不断言；填了就必须等于实际命中，否则中止");
    });
    ui.horizontal(|ui| {
        ui.label("正则:");
        ui.add(egui::TextEdit::singleline(&mut st.st_pattern).desired_width(420.0).hint_text(r"\(CONFIDENTIAL\)"));
    });
    ui.horizontal(|ui| {
        ui.label("替换为:");
        ui.add(egui::TextEdit::singleline(&mut st.st_with).desired_width(420.0).hint_text("(CLEARED)"));
    });
    ui.horizontal(|ui| {
        ui.label("输出到:");
        ui.add(egui::TextEdit::singleline(&mut st.st_out).desired_width(300.0).hint_text("out.pdf"));
        ui.checkbox(&mut st.st_expand, "展开 $1");
        ui.checkbox(&mut st.st_render_check, "渲染前后对比");
    });
    ui.horizontal(|ui| {
        let f0 = match st.one() {
            Some(f) => f,
            None => return,
        };
        if ui.button("查看内容流").clicked() {
            let spec = if st.st_pages.trim().is_empty() { "1-".to_string() } else { st.st_pages.trim().to_string() };
            st.act(jobs::run_stream_dump(&f0, &spec, None));
        }
        if ui.button("预览命中").clicked() {
            let (spec, exp, out) = (st.st_pages.trim().to_string(), st.st_expect.clone(), st.st_out.trim().to_string());
            match pick_expect(&exp) {
                Ok(e) => st.act(jobs::run_stream_replace(
                    &f0, &st.st_pattern, &st.st_with, &spec_or(&spec), &out_path_or(&out, &f0, "stream"),
                    true, e, st.st_expand, 6, false, 600, false,
                )),
                Err(m) => st.push_log(m),
            }
        }
        if ui.button("执行替换").clicked() {
            let (spec, exp, out) = (st.st_pages.trim().to_string(), st.st_expect.clone(), st.st_out.trim().to_string());
            if out.trim().is_empty() {
                st.push_log("请先填「输出到」，本工具不会就地修改原文件");
                return;
            }
            match pick_expect(&exp) {
                Ok(e) => st.act(jobs::run_stream_replace(
                    &f0, &st.st_pattern, &st.st_with, &spec_or(&spec), std::path::Path::new(&out),
                    false, e, st.st_expand, 4, st.st_render_check, 600, false,
                )),
                Err(m) => st.push_log(m),
            }
        }
    });
}

fn spec_or(s: &str) -> String {
    if s.trim().is_empty() { "1-".to_string() } else { s.trim().to_string() }
}

fn pick_expect(s: &str) -> Result<Option<usize>, String> {
    let t = s.trim();
    if t.is_empty() {
        return Ok(None);
    }
    t.parse::<usize>().map(Some).map_err(|_| format!("断言命中数「{s}」不是数字"))
}

fn out_path_or(v: &str, src: &std::path::Path, tag: &str) -> std::path::PathBuf {
    if v.trim().is_empty() {
        src.with_file_name(format!(
            "{}_{}.pdf",
            src.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default(),
            tag
        ))
    } else {
        std::path::PathBuf::from(v.trim())
    }
}

fn tab_bookmarks(ui: &mut egui::Ui, st: &mut AppState) {
    if need_file(ui, st) {
        return;
    }
    ui.heading("书签（大纲）");
    // 切到本页且换了文件，就自动读一次（只读操作，不会改文件）
    if let Some(cur) = st.one() {
        let cur_s = cur.display().to_string();
        if st.bm_loaded_from != cur_s {
            st.bm_loaded_from = cur_s.clone();
            st.bm_from = cur_s.clone();
            match jobs::load_bookmarks(&cur) {
                Ok((rows, total)) => {
                    st.bm_total = total;
                    st.bm_edits = rows.iter().map(BmEdit::from_row).collect();
                    st.bm_sel = 0;
                    st.bm_out = cur
                        .with_file_name(format!(
                            "{}_bm.pdf",
                            cur.file_stem().map(|x| x.to_string_lossy().to_string()).unwrap_or_default()
                        ))
                        .display()
                        .to_string();
                    st.push_log(if rows.is_empty() {
                        format!("{} 没有书签，可以点「加同级」从头建（共 {total} 页）", cur_s)
                    } else {
                        format!("自动读入 {} 条书签（共 {total} 页）", rows.len())
                    });
                }
                Err(e) => st.push_log(format!("书签读取失败: {e}")),
            }
        }
    }
    ui.horizontal(|ui| {
        let f0 = match st.one() {
            Some(f) => f,
            None => return,
        };
        if ui.button("载入书签").clicked() {
            match jobs::load_bookmarks(&f0) {
                Ok((rows, total)) => {
                    st.bm_total = total;
                    st.bm_from = f0.display().to_string();
                    st.bm_edits = rows.iter().map(BmEdit::from_row).collect();
                    st.bm_sel = 0;
                    st.push_log(format!("读入 {} 条书签（共 {total} 页）", rows.len()));
                    if st.bm_out.trim().is_empty() {
                        st.bm_out = f0
                            .with_file_name(format!(
                                "{}_bm.pdf",
                                f0.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()
                            ))
                            .display()
                            .to_string();
                    }
                }
                Err(e) => st.push_log(format!("载入失败: {e}")),
            }
        }
        if ui.button("导出 TSV").clicked() {
            let (rows, errs) = edits_to_rows(&st.bm_edits);
            if !errs.is_empty() {
                for e in &errs {
                    st.push_log(e.clone());
                }
                return;
            }
            match st.one() {
                Some(f) => {
                    let stem = f
                        .file_stem()
                        .map(|s| s.to_string_lossy().to_string())
                        .unwrap_or_default();
                    let out = f.with_file_name(format!("{stem}_bookmarks.tsv"));
                    match std::fs::write(&out, jobs::bookmarks_tsv(&rows).as_bytes()) {
                        Ok(_) => st.push_log(format!("书签表已导出 -> {}", out.display())),
                        Err(e) => st.push_log(format!("书签表导出失败: {e}")),
                    }
                }
                None => {}
            }
        }
        ui.label(format!(
            "当前 {} 条（原文档 {} 页，来源 {}）",
            st.bm_edits.len(),
            st.bm_total,
            if st.bm_from.is_empty() { "未载入" } else { st.bm_from.as_str() }
        ));
    });

    ui.horizontal(|ui| {
        if ui.button("加同级").clicked() {
            let lv = st.bm_edits.get(st.bm_sel).map(|e| e.level).unwrap_or(1);
            let at = st.bm_sel + 1;
            st.bm_edits.insert(at, BmEdit { level: lv, title: "新书签".into(), page: String::new(), collapse: false });
            st.bm_sel = at;
        }
        if ui.button("加子项").clicked() {
            let lv = st.bm_edits.get(st.bm_sel).map(|e| e.level).unwrap_or(1) + 1;
            let at = st.bm_sel + 1;
            st.bm_edits.insert(at, BmEdit { level: lv, title: "子项".into(), page: String::new(), collapse: false });
            st.bm_sel = at;
        }
        if ui.button("上移").clicked() && st.bm_sel > 0 {
            st.bm_edits.swap(st.bm_sel - 1, st.bm_sel);
            st.bm_sel -= 1;
        }
        if ui.button("下移").clicked() && st.bm_sel + 1 < st.bm_edits.len() {
            st.bm_edits.swap(st.bm_sel, st.bm_sel + 1);
            st.bm_sel += 1;
        }
        if ui.button("校验").clicked() {
            let (rows, errs) = edits_to_rows(&st.bm_edits);
            for e in &errs {
                st.push_log(e.clone());
            }
            if errs.is_empty() {
                st.act(jobs::validate_bookmarks(&rows, st.bm_total).map(|_| "校验通过：层级与页码都没有问题\n".to_string()));
            }
        }
    });

    egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
        let n = st.bm_edits.len();
        for i in 0..n {
            let sel = st.bm_sel == i;
            ui.horizontal(|ui| {
                if ui.selectable_label(sel, format!("#{i}")).clicked() {
                    st.bm_sel = i;
                }
                let e = &mut st.bm_edits[i];
                let mut lv = e.level as i32;
                if ui.add(egui::DragValue::new(&mut lv).range(1..=6)).changed() {
                    e.level = lv.max(1) as usize;
                }
                ui.add(egui::TextEdit::singleline(&mut e.title).desired_width(230.0));
                ui.add(egui::TextEdit::singleline(&mut e.page).desired_width(44.0).hint_text("页"));
                ui.checkbox(&mut e.collapse, "折叠");
                if ui.button("删").clicked() {
                    st.bm_edits.remove(i);
                    st.bm_sel = st.bm_sel.min(st.bm_edits.len().saturating_sub(1));
                }
            });
        }
        if n == 0 {
            ui.weak("（点「载入书签」读取当前文件，或用「加同级」从零开始建）");
        }
    });

    ui.horizontal(|ui| {
        ui.label("另存为新 PDF:");
        ui.add(egui::TextEdit::singleline(&mut st.bm_out).desired_width(320.0));
        let f0 = st.one();
        if ui.button("应用并另存").clicked() {
            let (rows, errs) = edits_to_rows(&st.bm_edits);
            for e in &errs {
                st.push_log(e.clone());
            }
            if !errs.is_empty() {
                return;
            }
            match (f0, if st.bm_out.trim().is_empty() { None } else { Some(std::path::PathBuf::from(st.bm_out.trim())) }) {
                (Some(f), Some(o)) => st.act(jobs::save_bookmarks(&f, &rows, &o, false)),
                _ => st.push_log("请先填「另存为新 PDF」的输出路径"),
            }
        }
    });
}

/// 中文字体：egui 自带字体没有 CJK，必须挂一个系统字体，否则界面全是方块
pub fn setup_fonts(ctx: &egui::Context) -> Option<String> {
    let candidates = [
        "C:\\Windows\\Fonts\\msyh.ttc",
        "C:\\Windows\\Fonts\\msyh.ttf",
        "C:\\Windows\\Fonts\\simhei.ttf",
        "/System/Library/Fonts/PingFang.ttc",
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc",
        "/usr/share/fonts/wqy-zenhei/wqy-zenhei.ttc",
        "/usr/share/fonts/wenquanyi/wqy-zenhei/wqy-zenhei.ttc",
    ];
    for path in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            let mut fonts = egui::FontDefinitions::default();
            fonts.font_data.insert("cjk".to_owned(), egui::FontData::from_owned(bytes));
            for fam in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
                fonts.families.entry(fam).or_default().insert(0, "cjk".to_owned());
            }
            ctx.set_fonts(fonts);
            return Some(path.to_string());
        }
    }
    None
}

fn panel_card() -> egui::Frame {
    egui::Frame::none()
        .fill(egui::Color32::WHITE)
        .stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(226, 232, 240)))
        .rounding(egui::Rounding::same(10.0))
        .inner_margin(egui::Margin::same(10.0))
}

/// 桌面效率工具的浅色主题：文档灰 + 扫描蓝，控件有清晰的悬停/焦点/选中态。
pub fn setup_theme(ctx: &egui::Context) {
    let blue = egui::Color32::from_rgb(37, 99, 235);
    let text = egui::Color32::from_rgb(15, 23, 42);
    let border = egui::Color32::from_rgb(203, 213, 225);
    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = egui::vec2(8.0, 6.0);
    style.spacing.button_padding = egui::vec2(10.0, 5.0);
    style.spacing.interact_size = egui::vec2(34.0, 26.0);
    use egui::{FontFamily, FontId, TextStyle};
    style.text_styles.insert(TextStyle::Heading, FontId::new(22.0, FontFamily::Proportional));
    style.text_styles.insert(TextStyle::Body, FontId::new(14.0, FontFamily::Proportional));
    style.text_styles.insert(TextStyle::Button, FontId::new(13.5, FontFamily::Proportional));
    style.text_styles.insert(TextStyle::Small, FontId::new(11.0, FontFamily::Proportional));
    style.text_styles.insert(TextStyle::Monospace, FontId::new(12.0, FontFamily::Monospace));

    let mut v = egui::Visuals::light();
    v.panel_fill = egui::Color32::from_rgb(244, 247, 251);
    v.window_fill = egui::Color32::WHITE;
    v.window_stroke = egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(226, 232, 240));
    v.window_rounding = egui::Rounding::same(10.0);
    v.menu_rounding = egui::Rounding::same(8.0);
    v.extreme_bg_color = egui::Color32::WHITE;
    v.faint_bg_color = egui::Color32::from_rgb(248, 250, 252);
    v.hyperlink_color = blue;
    v.selection = egui::style::Selection {
        bg_fill: blue,
        stroke: egui::Stroke::new(1.0_f32, egui::Color32::WHITE),
    };
    v.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(226, 232, 240));
    v.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0_f32, text);
    v.widgets.inactive.bg_fill = egui::Color32::WHITE;
    v.widgets.inactive.weak_bg_fill = egui::Color32::WHITE;
    v.widgets.inactive.bg_stroke = egui::Stroke::new(1.0_f32, border);
    v.widgets.inactive.fg_stroke = egui::Stroke::new(1.0_f32, text);
    v.widgets.inactive.rounding = egui::Rounding::same(6.0);
    v.widgets.inactive.expansion = 0.0;
    v.widgets.hovered.bg_fill = egui::Color32::from_rgb(239, 246, 255);
    v.widgets.hovered.weak_bg_fill = egui::Color32::from_rgb(239, 246, 255);
    v.widgets.hovered.bg_stroke = egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(147, 197, 253));
    v.widgets.hovered.fg_stroke = egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(29, 78, 216));
    v.widgets.hovered.rounding = egui::Rounding::same(6.0);
    v.widgets.hovered.expansion = 0.0;
    v.widgets.active.bg_fill = egui::Color32::from_rgb(219, 234, 254);
    v.widgets.active.weak_bg_fill = egui::Color32::from_rgb(219, 234, 254);
    v.widgets.active.bg_stroke = egui::Stroke::new(1.0_f32, blue);
    v.widgets.active.fg_stroke = egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(30, 58, 138));
    v.widgets.active.rounding = egui::Rounding::same(6.0);
    v.widgets.open.bg_fill = egui::Color32::from_rgb(239, 246, 255);
    v.widgets.open.weak_bg_fill = egui::Color32::from_rgb(239, 246, 255);
    v.widgets.open.bg_stroke = egui::Stroke::new(1.0_f32, blue);
    v.widgets.open.fg_stroke = egui::Stroke::new(1.0_f32, text);
    v.widgets.open.rounding = egui::Rounding::same(6.0);
    style.visuals = v;
    ctx.set_style(style);
}

pub fn parse_tab(s: &str) -> Option<Tab> {
    match s.trim().to_ascii_lowercase().as_str() {
        "inspect" | "info" => Some(Tab::Inspect),
        "viewer" | "view" | "read" | "reader" => Some(Tab::Viewer),
        "workbench" | "pages" | "pagestudio" | "studio" => Some(Tab::Page),
        "page" => Some(Tab::Page),
        "images" => Some(Tab::Images),
        "meta" => Some(Tab::Meta),
        "watermark" | "wm" => Some(Tab::Watermark),
        "annotate" => Some(Tab::Annotate),
        "stream" | "content" => Some(Tab::Stream),
        "bookmarks" | "bm" => Some(Tab::Bookmarks),
        _ => None,
    }
}

fn app_icon() -> egui::IconData {
    let img = image::load_from_memory(include_bytes!("../assets/icon.png"))
        .expect("内置窗口图标解码失败")
        .to_rgba8();
    let (width, height) = img.dimensions();
    egui::IconData {
        rgba: img.into_raw(),
        width,
        height,
    }
}

pub fn launch(files: Vec<PathBuf>, tab: Option<Tab>, auto_detect: bool) -> anyhow::Result<()> {
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1120.0, 760.0])
            .with_min_inner_size([900.0, 560.0])
            .with_title("PdfScalpel")
            .with_icon(app_icon()),
        ..Default::default()
    };
    eframe::run_native(
        "PdfScalpel",
        opts,
        Box::new(move |cc| {
            setup_theme(&cc.egui_ctx);
            let mut st = AppState::new_with(files, tab, auto_detect);
            match setup_fonts(&cc.egui_ctx) {
                Some(p) => {
                    eprintln!("已加载中文字体: {p}");
                    st.push_log(format!("已加载中文字体: {p}"));
                }
                None => {
                    eprintln!("警告: 未找到中文字体");
                    st.push_log("警告: 系统里没找到中文字体，界面中文可能显示为方块");
                }
            }
            Ok(Box::new(GuiApp { state: st }))
        }),
    )
    .map_err(|e| anyhow::anyhow!("窗口启动失败: {e}"))
}

struct GuiApp {
    state: AppState,
}

impl eframe::App for GuiApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        paint(ctx, &mut self.state);
    }
}

/// 无显示环境下自检：只跑界面逻辑，不创建窗口
pub fn selftest(files: Vec<PathBuf>, tab: Option<Tab>, auto_detect: bool) -> anyhow::Result<()> {
    let ctx = egui::Context::default();
    setup_theme(&ctx);
    let font = setup_fonts(&ctx);
    let mut st = AppState::new_with(files, tab, auto_detect);
    st.push_log(match font {
        Some(p) => format!("已加载中文字体: {p}"),
        None => "未找到中文字体（仅影响显示，不影响逻辑）".to_string(),
    });

    if let Some(f0) = st.one() {
        st.tab = Tab::Watermark;
        match jobs::run_wm_detect(&f0) {
            Ok((_, cands, total)) => {
                st.push_log(format!("自检: 识别到 {} 个候选（共 {total} 页）", cands.len()));
                st.cands = cands;
                let n = st.cands.len();
                st.cand_file = Some(f0.clone());
                st.cand_thumbs = vec![None; n];
                st.cand_thumb_errors = vec![None; n];
                st.marks = vec![false; st.cands.len()];
            }
            Err(e) => st.push_log(format!("自检: 识别失败 {e}")),
        }
    }

    let mut shapes = 0usize;
    let mut frames = 0usize;
    for round in 0..4 {
        for t in [
            Tab::Inspect,
            Tab::Viewer,
            Tab::Page,
            Tab::Watermark,
            Tab::Annotate,
            Tab::Stream,
            Tab::Bookmarks,
            Tab::Images,
            Tab::Meta,
        ] {
            st.tab = t;
            if t == Tab::Viewer {
                // 自检覆盖三种视图：单页、双页、书籍（第四轮再回单页）。
                st.view_mode = match round {
                    0 => ViewerMode::Single,
                    1 => ViewerMode::Double,
                    2 => ViewerMode::Book,
                    _ => ViewerMode::Single,
                };
                st.view_key = None;
            }
            if t == Tab::Page {
                // 第一轮顺带渲染“页面几何 / 合并工具…”窗口，确认它不会 panic。
                st.show_page_tools = round == 0;
            }
            let out = ctx.run(egui::RawInput::default(), |c| paint(c, &mut st));
            shapes += out.shapes.len();
            frames += 1;
        }
    }
    let pdfium = match render::find_library() {
        Some(p) => format!("pdfium: {}", p.display()),
        None => "pdfium: 未找到（预览不可用）".to_string(),
    };
    println!(
        "{pdfium}；界面自检：渲染 {} 帧，绘制元素 {} 个，日志 {} 行，候选 {} 个",
        frames,
        shapes,
        st.log.len(),
        st.cands.len()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bookmarks::BmRow;

    fn edit(level: usize, title: &str, page: &str, collapse: bool) -> BmEdit {
        BmEdit { level, title: title.into(), page: page.into(), collapse }
    }

    /// 界面行与数据行互转必须无损
    #[test]
    fn edit_row_roundtrip_preserves_fields() {
        let r = BmRow { level: 2, title: "1.1 背景".into(), page: Some(7), collapse: true };
        let e = BmEdit::from_row(&r);
        assert_eq!(e.level, 2);
        assert_eq!(e.title, "1.1 背景");
        assert_eq!(e.page, "7");
        assert!(e.collapse);
        let back = e.to_row().unwrap();
        assert_eq!((back.level, back.title.as_str(), back.page, back.collapse),
                   (2, "1.1 背景", Some(7), true));
    }

    /// 页码留空表示"不跳转"，不能当成错误
    #[test]
    fn empty_page_means_no_destination() {
        let e = edit(1, "封面", "", false);
        assert_eq!(e.to_row().unwrap().page, None);
    }

    /// 页码填了非法值必须报错并指出是哪一行，而不是静默丢掉跳转
    #[test]
    fn invalid_page_is_reported_with_row_number() {
        let edits = vec![edit(1, "第一章", "1", false), edit(1, "坏行", "abc", false)];
        let (rows, errs) = edits_to_rows(&edits);
        assert_eq!(rows.len(), 1, "坏行不应进入结果");
        assert_eq!(errs.len(), 1, "应报告一条错误");
        assert!(errs[0].contains("坏行"), "错误应指出行标题: {}", errs[0]);
    }

    fn fake_cand(kind: watermark::BlockKind, role: watermark::Role, text: &str) -> watermark::Candidate {
        watermark::Candidate {
            id: 1,
            sig: "s".into(),
            kind,
            role,
            pages: vec![1],
            text: text.into(),
            score: 50,
            reasons: vec![],
            pos: (0.5, 0.5),
            area: 1.0,
            bbox: (0.0, 0.0, 1.0, 1.0),
            image_id: None,
            page_boxes: vec![],
        }
    }

    #[test]
    fn candidate_filters_match_role_kind_content_and_text() {
        let text = fake_cand(watermark::BlockKind::Text, watermark::Role::Watermark, "DRAFT 内部资料");
        let image = fake_cand(watermark::BlockKind::Image, watermark::Role::NeedsReview, "");
        let vector = fake_cand(watermark::BlockKind::Vector, watermark::Role::LogoLike, "");

        let mut f = WmFilters::new();
        assert!(f.matches(&text) && f.matches(&image) && f.matches(&vector));

        f.role[0] = false; // 不显示“水印”
        assert!(!f.matches(&text));
        assert!(f.matches(&image));
        f.role = [true; 3];

        f.kind[1] = false; // 不显示“图片”
        assert!(!f.matches(&image));
        assert!(f.matches(&text));
        f.kind = [true; 5];

        f.content[0] = false; // 不显示文字内容
        assert!(!f.matches(&text));
        assert!(f.matches(&vector));
        f.content = [true; 3];

        f.text_query = "内部".into();
        assert!(f.matches(&text));
        assert!(!f.matches(&image), "无文本的图片候选不应命中文字筛选");
        f.text_query = "draft".into();
        assert!(f.matches(&text), "文字筛选应不区分大小写");
        f.clear_all();
        assert!(f.matches(&image) && !f.any_active());
    }

    #[test]
    fn viewer_modes_single_double_and_book_navigate_by_spread() {
        assert_eq!(spread_start(ViewerMode::Single, 4, 6), 4);
        assert_eq!(spread_pages(ViewerMode::Single, 4, 6), vec![4]);

        assert_eq!(spread_start(ViewerMode::Double, 2, 6), 1);
        assert_eq!(spread_start(ViewerMode::Double, 6, 6), 5);
        assert_eq!(spread_pages(ViewerMode::Double, 1, 6), vec![1, 2]);
        assert_eq!(spread_pages(ViewerMode::Double, 5, 6), vec![5, 6]);
        assert_eq!(next_spread_start(ViewerMode::Double, 1, 6), Some(3));
        assert_eq!(next_spread_start(ViewerMode::Double, 5, 6), None);
        assert_eq!(prev_spread_start(ViewerMode::Double, 5, 6), Some(3));
        assert_eq!(prev_spread_start(ViewerMode::Double, 1, 6), None);

        // 书籍视图：封面单独一页，之后是 (2,3)、(4,5)…
        assert_eq!(spread_pages(ViewerMode::Book, 1, 5), vec![1]);
        assert_eq!(spread_pages(ViewerMode::Book, 4, 5), vec![4, 5]);
        assert_eq!(spread_pages(ViewerMode::Book, 5, 5), vec![4, 5]);
        assert_eq!(next_spread_start(ViewerMode::Book, 1, 5), Some(2));
        assert_eq!(next_spread_start(ViewerMode::Book, 2, 5), Some(4));
        assert_eq!(next_spread_start(ViewerMode::Book, 4, 5), None);
        assert_eq!(prev_spread_start(ViewerMode::Book, 4, 5), Some(2));
        assert_eq!(prev_spread_start(ViewerMode::Book, 2, 5), Some(1));
        assert_eq!(visible_range_label(ViewerMode::Book, 2, 5), "第 2–3 / 5 页");
    }

    #[test]
    fn ctrl_wheel_changes_zoom_and_plain_wheel_does_not() {
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(400.0, 300.0));
        let mut zoom = 1.0f32;
        let wheel = |modifiers: egui::Modifiers| egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, 50.0),
            modifiers,
        };
        let raw = egui::RawInput {
            screen_rect: Some(screen),
            modifiers: egui::Modifiers {
                ctrl: true,
                ..Default::default()
            },
            events: vec![
                egui::Event::PointerMoved(egui::pos2(200.0, 150.0)),
                wheel(egui::Modifiers {
                    ctrl: true,
                    ..Default::default()
                }),
            ],
            ..Default::default()
        };
        let _ = ctx.run(raw, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                apply_ctrl_wheel(ui, &mut zoom, 0.25, 3.0);
            });
        });
        assert!(zoom > 1.0, "Ctrl+滚轮向上应该放大，实际 {zoom}");
        let before = zoom;
        let raw = egui::RawInput {
            screen_rect: Some(screen),
            events: vec![wheel(egui::Modifiers::default())],
            ..Default::default()
        };
        let _ = ctx.run(raw, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                apply_ctrl_wheel(ui, &mut zoom, 0.25, 3.0);
            });
        });
        assert_eq!(zoom, before, "不按 Ctrl 的滚轮不应改变缩放");
    }
}
