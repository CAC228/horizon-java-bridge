use crate::{MAX_JSON_BYTES, Result, check};
use std::fs::{File, Metadata, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

pub(crate) fn component(s: &str) -> Result<()> {
    let bad = s.is_empty()
        || s.len() > 220
        || s.ends_with(['.', ' '])
        || s.starts_with(' ')
        || s.chars().any(|c| {
            c.is_control() || matches!(c, '/' | '\\' | ':' | '<' | '>' | '"' | '|' | '?' | '*')
        });
    check(!bad, "invalid file name")?;
    let stem = s
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    let reserved = matches!(
        stem.as_str(),
        "CON" | "PRN" | "NUL" | "AUX" | "CONIN$" | "CONOUT$"
    ) || stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|tail| {
            matches!(
                tail,
                "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        });
    check(!reserved, "reserved file name")
}
pub(crate) fn target(s: &str) -> Result<()> {
    component(s)?;
    check(
        !s.starts_with('.')
            && s.len() <= 180
            && s.bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.')),
        "target must be one portable file name",
    )
}
fn no_link(meta: &Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return false;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return false;
        }
    }
    true
}
fn directory(p: &Path) -> Result<PathBuf> {
    let meta = p
        .symlink_metadata()
        .map_err(|e| format!("{}: {e}", p.display()))?;
    check(
        meta.is_dir() && no_link(&meta),
        "expected ordinary directory",
    )?;
    p.canonicalize()
        .map_err(|e| format!("{}: {e}", p.display()))
}
pub(crate) fn child_dir(root: &Path, leaf: &str) -> Result<PathBuf> {
    component(leaf)?;
    let parent = directory(root)?;
    let path = directory(&parent.join(leaf))?;
    check(
        path.parent() == Some(parent.as_path()),
        "directory outside root",
    )?;
    Ok(path)
}
pub(crate) fn load_child(
    root: &Path,
    leaf: &str,
    max: usize,
    expected: Option<usize>,
) -> Result<Vec<u8>> {
    component(leaf)?;
    let dir = directory(root)?;
    let path = dir.join(leaf);
    let absolute = path.canonicalize().map_err(|e| format!("{leaf}: {e}"))?;
    check(
        absolute.parent() == Some(dir.as_path()),
        "path outside root",
    )?;
    read_file(&path, max, expected)
}
fn read_file(path: &Path, max: usize, expected: Option<usize>) -> Result<Vec<u8>> {
    let meta = path
        .symlink_metadata()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    check(meta.is_file() && no_link(&meta), "expected ordinary file")?;
    let f = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let meta = f.metadata().map_err(|e| e.to_string())?;
    check(
        meta.is_file() && meta.len() <= max as u64,
        "file size limit",
    )?;
    if let Some(size) = expected {
        check(meta.len() == size as u64, "source length mismatch")?
    }
    let size = meta.len() as usize;
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(size)
        .map_err(|_| "allocation refused")?;
    f.take(size as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    check(bytes.len() == size, "source changed while reading")?;
    Ok(bytes)
}
pub fn read_config(path: &Path) -> Result<Vec<u8>> {
    read_file(path, MAX_JSON_BYTES, None)
}
/// Exclusively create a previously absent file. The parent must already exist.
pub fn write_new(path: &Path, data: &[u8]) -> Result<()> {
    let leaf = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("bad output name")?;
    component(leaf)?;
    let parent = path.parent().ok_or("missing output parent")?;
    let parent = directory(if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    })?;
    let path = parent.join(leaf);
    let mut out = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    out.write_all(data)
        .and_then(|_| out.sync_all())
        .map_err(|e| format!("{}: {e}", path.display()))
}
pub(crate) fn output_directory(path: &Path) -> Result<PathBuf> {
    let leaf = path
        .file_name()
        .and_then(|x| x.to_str())
        .ok_or("missing output name")?;
    component(leaf)?;
    let p = path.parent().ok_or("missing output parent")?;
    let dir = directory(if p.as_os_str().is_empty() {
        Path::new(".")
    } else {
        p
    })?;
    let child = dir.join(leaf);
    std::fs::create_dir(&child).map_err(|e| format!("{}: {e}", child.display()))?;
    child_dir(&dir, leaf)
}
