//! Offline creation of explicit, reproducible locks. Only caller-selected
//! archive IDs are considered. No mod dependencies are discovered or loaded.
use crate::archive::Archive;
use crate::*;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

fn sidecars(dir: Option<&Path>, aliases: &[String]) -> Result<Vec<Sidecar>> {
    let mut total = 0;
    let mut data = vec![];
    for name in aliases {
        let raw = files::load_child(
            dir.ok_or("local metadata requires a package")?,
            name,
            MAX_SIDECAR_BYTES,
            None,
        )?;
        total += raw.len();
        check(total <= MAX_JSON_BYTES / 2, "combined metadata limit")?;
        let sidecar = Sidecar {
            target: name.clone(),
            sha256: sha256(&raw),
            text: String::from_utf8(raw).map_err(|_| "metadata not UTF-8")?,
        };
        sidecar.validate()?;
        data.push(sidecar);
    }
    data.sort_by(|a, b| a.target.cmp(&b.target));
    Ok(data)
}
fn finish(jars: Vec<Jar>, mut entries: Vec<Entry>, metadata: Vec<Sidecar>) -> Result<Manifest> {
    entries.sort_by(|a, b| a.source.target.cmp(&b.source.target));
    let manifest = Manifest {
        schema: SCHEMA,
        jars,
        files: entries,
        metadata,
    };
    manifest.validate()?;
    Ok(manifest)
}

/// Build a lock for a known, exact list of class names and resource paths.
/// When a local package is supplied, all requested target bytes must match.
pub fn index(
    root: &Path,
    catalog: &Catalog,
    plan: &Plan,
    package: Option<&Path>,
) -> Result<Manifest> {
    plan.validate()?;
    let metadata = sidecars(package, &plan.metadata)?;
    select(root, catalog, plan, metadata, package)
}

/// Keep the same explicit paths, aliases and local metadata, but recompute
/// the pins for caller-approved replacement IDs. Other catalog records must
/// still be identical. No extra classes are discovered as a side effect.
pub fn reindex(
    root: &Path,
    catalog: &Catalog,
    previous: &Manifest,
    replacements: &[(u64, u64)],
) -> Result<Manifest> {
    previous.validate()?;
    check(
        !replacements.is_empty() && replacements.len() <= MAX_JARS,
        "replacement count limit",
    )?;
    let mut ids = BTreeMap::new();
    for &(old, new) in replacements {
        check(
            previous.jars.iter().any(|j| j.id == old),
            "old archive not in manifest",
        )?;
        check(ids.insert(old, new).is_none(), "repeated old archive ID")?;
        catalog.jar(new)?;
    }
    let mut used = BTreeSet::new();
    for source in &previous.jars {
        let id = match ids.get(&source.id) {
            Some(&to) => to,
            None => {
                check(
                    catalog.jar(source.id)? == source,
                    "unselected old archive has changed",
                )?;
                source.id
            }
        };
        check(used.insert(id), "replacement IDs would merge archives")?;
    }
    let mut plan = previous.plan();
    for file in &mut plan.files {
        if let Some(&next) = ids.get(&file.id) {
            file.id = next;
        }
    }
    plan.validate()?;
    select(root, catalog, &plan, previous.metadata.clone(), None)
}

fn select(
    root: &Path,
    catalog: &Catalog,
    plan: &Plan,
    metadata: Vec<Sidecar>,
    package: Option<&Path>,
) -> Result<Manifest> {
    let jars = catalog.sources(&plan.files.iter().map(|s| s.id).collect())?;
    let mut vm = relay_vm::Vm::new();
    let mut entries = Vec::new();
    let mut total = 0;
    for jar in &jars {
        let mut archive = Archive::open(root, jar)?;
        for source in plan.files.iter().filter(|s| s.id == jar.id) {
            let path = source.source_name();
            let raw = archive.read(&path, source.kind.max_bytes())?;
            total += raw.len();
            check(total <= MAX_PACKAGE_BYTES, "combined output size limit")?;
            if source.kind == Kind::Class && vm.class(&source.path).is_none() {
                check(
                    vm.load(&raw)? == source.path,
                    "class file declares a different binary name",
                )?;
            }
            if let Some(dir) = package {
                let old = files::load_child(
                    dir,
                    &source.target,
                    source.kind.max_bytes(),
                    Some(raw.len()),
                )?;
                check(old == raw, "local package differs from archive bytes")?;
            }
            entries.push(Entry {
                source: source.clone(),
                bytes: raw.len(),
                sha256: sha256(&raw),
            });
        }
    }
    finish(jars, entries, metadata)
}

struct Local {
    name: String,
    digest: String,
    size: usize,
    class: Option<String>,
    hit: Option<(u64, String)>,
}
impl Local {
    fn record(&mut self, jar: u64, path: String) -> Result<()> {
        if self.hit.is_some() {
            return Err(format!(
                "ambiguous source for {}, provide an explicit plan",
                self.name
            ));
        }
        self.hit = Some((jar, path));
        Ok(())
    }
    fn entry(self) -> Result<Entry> {
        let (id, path) = self
            .hit
            .ok_or_else(|| format!("no matching approved source for {}", self.name))?;
        let kind = if self.class.is_some() {
            Kind::Class
        } else {
            Kind::Resource
        };
        let source = Selection {
            id,
            kind,
            path,
            target: self.name,
        };
        Ok(Entry {
            source,
            sha256: self.digest,
            bytes: self.size,
        })
    }
}
/// Import one explicitly selected, flat local package. Every input file must
/// match an original archive member or be declared as a local JSON sidecar.
/// Repeated destinations for a single class are allowed. Multiple matching
/// sources are never resolved by arbitrary archive order.
pub fn match_package(
    root: &Path,
    catalog: &Catalog,
    ids: &[u64],
    package: &Path,
    metadata: &[String],
) -> Result<Manifest> {
    check(
        !ids.is_empty() && ids.len() <= MAX_JARS && metadata.len() <= MAX_FILES,
        "import request limit",
    )?;
    let source_ids: BTreeSet<_> = ids.iter().copied().collect();
    check(ids.len() == source_ids.len(), "repeated source ID")?;
    let jars = catalog.sources(&source_ids)?;
    let mut skip = BTreeSet::new();
    for file in metadata {
        files::target(file)?;
        check(
            file.ends_with(".json") && skip.insert(file.clone()),
            "bad or duplicate metadata name",
        )?;
    }
    let metadata = sidecars(Some(package), metadata)?;
    let mut local = vec![];
    let mut names = BTreeSet::new();
    let mut sizes = BTreeSet::new();
    let mut total = 0;
    let mut vm = relay_vm::Vm::new();
    let mut owners = BTreeMap::new();
    for f in package.read_dir().map_err(|e| e.to_string())? {
        check(names.len() < MAX_FILES, "import file count limit")?;
        let name = f
            .map_err(|e| e.to_string())?
            .file_name()
            .into_string()
            .map_err(|_| "invalid package file name")?;
        files::target(&name)?;
        check(
            names.insert(name.to_ascii_lowercase()),
            "duplicate package file name",
        )?;
        if skip.remove(&name) {
            continue;
        }
        let is_class = name.ends_with(".class");
        if !is_class {
            check(
                manifest::asset(&format!("assets/{name}")),
                "unsupported input file or missing metadata selection",
            )?
        }
        let max = if is_class {
            relay_vm::MAX_CLASS_BYTES
        } else {
            MAX_ASSET_BYTES
        };
        let bytes = files::load_child(package, &name, max, None)?;
        total += bytes.len();
        check(total <= MAX_PACKAGE_BYTES, "package size limit")?;
        let digest = sha256(&bytes);
        let class = if is_class {
            let owner = relay_vm::Class::parse(&bytes)?.name().to_owned();
            if let Some(existing) = owners.insert(owner.clone(), digest.clone()) {
                check(existing == digest, "class aliases have different bytes")?;
            } else {
                vm.load(&bytes)?;
            }
            Some(owner)
        } else {
            sizes.insert(bytes.len());
            None
        };
        local.push(Local {
            name,
            digest,
            size: bytes.len(),
            class,
            hit: None,
        });
    }
    check(
        !local.is_empty() && skip.is_empty(),
        "no archive files or unmatched metadata",
    )?;
    let mut attempts = 0;
    let mut scanned = 0;
    for jar in &jars {
        let mut archive = Archive::open(root, jar)?;
        for item in &mut local {
            let Some(name) = &item.class else { continue };
            let path = format!("{name}.class");
            if !archive.contains(&path) {
                continue;
            }
            attempts += 1;
            check(attempts <= MAX_CANDIDATES, "too many class candidates")?;
            let bytes = archive.read(&path, relay_vm::MAX_CLASS_BYTES)?;
            scanned += bytes.len();
            check(scanned <= MAX_CANDIDATE_BYTES, "candidate bytes limit")?;
            if bytes.len() == item.size && sha256(&bytes) == item.digest {
                item.record(jar.id, name.clone())?
            }
        }
        for (path, len) in archive.candidates(&sizes)? {
            attempts += 1;
            scanned += len;
            check(
                attempts <= MAX_CANDIDATES && scanned <= MAX_CANDIDATE_BYTES,
                "too many asset candidates, use an explicit plan",
            )?;
            let digest = sha256(&archive.read(&path, MAX_ASSET_BYTES)?);
            for item in &mut local {
                if item.class.is_none()
                    && item.size == len
                    && item.digest == digest
                    && item.name.rsplit_once('.').map(|x| x.1) == path.rsplit_once('.').map(|x| x.1)
                {
                    item.record(jar.id, path.clone())?
                }
            }
        }
    }
    let entries = local.into_iter().map(Local::entry).collect::<Result<_>>()?;
    finish(jars, entries, metadata)
}
