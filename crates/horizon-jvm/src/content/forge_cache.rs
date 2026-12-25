//! Opt-in reuse of the expensive per-jar conversion within a single game folder.
//! Forge starts and exports the live registries and recipes on every launch.
//! A missing component, changed exporter result or incomplete carry is a miss.
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};

const MARK: &str = "forge-carry.sha256";

fn file(hash: &mut Sha256, path: &Path) -> std::io::Result<()> {
    let mut input = fs::File::open(path)?;
    hash.update(input.metadata()?.len().to_le_bytes());
    std::io::copy(&mut input, hash)?;
    Ok(())
}

pub(super) fn digest(
    jars: &[PathBuf],
    base: &Path,
    work: &Path,
    loaded: &[String],
) -> std::io::Result<String> {
    let mut hash = Sha256::new();
    hash.update(super::FORMAT.to_le_bytes());
    let mut sorted = loaded.to_vec();
    sorted.sort();
    hash.update(serde_json::to_vec(&sorted)?);
    for path in [
        base.join("facts.json"),
        base.join("items.json"),
        work.join("oracle/facts.json"),
    ] {
        file(&mut hash, &path)?;
    }
    for jar in jars {
        let name = jar.file_name().unwrap_or_default().as_encoded_bytes();
        hash.update((name.len() as u64).to_le_bytes());
        hash.update(name);
        file(&mut hash, jar)?;
    }
    Ok(format!("{:x}", hash.finalize()))
}

fn session(path: &Path) -> bool {
    path.file_name()
        .and_then(|s| s.to_str())
        .and_then(|s| s.strip_prefix("forge1201-"))
        .and_then(|s| s.split_once('-'))
        .is_some_and(|(pid, time)| pid.parse::<u32>().is_ok() && time.parse::<u128>().is_ok())
}

pub(super) fn previous(cache: &Path, digest: &str, count: usize) -> Option<Vec<PathBuf>> {
    let current = cache.parent()?;
    if !session(current) || cache.file_name()? != "content" || count == 0 {
        return None;
    }
    // Only sibling sessions, never a path taken from a cache file.
    for entry in fs::read_dir(current.parent()?).ok()?.flatten() {
        let path = entry.path();
        if path == current || !session(&path) || !entry.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let work = path.join("content/work");
        if fs::read_to_string(work.join(MARK)).is_ok_and(|s| s == digest) {
            let folders = super::carried(&work);
            if folders.len() == count {
                return Some(folders);
            }
        }
    }
    None
}

pub(super) fn record(work: &Path, digest: &str) {
    // The marker is written only once, after a complete conversion.
    let _ = fs::write(work.join(MARK), digest);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_complete_matching_sibling_is_reusable() {
        let tmp = std::env::temp_dir().join(format!(
            "horizon-reuse-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let first = tmp.join("forge1201-7-8/content");
        let work = first.join("work");
        let later = tmp.join("forge1201-9-10/content");
        let folder = work.join("mods/example/carry");
        fs::create_dir_all(&folder).unwrap();
        fs::create_dir_all(work.join("oracle")).unwrap();
        let jar = tmp.join("one.jar");
        let facts = work.join("oracle/facts.json");
        for path in [
            &jar,
            &facts,
            &tmp.join("facts.json"),
            &tmp.join("items.json"),
        ] {
            fs::write(path, "a").unwrap();
        }
        let key = || digest(std::slice::from_ref(&jar), &tmp, &work, &[]).unwrap();
        let a = key();
        assert!(previous(&later, &a, 1).is_none());
        record(&work, &a);
        assert!(previous(&later, &a, 1).is_none());
        fs::write(folder.join("horizon-mod.toml"), "").unwrap();
        assert_eq!(previous(&later, &a, 1), Some(vec![folder]));
        assert!(previous(&first, &a, 1).is_none());
        assert!(previous(&later, &a, 2).is_none());
        fs::write(&jar, "b").unwrap();
        assert!(previous(&later, &key(), 1).is_none());
        fs::write(&jar, "a").unwrap();
        fs::write(&facts, "b").unwrap();
        assert!(previous(&later, &key(), 1).is_none());
        fs::remove_dir_all(&tmp).unwrap();
    }
}
