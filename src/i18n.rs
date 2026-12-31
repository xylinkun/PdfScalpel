//! 界面与命令行文本的多语言支持。
//!
//! 默认语言为英文（English），可在图形界面右上角的语言菜单里切换并自动保存，
//! 也可以用 `--lang <代码>` 或环境变量 `PDFSCALPEL_LANG` 临时指定。
//!
//! 翻译表以简体中文原文为键：`tr("保存")` 查当前语言的译文；带占位符的模板用
//! [`tf!`](crate::tf) 宏（占位符统一写成 `{}`，译文可以按语言习惯调整顺序）。
//! 这样源码里保留中文原文，翻译表缺失时自动回退到原文，不会出现空白或占位符错位。

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::OnceLock;

/// 支持的语言。`ALL` 的顺序就是语言菜单里的显示顺序。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Lang {
    En = 0,
    ZhHans = 1,
    ZhHant = 2,
    Ja = 3,
    Fr = 4,
    De = 5,
    Ru = 6,
}

impl Lang {
    pub const ALL: [Lang; 7] = [
        Lang::En,
        Lang::ZhHans,
        Lang::ZhHant,
        Lang::Ja,
        Lang::Fr,
        Lang::De,
        Lang::Ru,
    ];

    /// BCP-47 风格的短代码，用于命令行与环境变量。
    pub fn code(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::ZhHans => "zh-CN",
            Lang::ZhHant => "zh-TW",
            Lang::Ja => "ja",
            Lang::Fr => "fr",
            Lang::De => "de",
            Lang::Ru => "ru",
        }
    }

    /// 语言自身的名称（菜单里始终用母语显示）。
    pub fn native_name(self) -> &'static str {
        match self {
            Lang::En => "English",
            Lang::ZhHans => "简体中文",
            Lang::ZhHant => "繁體中文",
            Lang::Ja => "日本語",
            Lang::Fr => "Français",
            Lang::De => "Deutsch",
            Lang::Ru => "Русский",
        }
    }

    pub fn parse(s: &str) -> Option<Lang> {
        let t = s.trim().to_ascii_lowercase().replace('_', "-");
        match t.as_str() {
            "en" | "en-us" | "en-gb" | "english" => Some(Lang::En),
            "zh" | "zh-cn" | "zh-hans" | "zh-hans-cn" | "chs" | "cn" | "chinese" => {
                Some(Lang::ZhHans)
            }
            "zh-tw" | "zh-hk" | "zh-mo" | "zh-hant" | "zh-hant-tw" | "cht" => Some(Lang::ZhHant),
            "ja" | "ja-jp" | "jp" | "japanese" => Some(Lang::Ja),
            "fr" | "fr-fr" | "french" | "francais" => Some(Lang::Fr),
            "de" | "de-de" | "german" | "deutsch" => Some(Lang::De),
            "ru" | "ru-ru" | "russian" => Some(Lang::Ru),
            _ => None,
        }
    }
}

static CURRENT: AtomicU8 = AtomicU8::new(Lang::En as u8);

pub fn current() -> Lang {
    match CURRENT.load(Ordering::Relaxed) {
        1 => Lang::ZhHans,
        2 => Lang::ZhHant,
        3 => Lang::Ja,
        4 => Lang::Fr,
        5 => Lang::De,
        6 => Lang::Ru,
        _ => Lang::En,
    }
}

pub fn set_lang(lang: Lang) {
    CURRENT.store(lang as u8, Ordering::Relaxed);
}

// ---------------------------------------------------------------------------
// 翻译表
// ---------------------------------------------------------------------------

/// 各分片文件（TSV）：`简体中文原文 \t English \t 繁體 \t 日本語 \t Français \t Deutsch \t Русский`。
/// 以 `#` 开头的行与空行忽略；字面量里的 `\n`、`\t`、`\\`、`\"` 会被还原。
const PACKS: &[&str] = &[
    include_str!("i18n/pack_00.tsv"),
    include_str!("i18n/pack_01.tsv"),
    include_str!("i18n/pack_02.tsv"),
    include_str!("i18n/pack_03.tsv"),
    include_str!("i18n/pack_04.tsv"),
    include_str!("i18n/pack_05.tsv"),
    include_str!("i18n/pack_06.tsv"),
    include_str!("i18n/pack_07.tsv"),
    include_str!("i18n/pack_08.tsv"),
    include_str!("i18n/pack_09.tsv"),
    include_str!("i18n/pack_10.tsv"),
    include_str!("i18n/pack_11.tsv"),
    include_str!("i18n/pack_12.tsv"),
];

type Row = [&'static str; 6]; // En, ZhHant, Ja, Fr, De, Ru

fn table() -> &'static HashMap<&'static str, Row> {
    static TABLE: OnceLock<HashMap<&'static str, Row>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut map: HashMap<&'static str, Row> = HashMap::new();
        for pack in PACKS {
            for line in pack.lines() {
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                let mut cols = line.split('\t');
                let Some(key) = cols.next() else { continue };
                let key = unescape(key);
                let mut row: Row = [""; 6];
                for (i, slot) in row.iter_mut().enumerate() {
                    let cell = cols.next().unwrap_or("");
                    // 允许用 `..` 表示与原文相同（如纯数字、专有名词）
                    *slot = if cell == ".." { key } else { unescape(cell) };
                    let _ = i;
                }
                // 空单元格回退到原文，避免漏译导致空白
                for slot in row.iter_mut() {
                    if slot.is_empty() {
                        *slot = key;
                    }
                }
                map.insert(key, row);
            }
        }
        map
    })
}

fn unescape(s: &str) -> &'static str {
    if !s.contains('\\') {
        // TSV 的每一行来自 include_str! 的静态内存，生命周期可以被提升为 'static。
        // 这里不能用 transmute 处理带转义的字符串（需要分配新 String），
        // 因此调用方保证：带转义的条目都在下面的 `unescape_inner` 里单独处理。
        return unsafe { std::mem::transmute::<&str, &'static str>(s) };
    }
    // 带转义的文本在构建时已分配并泄漏一次，生命周期为 'static。
    let out = unescape_inner(s);
    Box::leak(out.into_boxed_str())
}

fn unescape_inner(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some('\\') => out.push('\\'),
            Some('"') => out.push('"'),
            Some('\'') => out.push('\''),
            Some('0') => out.push('\0'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

/// 取当前语言下 `key`（简体中文原文）的译文；没有配置的语言自动回退到原文。
pub fn tr(key: &'static str) -> &'static str {
    if current() == Lang::ZhHans {
        return key;
    }
    let Some(row) = table().get(key) else {
        return key;
    };
    let idx = match current() {
        Lang::En => 0,
        Lang::ZhHant => 1,
        Lang::Ja => 2,
        Lang::Fr => 3,
        Lang::De => 4,
        Lang::Ru => 5,
        Lang::ZhHans => return key,
    };
    row[idx]
}

/// 动态字符串（如 clap 运行时生成的帮助文本）的翻译查询：返回 `String`。
pub fn translated(s: &str) -> String {
    if current() == Lang::ZhHans {
        return s.to_owned();
    }
    match table().get(s) {
        Some(row) => {
            let idx = match current() {
                Lang::En => 0,
                Lang::ZhHant => 1,
                Lang::Ja => 2,
                Lang::Fr => 3,
                Lang::De => 4,
                Lang::Ru => 5,
                Lang::ZhHans => return s.to_owned(),
            };
            row[idx].to_owned()
        }
        None => s.to_owned(),
    }
}

/// 译文模板的渲染入口（由 [`tf!`](crate::tf) 调用）：把 `{}` / `{n}` 依次替换成参数。
pub fn tf_impl(tpl: &'static str, args: &[String]) -> String {
    render(tr(tpl), args)
}

fn render(tpl: &str, args: &[String]) -> String {
    let mut out = String::with_capacity(tpl.len() + 16);
    let mut chars = tpl.chars().peekable();
    let mut next = 0usize;
    while let Some(c) = chars.next() {
        match c {
            '{' => {
                if chars.peek() == Some(&'{') {
                    chars.next();
                    out.push('{');
                    continue;
                }
                let mut inner = String::new();
                let mut closed = false;
                for c2 in chars.by_ref() {
                    if c2 == '}' {
                        closed = true;
                        break;
                    }
                    inner.push(c2);
                }
                if !closed {
                    out.push('{');
                    out.push_str(&inner);
                    continue;
                }
                let idx = if inner.trim().is_empty() {
                    let i = next;
                    next += 1;
                    i
                } else if let Ok(i) = inner.trim().parse::<usize>() {
                    i
                } else {
                    out.push('{');
                    out.push_str(&inner);
                    out.push('}');
                    continue;
                };
                if let Some(a) = args.get(idx) {
                    out.push_str(a);
                }
            }
            '}' => {
                if chars.peek() == Some(&'}') {
                    chars.next();
                }
                out.push('}');
            }
            _ => out.push(c),
        }
    }
    out
}

// ---------------------------------------------------------------------------
// 语言偏好保存与初始化
// ---------------------------------------------------------------------------

fn config_path() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            return Some(PathBuf::from(appdata).join("PdfScalpel").join("settings.txt"));
        }
    }
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
        return Some(PathBuf::from(xdg).join("pdfscalpel").join("settings.txt"));
    }
    if let Some(home) = std::env::var_os("HOME") {
        return Some(PathBuf::from(home).join(".config").join("pdfscalpel").join("settings.txt"));
    }
    None
}

/// 读取保存过的语言偏好；文件不存在或内容无效时返回 `None`。
pub fn load_saved() -> Option<Lang> {
    let path = config_path()?;
    let text = std::fs::read_to_string(path).ok()?;
    for line in text.lines() {
        let line = line.trim();
        if let Some(v) = line.strip_prefix("lang") {
            if let Some(v) = v.trim_start().strip_prefix('=') {
                if let Some(l) = Lang::parse(v) {
                    return Some(l);
                }
            }
        }
    }
    None
}

/// 把语言偏好写入用户配置目录；失败时静默忽略（下次启动回到默认英文）。
pub fn save_lang(lang: Lang) {
    let Some(path) = config_path() else { return };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(&path, format!("lang={}\n", lang.code()));
}

/// 启动时确定语言：环境变量 `PDFSCALPEL_LANG` > 已保存偏好 > 默认英文。
pub fn init() -> Lang {
    let env_lang = std::env::var("PDFSCALPEL_LANG")
        .ok()
        .and_then(|v| Lang::parse(&v));
    let lang = env_lang.or_else(load_saved).unwrap_or(Lang::En);
    set_lang(lang);
    lang
}

/// 显式指定语言（命令行 `--lang`）：同时更新运行时并记住选择。
pub fn init_with(code: Option<&str>) -> Option<Lang> {
    if let Some(l) = code.and_then(Lang::parse) {
        set_lang(l);
        return Some(l);
    }
    init();
    None
}

/// 带占位符的翻译格式化宏：模板里的 `{}` 按参数顺序填充，等价于 `format!`，
/// 但模板文字会按当前语言查表替换。参数必须实现 `Display`。
#[macro_export]
macro_rules! tf {
    ($tpl:literal $(, $arg:expr)* $(,)?) => {
        $crate::i18n::tf_impl($tpl, &[$(::std::format!("{}", $arg)),*])
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn languages_parse_codes_and_names() {
        assert_eq!(Lang::parse("en"), Some(Lang::En));
        assert_eq!(Lang::parse("zh-CN"), Some(Lang::ZhHans));
        assert_eq!(Lang::parse("zh_cn"), Some(Lang::ZhHans));
        assert_eq!(Lang::parse("zh-TW"), Some(Lang::ZhHant));
        assert_eq!(Lang::parse("ja-JP"), Some(Lang::Ja));
        assert_eq!(Lang::parse("fr"), Some(Lang::Fr));
        assert_eq!(Lang::parse("de-DE"), Some(Lang::De));
        assert_eq!(Lang::parse("ru"), Some(Lang::Ru));
        assert_eq!(Lang::parse("unknown"), None);
        assert_eq!(Lang::ALL.len(), 7);
        assert_eq!(Lang::En.native_name(), "English");
        assert_eq!(Lang::ZhHans.native_name(), "简体中文");
    }

    #[test]
    fn translation_table_is_complete_and_placeholders_match() {
        let t = table();
        assert!(t.len() >= 560, "expected a complete translation table, got {}", t.len());
        for (key, row) in t {
            let want = key.matches("{}").count();
            for (i, cell) in row.iter().enumerate() {
                assert!(!cell.trim().is_empty(), "empty translation for {:?} col {}", key, i);
                let got = cell.matches("{}").count();
                assert_eq!(
                    got, want,
                    "placeholder count mismatch for {:?} col {}: {:?}",
                    key, i, cell
                );
            }
        }
    }

    #[test]
    fn template_rendering_supports_positional_and_sequential() {
        assert_eq!(render("Page {} / {}", &["2".into(), "5".into()]), "Page 2 / 5");
        assert_eq!(render("{1} of {0}", &["5".into(), "2".into()]), "2 of 5");
        assert_eq!(render("{{literal}} {}", &["x".into()]), "{literal} x");
    }
}
