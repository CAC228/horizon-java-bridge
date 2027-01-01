//! Validate archive layout before reading selected entries. The exact byte
//! buffer that passes SHA-256 verification is also the ZIP reader's input.
use crate::{Jar, MAX_CANDIDATES, MAX_JAR_BYTES, Result, check, checked_hash, files, manifest};
use std::collections::BTreeSet;
use std::io::{Cursor, Read};
use std::path::Path;
use zip::{CompressionMethod, ZipArchive};

pub(crate) struct Archive(ZipArchive<Cursor<Vec<u8>>>);

/// Restrict this importer to single-volume, ordinary ZIP32 mod archives.
/// In particular reject oversized metadata before the ZIP parser reserves
/// a directory based on values in an end record.
fn directory_bounds(raw: &[u8]) -> Result<(usize, usize)> {
    check(
        (22..=MAX_JAR_BYTES).contains(&raw.len()),
        "invalid archive length",
    )?;
    let first = raw.len().saturating_sub(65535 + 22);
    let at = (first..=raw.len() - 22)
        .rev()
        .find(|&at| {
            raw[at..at + 4] == *b"PK\x05\x06"
                && at + 22 + u16::from_le_bytes([raw[at + 20], raw[at + 21]]) as usize == raw.len()
        })
        .ok_or("missing ZIP32 end record")?;
    let e = &raw[at..at + 22];
    let word = |i: usize| u16::from_le_bytes([e[i], e[i + 1]]) as usize;
    let dword = |i: usize| u32::from_le_bytes([e[i], e[i + 1], e[i + 2], e[i + 3]]) as usize;
    let count = word(10);
    let len = dword(12);
    let start = dword(16);
    check(
        word(4) == 0 && word(6) == 0 && word(8) == count,
        "multi-volume archives not supported",
    )?;
    check(
        (1..=65534).contains(&count) && len <= 32 * 1024 * 1024 && count * 46 <= len,
        "central directory limits",
    )?;
    check(
        start.checked_add(len) == Some(at) && start >= 30 && raw.starts_with(b"PK\x03\x04"),
        "inconsistent ZIP32 layout",
    )?;
    Ok((count, start))
}
impl Archive {
    pub(crate) fn open(root: &Path, jar: &Jar) -> Result<Self> {
        let dir = files::child_dir(root, &jar.id.to_string())?;
        let data = files::load_child(&dir, &jar.file_name, MAX_JAR_BYTES, Some(jar.file_length))?;
        checked_hash(&data, &jar.sha256, &jar.file_name)?;
        Self::from_local(data)
    }
    pub(crate) fn classes(&self) -> impl Iterator<Item = &str> {
        self.0
            .file_names_raw()
            .filter_map(|s| std::str::from_utf8(s).ok())
            .filter_map(|s| s.strip_suffix(".class"))
            .filter(|s| {
                !s.starts_with("META-INF/") && *s != "module-info" && !s.ends_with("/package-info")
            })
    }
    pub(crate) fn from_local(data: Vec<u8>) -> Result<Self> {
        let (count, start) = directory_bounds(&data)?;
        let mut zip = ZipArchive::new(Cursor::new(data)).map_err(|e| format!("ZIP: {e}"))?;
        check(
            zip.len() == count
                && !zip.has_duplicate_names()
                && zip.offset() == 0
                && zip.central_directory_start() == start as u64,
            "ambiguous ZIP directory",
        )?;
        for raw in zip.file_names_raw() {
            let name = std::str::from_utf8(raw).map_err(|_| "non UTF-8 archive name")?;
            manifest::internal_path(name.strip_suffix('/').unwrap_or(name))?;
        }
        zip.validate_header_consistency()
            .map_err(|e| format!("ZIP header disagreement: {e}"))?;
        Ok(Self(zip))
    }
    pub(crate) fn payload_names(&self) -> Result<BTreeSet<String>> {
        let mut names = BTreeSet::new();
        for bytes in self.0.file_names_raw() {
            let name = std::str::from_utf8(bytes).map_err(|_| "member encoding")?;
            if !name.ends_with('/') && name != "META-INF/architectury-loom-nesting-metadata.json" {
                check(names.len() < 65536, "payload inventory budget")?;
                names.insert(name.to_owned());
            }
        }
        Ok(names)
    }
    pub(crate) fn recipes(&self) -> Result<Vec<String>> {
        let mut names = vec![];
        for raw in self.0.file_names_raw() {
            if !raw.starts_with(b"data/") || !raw.ends_with(b".json") {
                continue;
            }
            let name = std::str::from_utf8(raw).map_err(|_| "recipe path encoding")?;
            if name.split('/').nth(2).is_none_or(|s| s != "recipe") {
                continue;
            }
            if name.len() > 512 || names.len() >= 65536 {
                return Err("recipe key budget".into());
            }
            names.push(name.into());
        }
        Ok(names)
    }
    pub(crate) fn contains(&self, name: &str) -> bool {
        self.0.index_for_name_raw(name.as_bytes()).is_some()
    }
    pub(crate) fn candidates(&self, sizes: &BTreeSet<usize>) -> Result<Vec<(String, usize)>> {
        let mut names = vec![];
        if sizes.is_empty() {
            return Ok(names);
        }
        for i in 0..self.0.len() {
            let data = self.0.by_index_data(i).map_err(|e| e.to_string())?;
            let Ok(size) = usize::try_from(data.size()) else {
                continue;
            };
            if !sizes.contains(&size) || !data.is_file() {
                continue;
            }
            let name = std::str::from_utf8(data.name_raw()).map_err(|_| "archive path encoding")?;
            if !manifest::asset(name) {
                continue;
            }
            check(
                names.len() < MAX_CANDIDATES,
                "too many matching sizes, use an explicit plan",
            )?;
            names.push((name.to_owned(), size));
        }
        Ok(names)
    }
    /// Decompression is bounded independently of central-directory claims.
    /// The extra byte lets the reader reach EOF and enforce CRC validation.
    pub(crate) fn read(&mut self, name: &str, max: usize) -> Result<Vec<u8>> {
        // zip 9.9's by_name_raw also returns a *raw compressed* reader.
        // Resolve the exact name bytes, then request the decoded reader.
        let index = self
            .0
            .index_for_name_raw(name.as_bytes())
            .ok_or_else(|| format!("missing member {name}"))?;
        let file = self
            .0
            .by_index(index)
            .map_err(|e| format!("missing or unavailable member {name}: {e}"))?;
        check(
            file.name_raw() == name.as_bytes()
                && file.is_file()
                && !file.is_symlink()
                && !file.encrypted(),
            "entry type or name mismatch",
        )?;
        check(
            matches!(
                file.compression(),
                CompressionMethod::Stored | CompressionMethod::Deflated
            ),
            "unsupported ZIP compression",
        )?;
        let size = file.size();
        check(
            size > 0
                && size <= max as u64
                && file.compressed_size() > 0
                && size <= file.compressed_size().saturating_mul(512),
            "entry size or compression ratio limit",
        )?;
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(size as usize + 1)
            .map_err(|_| "entry allocation refused")?;
        file.take(size + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| format!("{name}: {e}"))?;
        if bytes.len() != size as usize {
            return Err(format!(
                "{name}: expected {size} uncompressed bytes, got {}",
                bytes.len()
            ));
        }
        Ok(bytes)
    }
}
