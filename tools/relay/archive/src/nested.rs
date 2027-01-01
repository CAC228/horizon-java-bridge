//! Bounded transitive NeoForge JarJar dependency selection. Never follow a filename
//! outside the containing ZIP. Parent declarations participate in the same
//! version intersection; loading the first copy on disk is not deterministic.
use crate::{MAX_JAR_BYTES, Result, archive::Archive, check, manifest, sha256};
use serde::Deserialize;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Deserialize)]
struct Descriptor {
    jars: Vec<Declaration>,
}
#[derive(Deserialize)]
struct Coordinate {
    group: String,
    artifact: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Version {
    range: String,
    artifact_version: String,
}
#[derive(Deserialize)]
struct Declaration {
    identifier: Coordinate,
    version: Version,
    path: String,
}
#[derive(Clone)]
struct Candidate {
    jar: usize,
    version: String,
    range: String,
    path: String,
}

fn split(s: &str) -> Option<(Vec<u64>, &str)> {
    let end = s
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(s.len());
    let mut nums = s[..end]
        .trim_end_matches('.')
        .split('.')
        .map(|x| x.parse::<u64>().ok())
        .collect::<Option<Vec<_>>>()?;
    if nums.len() > 12 {
        return None;
    }
    while nums.len() > 1 && nums.last() == Some(&0) {
        nums.pop();
    }
    Some((nums, &s[end..]))
}
// Only order comparable releases. In particular do not guess the ordering
// of competing SNAPSHOT, beta or vendor-specific qualifiers.
fn compare(a: &str, b: &str) -> Option<Ordering> {
    if a == b {
        return Some(Ordering::Equal);
    }
    let (a, sa) = split(a)?;
    let (b, sb) = split(b)?;
    if a == b && sa != sb {
        return None;
    }
    Some(a.cmp(&b))
}
fn admits(range: &str, version: &str) -> bool {
    let r = range.trim();
    if r.len() < 3 || !r.starts_with(['[', '(']) || !r.ends_with([']', ')']) {
        return false;
    }
    let inner = &r[1..r.len() - 1];
    let Some((lo, hi)) = inner.split_once(',') else {
        return r.starts_with('[')
            && r.ends_with(']')
            && compare(version, inner.trim()) == Some(Ordering::Equal);
    };
    let (lo, hi) = (lo.trim(), hi.trim());
    if hi.contains(',') || lo.is_empty() && hi.is_empty() {
        return false;
    }
    let min = lo.is_empty()
        || match compare(version, lo) {
            Some(Ordering::Greater) => true,
            Some(Ordering::Equal) => r.starts_with('['),
            _ => false,
        };
    let max = hi.is_empty()
        || match compare(version, hi) {
            Some(Ordering::Less) => true,
            Some(Ordering::Equal) => r.ends_with(']'),
            _ => false,
        };
    min && max
}
fn select(choices: &[Candidate]) -> Option<&str> {
    let mut best: Option<&str> = None;
    for c in choices {
        if !choices.iter().all(|other| admits(&other.range, &c.version)) {
            continue;
        }
        if let Some(old) = best {
            match compare(&c.version, old)? {
                Ordering::Less => continue,
                Ordering::Equal if old != c.version => return None,
                _ => {}
            }
        }
        best = Some(&c.version);
    }
    best
}
const META: &str = "META-INF/jarjar/metadata.json";
#[derive(Clone, Default)]
pub(super) struct Dependencies {
    choices: BTreeMap<(String, String), Vec<Candidate>>,
    count: usize,
}
impl Dependencies {
    pub fn discover(&mut self, idx: usize, jar: &mut Archive) -> Result<()> {
        if !jar.contains(META) {
            return Ok(());
        }
        let doc: Descriptor = crate::json(&jar.read(META, 512 << 10)?)?;
        check(
            doc.jars.len() <= 256 && self.count + doc.jars.len() <= 2048,
            "JarJar declaration limit",
        )?;
        let mut paths = BTreeSet::new();
        for row in &doc.jars {
            manifest::internal_path(&row.path)?;
            check(
                (row.path.starts_with("META-INF/jarjar/")
                    || row.path.starts_with("META-INF/jars/"))
                    && row.path.ends_with(".jar")
                    && jar.contains(&row.path)
                    && paths.insert(&row.path),
                "invalid embedded library",
            )?;
            // Some packagers emit the empty Maven group for a local file.
            // Keep it separate from named groups, still resolving by artifact
            // and exact version, and rejecting different bytes for the same key.
            let group = &row.identifier.group;
            check(
                group.len() <= 256 && !group.chars().any(|c| c.is_control()),
                "invalid JarJar group",
            )?;
            for key in [
                &row.identifier.artifact,
                &row.version.range,
                &row.version.artifact_version,
            ] {
                check(
                    !key.is_empty() && key.len() <= 256 && !key.chars().any(|c| c.is_control()),
                    "invalid JarJar coordinate",
                )?;
            }
        }
        self.count += doc.jars.len();
        for row in doc.jars {
            self.choices
                .entry((row.identifier.group, row.identifier.artifact))
                .or_default()
                .push(Candidate {
                    jar: idx,
                    version: row.version.artifact_version,
                    range: row.version.range,
                    path: row.path,
                });
        }
        Ok(())
    }
    pub fn resolve(self, jars: &mut [Archive], bytes: &mut usize) -> Result<(Vec<Vec<u8>>, usize)> {
        let mut layer = Vec::<Archive>::new();
        let mut last = Vec::<String>::new();
        let mut history = BTreeSet::new();
        let mut remaining_reads = 768usize << 20;
        let mut compare_budget = 128usize << 20;
        // Rebuild every choice from the initial declarations plus the *selected*
        // parents. A superseded version cannot keep its own dependency alive.
        for round in 0..=8 {
            let mut candidates = self.clone();
            let mut declined = 0;
            for (idx, child) in layer.iter_mut().enumerate() {
                if candidates.discover(jars.len() + idx, child).is_err() {
                    declined += 1
                }
            }
            let mut available = *bytes;
            let mut accepted = Vec::new();
            let mut unique = BTreeSet::<String>::new();
            let mut keys = vec![];
            let mut merged = 0;
            for ((group, artifact), choices) in &candidates.choices {
                let Some(chosen) = select(choices) else {
                    eprintln!("Relay19 JarJar: incompatible version ranges {group}:{artifact}");
                    declined += 1;
                    continue;
                };
                let mut first: Option<Vec<u8>> = None;
                let mut ambiguous = false;
                for x in choices.iter().filter(|x| x.version == chosen) {
                    let jar = if x.jar < jars.len() {
                        &mut jars[x.jar]
                    } else {
                        layer
                            .get_mut(x.jar - jars.len())
                            .ok_or("JarJar parent index")?
                    };
                    let Ok(raw) = jar.read(&x.path, MAX_JAR_BYTES.min(remaining_reads)) else {
                        ambiguous = true;
                        break;
                    };
                    remaining_reads = remaining_reads
                        .checked_sub(raw.len())
                        .ok_or("JarJar read budget")?;
                    if let Some(old) = first.as_ref() {
                        if old != &raw {
                            match equivalent(old, &raw, &mut compare_budget) {
                                Ok(true) => {
                                    first = Some(raw);
                                    merged += 1;
                                }
                                Ok(false) => {
                                    merged += 1;
                                }
                                Err(_) => {
                                    ambiguous = true;
                                    break;
                                }
                            }
                        }
                    } else {
                        first = Some(raw);
                    }
                }
                if ambiguous {
                    eprintln!(
                        "Relay19 JarJar: conflicting or unreadable {group}:{artifact}:{chosen}"
                    );
                    declined += 1;
                    continue;
                }
                let Some(raw) = first else {
                    declined += 1;
                    continue;
                };
                let hash = sha256(&raw);
                if !unique.insert(hash.clone()) {
                    continue;
                }
                if raw.len() > available || accepted.len() >= 512 {
                    declined += 1;
                    continue;
                }
                available -= raw.len();
                keys.push(hash);
                accepted.push(raw);
            }
            if keys == last {
                *bytes = available;
                eprintln!(
                    "Relay19 JarJar: passes={} declarations={} selected={} equivalent={} unresolved={}",
                    round + 1,
                    candidates.count,
                    accepted.len(),
                    merged,
                    declined
                );
                return Ok((accepted, declined));
            }
            check(
                history.insert(keys.clone()),
                "unstable JarJar version graph",
            )?;
            layer.clear();
            for bytes in &accepted {
                if let Ok(archive) = Archive::from_local(bytes.clone())
                    && archive.contains(META)
                {
                    layer.push(archive);
                }
            }
            if layer.is_empty() && round == 0 {
                *bytes = available;
                return Ok((accepted, declined));
            }
            last = keys;
        }
        Err("JarJar depth budget".into())
    }
}
/// A repack may change timestamps and the Loom nesting marker. Compare every
/// other member, including services, resources, manifests, code and metadata.
/// Only a tighter, unbounded NeoForge minimum is a compatible TOML change.
fn equivalent(a: &[u8], b: &[u8], budget: &mut usize) -> Result<bool> {
    let mut left = Archive::from_local(a.to_vec())?;
    let mut right = Archive::from_local(b.to_vec())?;
    let files = left.payload_names()?;
    check(
        files == right.payload_names()?,
        "different JarJar inventories",
    )?;
    let mut prefer = None;
    for file in files {
        let x = left.read(&file, (*budget).min(16 << 20))?;
        *budget = budget.checked_sub(x.len()).ok_or("comparison budget")?;
        let y = right.read(&file, (*budget).min(16 << 20))?;
        *budget = budget.checked_sub(y.len()).ok_or("comparison budget")?;
        if x == y {
            continue;
        }
        check(
            file == "META-INF/neoforge.mods.toml",
            "different library payload",
        )?;
        prefer = Some(stricter(&x, &y).ok_or("incompatible library requirements")?);
    }
    Ok(prefer.unwrap_or_else(|| b < a))
}
fn stricter(a: &[u8], b: &[u8]) -> Option<bool> {
    let left = std::str::from_utf8(a).ok()?.lines().collect::<Vec<_>>();
    let right = std::str::from_utf8(b).ok()?.lines().collect::<Vec<_>>();
    if left.len() != right.len() {
        return None;
    }
    fn minimum(s: &str) -> Option<&str> {
        let value = s
            .trim()
            .strip_prefix("versionRange")?
            .trim()
            .strip_prefix('=')?
            .trim()
            .strip_prefix("\"[")?
            .strip_suffix(",)\"")?;
        if !value.chars().all(|c| c.is_ascii_digit() || c == '.') || value.ends_with('.') {
            return None;
        }
        Some(value)
    }
    let (mut in_deps, mut loader, mut required, mut choice) = (false, false, false, None);
    for (x, y) in left.iter().zip(right.iter()) {
        if x != y {
            if !in_deps || !loader || !required || choice.is_some() {
                return None;
            }
            choice = Some(compare(minimum(x)?, minimum(y)?)? == Ordering::Less);
            continue;
        }
        let line = x.trim();
        if line.starts_with('[') {
            in_deps = line.starts_with("[[dependencies.") && line.ends_with("]]");
            loader = false;
            required = false;
        } else if let Some((key, value)) = line.split_once('=') {
            match key.trim() {
                "modId" => loader = value.trim() == "\"neoforge\"",
                "type" => required = value.trim() == "\"required\"",
                _ => {}
            }
        }
    }
    choice
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ranges() {
        assert!(admits("[1.0,2)", "1.10.3"));
        assert!(!admits("[1.0,2)", "2.0.0"));
        assert!(!admits("(1,2)", "1.0"));
        assert!(admits("[1.0-beta]", "1.0-beta"));
        assert!(!admits("[1.0-beta,)", "1.0-alpha"));
        assert!(!admits("[1,2),[3,4)", "3.4"));
    }
}
