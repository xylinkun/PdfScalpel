//! 统一写盘工具：同文件判断、破坏性操作护栏、原子写入。
//!
//! 普通编辑允许显式用 `-o` 指向输入文件（原地修改），先写同目录临时文件再替换，
//! 中途失败不会留下半个 PDF；删除/替换内容等破坏性操作则只允许写新路径。

use anyhow::{bail, Context, Result};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn file_identity(path: &Path) -> Option<(u64, u64)> {
    let m = std::fs::metadata(path).ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        return Some((m.dev(), m.ino()));
    }
    #[cfg(not(unix))]
    {
        let _ = m;
        None
    }
}

fn lexical_absolute(path: &Path) -> PathBuf {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_default().join(path)
    };
    let mut out = PathBuf::new();
    for comp in abs.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn normalized(path: &Path) -> PathBuf {
    if let Ok(c) = std::fs::canonicalize(path) {
        return c;
    }
    // 输出文件通常还不存在：先规范化父目录，再拼回文件名。
    let abs = lexical_absolute(path);
    if let (Some(parent), Some(name)) = (abs.parent(), abs.file_name()) {
        if let Ok(p) = std::fs::canonicalize(parent) {
            return p.join(name);
        }
    }
    abs
}

/// 两个路径是否指向同一个文件（解析符号链接、相对路径；Unix 还比较 inode/设备号）。
pub fn same_file(a: &Path, b: &Path) -> bool {
    if let (Ok(x), Ok(y)) = (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        if x == y {
            return true;
        }
    }
    if let (Some(x), Some(y)) = (file_identity(a), file_identity(b)) {
        if x == y {
            return true;
        }
    }
    let (x, y) = (normalized(a), normalized(b));
    if x == y {
        return true;
    }
    #[cfg(windows)]
    {
        return x.to_string_lossy().to_lowercase() == y.to_string_lossy().to_lowercase();
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// 破坏性操作/格式转换前的硬护栏：输出绝不能是输入文件。
pub fn refuse_overwrite(out: &Path, input: &Path, action: &str) -> Result<()> {
    if same_file(out, input) {
        bail!(
            "拒绝覆盖{action}：输出与输入是同一文件（{}）。这是破坏性操作，请换一个输出路径",
            input.display()
        );
    }
    Ok(())
}

/// 先写同目录临时文件，成功后再替换目标。允许目标就是原文件。
pub fn atomic_write<F>(out: &Path, write: F) -> Result<()>
where
    F: FnOnce(&Path) -> Result<()>,
{
    let parent = out
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)
        .with_context(|| format!("创建目录 {} 失败", parent.display()))?;
    let name = out
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .ok_or_else(|| anyhow::anyhow!("输出路径缺少文件名: {}", out.display()))?;
    let n = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp = parent.join(format!(".{name}.{}.{}.tmp", std::process::id(), n));
    if let Err(e) = write(&tmp) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    if let Err(e) = std::fs::rename(&tmp, out) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e).with_context(|| format!("替换 {} 失败", out.display()));
    }
    Ok(())
}

/// 原子保存 PDF。`doc` 已经在内存里改完，允许 `out` 指向原输入文件。
pub fn save_pdf(doc: &mut lopdf::Document, out: &Path) -> Result<()> {
    atomic_write(out, |tmp| {
        doc.save(tmp)
            .map(|_| ())
            .map_err(anyhow::Error::from)
            .with_context(|| format!("写入 {} 失败", out.display()))
    })
}
