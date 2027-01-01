//! Explicit, bounded selection of original classes and assets from verified
//! local JARs. No dependency resolution, classpath scanning or network I/O.
//!
//! The manifest is trusted configuration. Use load_pinned when the approved
//! digest is held separately. No class initializer or game code runs here.
#![forbid(unsafe_code)]
mod archive;
mod distribution;
mod nested;
pub use distribution::{Distribution, RecipeCandidate};
mod files;
mod import;
mod manifest;
mod snapshot;

pub use files::{read_config, write_new};
pub use import::{index, match_package, reindex};
pub use manifest::{Catalog, Entry, Jar, Kind, Manifest, Plan, Selection, Sidecar};
pub use snapshot::{Bundle, LiveBundle, load_pinned, load_verified};

use sha2::{Digest, Sha256};
pub type Result<T> = std::result::Result<T, String>;

pub const SCHEMA: u32 = 1;
pub const MAX_JAR_BYTES: usize = 128 * 1024 * 1024;
pub const MAX_JARS_BYTES: usize = 512 * 1024 * 1024;
pub const MAX_JARS: usize = 64;
pub const MAX_FILES: usize = 1024;
pub const MAX_PACKAGE_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_ASSET_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_JSON_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_SIDECAR_BYTES: usize = 256 * 1024;
const MAX_CANDIDATE_BYTES: usize = 128 * 1024 * 1024;
const MAX_CANDIDATES: usize = 8192;

pub fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn hash_text(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|c| matches!(c,b'0'..=b'9'|b'a'..=b'f'))
}
fn check(condition: bool, error: &str) -> Result<()> {
    if condition {
        Ok(())
    } else {
        Err(error.to_owned())
    }
}
fn checked_hash(bytes: &[u8], expected: &str, what: &str) -> Result<()> {
    if !hash_text(expected) || sha256(bytes) != expected {
        return Err(format!("invalid SHA-256 for {what}"));
    }
    Ok(())
}
fn json<'a, T: serde::Deserialize<'a>>(bytes: &'a [u8]) -> Result<T> {
    check(bytes.len() <= MAX_JSON_BYTES, "JSON byte limit")?;
    serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes))
        .map_err(|e| format!("JSON: {e}"))
}
fn encode<T: serde::Serialize>(data: &T) -> Result<Vec<u8>> {
    let mut bytes = serde_json::to_vec_pretty(data).map_err(|e| e.to_string())?;
    bytes.push(b'\n');
    check(bytes.len() <= MAX_JSON_BYTES, "generated JSON byte limit")?;
    Ok(bytes)
}
