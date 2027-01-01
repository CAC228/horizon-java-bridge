use crate::archive::Archive;
use crate::*;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::{Arc, RwLock};

/// Read-only snapshot. Returned slices borrow only verified bytes, never the
/// source JAR or a partially written cache. Internal names and target aliases
/// are separate namespaces.
pub struct Bundle {
    digest: String,
    files: BTreeMap<String, Arc<[u8]>>,
    classes: BTreeMap<String, Arc<[u8]>>,
    vm: relay_vm::Vm,
}
impl Bundle {
    pub fn file(&self, target: &str) -> Option<&[u8]> {
        self.files.get(target).map(AsRef::as_ref)
    }
    pub fn class(&self, owner: &str) -> Option<&[u8]> {
        self.classes.get(owner).map(AsRef::as_ref)
    }
    pub fn files(&self) -> impl Iterator<Item = (&str, &[u8])> {
        self.files
            .iter()
            .map(|(name, data)| (name.as_str(), data.as_ref()))
    }
    pub fn digest(&self) -> &str {
        &self.digest
    }
    pub fn vm(&self) -> &relay_vm::Vm {
        &self.vm
    }
    pub fn into_vm(self) -> relay_vm::Vm {
        self.vm
    }
    /// Require exact equality with a flat local package, including sidecars.
    pub fn check_package(&self, root: &Path) -> Result<()> {
        let mut names = BTreeSet::new();
        for f in root.read_dir().map_err(|e| e.to_string())? {
            let target = f
                .map_err(|e| e.to_string())?
                .file_name()
                .into_string()
                .map_err(|_| "package file name")?;
            let wanted = self
                .file(&target)
                .ok_or_else(|| format!("unexpected package file {target}"))?;
            let disk = files::load_child(root, &target, wanted.len(), Some(wanted.len()))?;
            if disk != wanted {
                return Err(format!("imported bytes differ for {target}"));
            }
            check(names.insert(target), "duplicate package file")?;
        }
        check(names.len() == self.files.len(), "missing imported files")
    }
    /// Exclusively creates a fresh directory, then exclusively creates each
    /// output file. On an I/O failure an incomplete directory may remain.
    /// No pre-existing user directory is ever replaced, merged, or deleted.
    pub fn unpack_new(&self, destination: &Path) -> Result<()> {
        let out = files::output_directory(destination)?;
        for (alias, bytes) in self.files() {
            write_new(&out.join(alias), bytes)?
        }
        self.check_package(&out)
    }
}

/// Load only the files specified by an already trusted lock. Independently
/// verify each archive, each member digest, and the declared class name.
pub fn load_verified(distribution: &Path, manifest: &Manifest) -> Result<Bundle> {
    let digest = manifest.digest()?;
    let mut vm = relay_vm::Vm::new();
    let mut files = BTreeMap::new();
    let mut classes = BTreeMap::new();
    for jar in &manifest.jars {
        let mut archive = Archive::open(distribution, jar)?;
        let mut seen = BTreeMap::<String, Arc<[u8]>>::new();
        for item in manifest.files.iter().filter(|x| x.source.id == jar.id) {
            let path = item.source.source_name();
            let bytes = if let Some(source) = seen.get(&path) {
                Arc::clone(source)
            } else {
                let data = archive.read(&path, item.bytes)?;
                check(data.len() == item.bytes, "unexpected member length")?;
                checked_hash(&data, &item.sha256, &path)?;
                let bytes: Arc<[u8]> = Arc::from(data);
                if item.source.kind == Kind::Class {
                    let owner = vm.load(&bytes)?;
                    check(
                        owner == item.source.path,
                        "class file declares a different binary name",
                    )?;
                    classes.insert(owner, Arc::clone(&bytes));
                }
                seen.insert(path, Arc::clone(&bytes));
                bytes
            };
            files.insert(item.source.target.clone(), bytes);
        }
    }
    for sidecar in &manifest.metadata {
        files.insert(sidecar.target.clone(), Arc::from(sidecar.text.as_bytes()));
    }
    Ok(Bundle {
        digest,
        files,
        classes,
        vm,
    })
}
/// Verify the exact JSON file digest against a separately approved pin.
pub fn load_pinned(
    distribution: &Path,
    raw_manifest: &[u8],
    expected_sha256: &str,
) -> Result<Bundle> {
    check(raw_manifest.len() <= MAX_JSON_BYTES, "manifest size limit")?;
    checked_hash(raw_manifest, expected_sha256, "manifest")?;
    load_verified(distribution, &Manifest::parse(raw_manifest)?)
}

/// Opt-in hot reload. The application decides when to reload and which
/// manifest hashes are approved. Readers can retain the previous Arc
/// throughout a transaction. No locks are held during I/O or VM loading.
pub struct LiveBundle(RwLock<Arc<Bundle>>);
impl LiveBundle {
    pub fn new(bundle: Bundle) -> Self {
        Self(RwLock::new(Arc::new(bundle)))
    }
    pub fn snapshot(&self) -> Result<Arc<Bundle>> {
        Ok(Arc::clone(
            &*self.0.read().map_err(|_| "archive read lock unavailable")?,
        ))
    }
    /// Return true only if a verified, different snapshot was published.
    pub fn reload(&self, distribution: &Path, raw: &[u8], pin: &str) -> Result<bool> {
        self.reload_checked(distribution, raw, pin, |_| Ok(()))
    }
    /// Apply any extra game-specific checks before publication, such as a
    /// screen/registry schema check. A rejected candidate changes nothing.
    pub fn reload_checked(
        &self,
        distribution: &Path,
        raw: &[u8],
        pin: &str,
        validate: impl FnOnce(&Bundle) -> Result<()>,
    ) -> Result<bool> {
        let prior = self.snapshot()?;
        let candidate = Arc::new(load_pinned(distribution, raw, pin)?);
        validate(&candidate)?;
        let mut state = self
            .0
            .write()
            .map_err(|_| "archive write lock unavailable")?;
        if !Arc::ptr_eq(&prior, &*state) {
            return Err("another import already committed".into());
        }
        if state.digest == candidate.digest {
            return Ok(false);
        }
        *state = candidate;
        Ok(true)
    }
}
