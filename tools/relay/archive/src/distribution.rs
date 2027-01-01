//! Loader for local mod packs. Class names are ZIP keys, never file paths.
//! The caller decides which API to expose. Only the sorted, shallow directory
//! selected at installation is searched. Never follow symlinks or reparse points.
use crate::{MAX_JAR_BYTES, Result, archive::Archive, check, files, sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
const JARS: usize = 768;
const BYTES: usize = 896 << 20;
const UNPACK: usize = 1024 << 20;
const CLASSES: usize = 200_000;
/// Archive path, first and second ingredient alternatives, and presence of load conditions.
pub type RecipeCandidate = (String, Vec<String>, Vec<String>, bool);
pub struct Distribution {
    jars: Vec<Archive>,
    owners: BTreeMap<String, Option<usize>>,
    // The dependency linker may read a co-packaged class only after all
    // providers agreed byte-for-byte. Registration still requires one owner.
    copies: BTreeMap<String, Vec<usize>>,
    shared: BTreeMap<String, Option<usize>>,
    mods: Vec<BTreeSet<String>>,
    pub rejected: usize,
    pub top: usize,
    pub unresolved_libraries: usize,
    candidates: BTreeSet<String>,
    remaining: usize,
}
fn guest(owner: &str) -> bool {
    !owner.is_empty()
        && owner.len() <= 512
        && ![
            "java/",
            "javax/",
            "jdk/",
            "sun/",
            "com/sun/",
            "net/minecraft/",
            "net/neoforged/",
            "net/minecraftforge/",
            "com/mojang/",
            "org/spongepowered/",
        ]
        .iter()
        .any(|s| owner.starts_with(s))
}
fn mod_ids(jar: &mut Archive) -> BTreeSet<String> {
    // Keep the scanner conservative: only explicit literal modIds in [[mods]]
    // sections qualify, not dependency ids or placeholders.
    let mut ids = BTreeSet::new();
    for file in ["META-INF/neoforge.mods.toml", "META-INF/mods.toml"] {
        if !jar.contains(file) {
            continue;
        }
        let Ok(raw) = jar.read(file, 1 << 20) else {
            continue;
        };
        let Ok(doc) = std::str::from_utf8(&raw) else {
            continue;
        };
        let mut section = false;
        for line in doc.lines() {
            let line = line.split('#').next().unwrap_or("").trim();
            if line.starts_with('[') {
                section = line == "[[mods]]"
            }
            if !section {
                continue;
            }
            if let Some((key, value)) = line.split_once('=')
                && key.trim() == "modId"
            {
                let id = value.trim().trim_matches(['"', '\'']);
                if !id.is_empty()
                    && id.len() <= 128
                    && id
                        .bytes()
                        .all(|v| v.is_ascii_lowercase() || v.is_ascii_digit() || v == b'_')
                {
                    ids.insert(id.to_owned());
                }
            }
        }
        break;
    }
    ids
}
fn has_entry_points(bytes: &[u8]) -> bool {
    // Do not pay for class-file parsing on every class in the pack.
    const TOKEN: &[u8] = b"Lnet/neoforged/fml/common/EventBusSubscriber;";
    bytes.split(|&v| v == b';').any(|v| {
        v.ends_with(&TOKEN[..TOKEN.len() - 1])
            || v.ends_with(b"Lnet/neoforged/bus/api/SubscribeEvent")
            || v.ends_with(b"Lnet/neoforged/bus/api/IEventBus")
            || v.ends_with(b"Lnet/neoforged/neoforge/registries/DeferredRegister")
            || v.ends_with(b"Lnet/neoforged/neoforge/registries/DeferredRegister$Items")
            || v.ends_with(b"Lnet/neoforged/neoforge/registries/DeferredRegister$Blocks")
            || v.ends_with(b"Lcom/tterrag/registrate/util/entry/BlockEntry")
            || v.ends_with(b"Lcom/tterrag/registrate/util/entry/ItemEntry")
    })
}
impl Distribution {
    pub fn open(root: &Path, cache: Option<&Path>) -> Result<Self> {
        check(root.is_absolute(), "relative mod root")?;
        let mut paths = Vec::new();
        // Support both a flat mods directory and a distribution/<id>/ layout.
        for (i, entry) in fs::read_dir(root).map_err(|e| e.to_string())?.enumerate() {
            check(i < 4096, "distribution directory entry limit")?;
            let e = entry.map_err(|e| e.to_string())?;
            let Ok(name) = e.file_name().into_string() else {
                continue;
            };
            if name.to_ascii_lowercase().ends_with(".jar") {
                paths.push((root.to_owned(), name))
            } else if name.len() <= 20
                && name.bytes().all(|v| v.is_ascii_digit())
                && let Ok(dir) = files::child_dir(root, &name)
            {
                for (i, file) in fs::read_dir(&dir).map_err(|e| e.to_string())?.enumerate() {
                    check(i < 256, "package directory entry limit")?;
                    let file = file.map_err(|e| e.to_string())?;
                    if let Ok(leaf) = file.file_name().into_string()
                        && leaf.to_ascii_lowercase().ends_with(".jar")
                    {
                        paths.push((dir.clone(), leaf))
                    }
                }
            }
            check(paths.len() <= JARS, "archive count limit")?;
        }
        paths.sort();
        let cache = cache.and_then(|path| {
            if !path.exists() {
                fs::create_dir(path).ok()?
            }
            files::child_dir(path.parent()?, path.file_name()?.to_str()?).ok()
        });
        let mut d = Self {
            jars: vec![],
            owners: BTreeMap::new(),
            copies: BTreeMap::new(),
            shared: BTreeMap::new(),
            mods: vec![],
            rejected: 0,
            top: 0,
            unresolved_libraries: 0,
            candidates: BTreeSet::new(),
            remaining: UNPACK,
        };
        let mut bytes = BYTES;
        let mut count = 0usize;
        let mut nested = crate::nested::Dependencies::default();
        for (dir, name) in paths {
            let Ok(data) = files::load_child(&dir, &name, MAX_JAR_BYTES, None) else {
                d.rejected += 1;
                continue;
            };
            bytes = bytes
                .checked_sub(data.len())
                .ok_or("distribution size limit")?;
            d.index(data, cache.as_deref(), &mut count, Some(&mut nested))?;
        }
        d.top = d.jars.len();
        let (libraries, declined) = nested.resolve(&mut d.jars, &mut bytes)?;
        d.unresolved_libraries += declined;
        for data in libraries {
            // A rejected library must not disable delivery of the base pack.
            if d.jars.len() >= JARS {
                d.unresolved_libraries += 1;
                continue;
            }
            d.index(data, cache.as_deref(), &mut count, None)?;
        }
        Ok(d)
    }
    fn index(
        &mut self,
        data: Vec<u8>,
        cache: Option<&Path>,
        count: &mut usize,
        nested: Option<&mut crate::nested::Dependencies>,
    ) -> Result<()> {
        let d = self;
        let key = format!("{}-events-v5.json", sha256(&data));
        let Ok(mut jar) = Archive::from_local(data) else {
            d.rejected += 1;
            return Ok(());
        };
        let idx = d.jars.len();
        if let Some(meta) = nested
            && meta.discover(idx, &mut jar).is_err()
        {
            d.unresolved_libraries += 1
        }
        let ids = mod_ids(&mut jar);
        let mut owners = BTreeSet::new();
        for owner in jar.classes().filter(|v| guest(v)) {
            *count += 1;
            check(*count <= CLASSES, "class index limit")?;
            if let Some(first) = d.owners.get(owner) {
                let sources = d
                    .copies
                    .entry(owner.to_string())
                    .or_insert_with(|| first.iter().copied().collect());
                sources.push(idx);
            }
            d.owners
                .entry(owner.to_string())
                .and_modify(|id| *id = None)
                .or_insert(Some(idx));
            owners.insert(owner.to_owned());
        }
        // Cache only *candidate names*. Never trust cached bytecode, class
        // identity, methods, descriptors, registration, or permissions.
        if !ids.is_empty() {
            let cached = cache
                .as_ref()
                .and_then(|p| files::load_child(p, &key, 512 << 10, None).ok())
                .and_then(|v| serde_json::from_slice::<Vec<String>>(&v).ok())
                .filter(|v| v.len() <= 2048 && v.iter().all(|x| owners.contains(x)));
            let list = if let Some(list) = cached {
                list
            } else {
                let mut list = Vec::new();
                for owner in &owners {
                    let Ok(raw) = jar.read(&format!("{owner}.class"), relay_vm::MAX_CLASS_BYTES)
                    else {
                        continue;
                    };
                    d.remaining = d
                        .remaining
                        .checked_sub(raw.len())
                        .ok_or("class scan budget")?;
                    if has_entry_points(&raw) {
                        list.push(owner.clone())
                    }
                }
                check(list.len() <= 2048, "subscriber count limit")?;
                if let Some(dir) = &cache
                    && let Ok(v) = serde_json::to_vec(&list)
                    && v.len() <= 512 << 10
                {
                    let _ = files::write_new(&dir.join(&key), &v);
                }
                list
            };
            d.candidates.extend(list);
            check(d.candidates.len() <= 8192, "event class limit")?;
        }
        d.jars.push(jar);
        d.mods.push(ids);
        Ok(())
    }
    /// Resolve service providers only from the selected local archive.
    pub fn service(&mut self, iface: &str) -> Option<String> {
        let id = self.owners.get(iface).copied().flatten()?;
        let path = format!("META-INF/services/{}", iface.replace('/', "."));
        if !self.jars[id].contains(&path) {
            return None;
        }
        let bytes = self.jars[id].read(&path, 8192).ok()?;
        let entry = std::str::from_utf8(&bytes)
            .ok()?
            .lines()
            .map(|s| s.split('#').next().unwrap_or("").trim())
            .find(|s| !s.is_empty())?;
        let name = entry.replace('.', "/");
        if self.owners.get(&name) == Some(&Some(id)) {
            Some(name)
        } else {
            None
        }
    }
    pub fn asset(&self, owner: &str, path: &str) -> bool {
        self.owners
            .get(owner)
            .copied()
            .flatten()
            .and_then(|i| self.jars.get(i))
            .is_some_and(|a| a.contains(path))
    }
    /// Snapshot candidate two-input recipes, including nested archives.
    /// No datapack order is inferred here. Keep every potential match and
    /// let the consumer reject unresolved conditions and duplicate identities.
    pub fn recipe_candidates(&mut self, ty: &str) -> Result<Vec<RecipeCandidate>> {
        check(!ty.is_empty(), "empty recipe type")?;
        fn leaves(v: &serde_json::Value, depth: usize, out: &mut Vec<String>) -> Result<()> {
            check(depth < 5 && out.len() < 64, "ingredient shape limit")?;
            if let Some(key) = v.get("item").and_then(|v| v.as_str()) {
                out.push(key.to_owned());
                return Ok(());
            }
            if let Some(key) = v.get("tag").and_then(|v| v.as_str()) {
                out.push(format!("#{key}"));
                return Ok(());
            }
            let seq = if v.get("type").and_then(|v| v.as_str()) == Some("neoforge:compound") {
                v.get("ingredients").and_then(|v| v.as_array())
            } else {
                v.as_array()
            };
            for child in seq.ok_or("unresolved ingredient predicate")? {
                leaves(child, depth + 1, out)?;
            }
            check(!out.is_empty(), "empty recipe ingredient")
        }
        let mut out = Vec::new();
        let mut remaining = 64usize << 20;
        let mut n = 0usize;
        for jar in &mut self.jars {
            for path in jar.recipes()? {
                n += 1;
                check(n <= 65536, "recipe count")?;
                let data = jar.read(&path, 1 << 20)?;
                remaining = remaining
                    .checked_sub(data.len())
                    .ok_or("recipe scan budget")?;
                if !data.windows(ty.len()).any(|x| x == ty.as_bytes()) && !data.contains(&b'\\') {
                    continue;
                }
                let value: serde_json::Value =
                    serde_json::from_slice(&data).map_err(|_| "recipe decode")?;
                if value.get("type").and_then(|v| v.as_str()) != Some(ty) {
                    continue;
                }
                let args = value
                    .get("ingredients")
                    .and_then(|v| v.as_array())
                    .ok_or("ingredients")?;
                check(args.len() == 2 && out.len() < 512, "recipe input count")?;
                let (mut a, mut b) = (Vec::new(), Vec::new());
                leaves(&args[0], 0, &mut a)?;
                leaves(&args[1], 0, &mut b)?;
                let conditional = value.get("neoforge:conditions").is_some()
                    || value.get("fabric:load_conditions").is_some();
                out.push((path, a, b, conditional))
            }
        }
        check(!out.is_empty(), "no recipe candidates")?;
        Ok(out)
    }
    pub fn installed_mod_ids(&self) -> impl Iterator<Item = &str> {
        self.mods
            .iter()
            .flat_map(|ids| ids.iter().map(String::as_str))
    }
    pub fn archives(&self) -> usize {
        self.jars.len()
    }
    pub fn candidates(&self) -> impl Iterator<Item = &str> {
        self.candidates
            .iter()
            .filter(|o| self.contains(o))
            .map(String::as_str)
    }
    pub fn contains(&self, owner: &str) -> bool {
        matches!(self.owners.get(owner), Some(Some(_)))
    }
    pub fn mods(&self, owner: &str) -> Option<&BTreeSet<String>> {
        let idx = (*self.owners.get(owner)?)?;
        self.mods.get(idx)
    }
    pub fn has_dependency(&self, owner: &str) -> bool {
        self.contains(owner) || self.copies.contains_key(owner)
    }
    pub fn read_dependency(&mut self, owner: &str) -> Result<Vec<u8>> {
        if self.contains(owner) {
            return self.read_class(owner);
        }
        let path = format!("{owner}.class");
        if let Some(chosen) = self.shared.get(owner).copied() {
            let i = chosen.ok_or("incompatible class providers")?;
            let data = self.jars[i].read(&path, relay_vm::MAX_CLASS_BYTES)?;
            self.remaining = self
                .remaining
                .checked_sub(data.len())
                .ok_or("dependency budget")?;
            return Ok(data);
        }
        let providers = self.copies.get(owner).ok_or("missing dependency")?;
        check(
            (2..=64).contains(&providers.len()),
            "number of duplicate providers",
        )?;
        let mut bytes = None;
        for &idx in providers {
            let next = self.jars[idx].read(&path, relay_vm::MAX_CLASS_BYTES)?;
            self.remaining = self
                .remaining
                .checked_sub(next.len())
                .ok_or("shared class budget")?;
            if let Some(ref prev) = bytes {
                if prev != &next {
                    self.shared.insert(owner.to_owned(), None);
                    return Err("incompatible class providers".into());
                }
            } else {
                bytes = Some(next);
            }
        }
        self.shared
            .insert(owner.to_owned(), providers.first().copied());
        bytes.ok_or("missing dependency".into())
    }
    pub fn read_class(&mut self, owner: &str) -> Result<Vec<u8>> {
        let idx = self
            .owners
            .get(owner)
            .copied()
            .flatten()
            .ok_or("absent or ambiguous class")?;
        let raw = self.jars[idx].read(&format!("{owner}.class"), relay_vm::MAX_CLASS_BYTES)?;
        self.remaining = self
            .remaining
            .checked_sub(raw.len())
            .ok_or("class read budget")?;
        Ok(raw)
    }
}
