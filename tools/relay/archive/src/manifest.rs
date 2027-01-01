use crate::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Jar {
    pub id: u64,
    pub file_name: String,
    pub file_length: usize,
    pub sha256: String,
}
impl Jar {
    fn validate(&self) -> Result<()> {
        files::component(&self.file_name)?;
        check(
            self.file_name.to_ascii_lowercase().ends_with(".jar"),
            "catalog names must end in .jar",
        )?;
        check(
            self.id > 0 && (22..=MAX_JAR_BYTES).contains(&self.file_length),
            "jar ID or length",
        )?;
        check(hash_text(&self.sha256), "malformed jar SHA-256")
    }
}

/// Local files.json index. Only records for Minecraft mod archives can be used.
pub struct Catalog(BTreeMap<u64, Jar>);
impl Catalog {
    pub fn parse(raw: &[u8]) -> Result<Self> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Record {
            id: u64,
            kind: String,
            file_name: String,
            file_length: usize,
            sha256: String,
        }
        let records: Vec<Record> = json(raw)?;
        check(records.len() <= 16384, "catalog record limit")?;
        let mut jars = BTreeMap::new();
        for r in records {
            if r.kind != "mc-mods" {
                continue;
            }
            let jar = Jar {
                id: r.id,
                file_name: r.file_name,
                file_length: r.file_length,
                sha256: r.sha256,
            };
            check(
                jars.insert(r.id, jar).is_none(),
                "duplicate mod ID in catalog",
            )?;
        }
        Ok(Self(jars))
    }
    pub fn jar(&self, id: u64) -> Result<&Jar> {
        let jar = self
            .0
            .get(&id)
            .ok_or_else(|| format!("unknown mod archive {id}"))?;
        jar.validate()?;
        Ok(jar)
    }
    pub(crate) fn sources(&self, ids: &BTreeSet<u64>) -> Result<Vec<Jar>> {
        let out: Vec<_> = ids
            .iter()
            .map(|&id| self.jar(id).cloned())
            .collect::<Result<_>>()?;
        check_sources(&out)?;
        Ok(out)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Class,
    Resource,
}
impl Kind {
    pub(crate) fn max_bytes(self) -> usize {
        match self {
            Self::Class => relay_vm::MAX_CLASS_BYTES,
            Self::Resource => MAX_ASSET_BYTES,
        }
    }
}
/// Classes use their internal binary name without .class. Resources use the
/// complete archive-relative name. Targets are flat, explicit file aliases.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Selection {
    pub id: u64,
    pub kind: Kind,
    pub path: String,
    pub target: String,
}
pub(crate) fn internal_path(s: &str) -> Result<()> {
    check(
        !s.is_empty() && s.len() <= 1024 && s.split('/').count() <= 96,
        "archive name limit",
    )?;
    for p in s.split('/') {
        check(
            !matches!(p, "" | "." | "..")
                && !p.chars().any(|c| c.is_control() || matches!(c, '\\' | ':')),
            "unsafe archive path",
        )?;
    }
    Ok(())
}
pub(crate) fn asset(s: &str) -> bool {
    (s.starts_with("assets/") || s.starts_with("data/"))
        && matches!(
            s.rsplit('.').next(),
            Some(
                "png"
                    | "json"
                    | "mcmeta"
                    | "txt"
                    | "lang"
                    | "nbt"
                    | "snbt"
                    | "properties"
                    | "toml"
                    | "bin"
            )
        )
}
impl Selection {
    pub fn source_name(&self) -> String {
        match self.kind {
            Kind::Class => format!("{}.class", self.path),
            Kind::Resource => self.path.clone(),
        }
    }
    fn validate(&self) -> Result<()> {
        check(self.id > 0, "invalid source ID")?;
        internal_path(&self.path)?;
        files::target(&self.target)?;
        match self.kind {
            Kind::Class => {
                check(
                    self.path.len() <= 512
                        && !self.path.contains(['.', ';', '[', '(', ')', ' '])
                        && !self.path.starts_with("java/")
                        && !self.path.starts_with("jdk/")
                        && !self.path.starts_with("META-INF/"),
                    "invalid or reserved binary class name",
                )?;
                check(self.target.ends_with(".class"), "non-class output alias")?;
            }
            Kind::Resource => {
                let ext = self.path.rsplit_once('.').map(|x| x.1);
                check(
                    asset(&self.path) && ext == self.target.rsplit_once('.').map(|x| x.1),
                    "unsupported asset or extension mismatch",
                )?
            }
        }
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub schema: u32,
    pub files: Vec<Selection>,
    #[serde(default)]
    pub metadata: Vec<String>,
}
impl Plan {
    pub fn parse(raw: &[u8]) -> Result<Self> {
        let plan: Self = json(raw)?;
        plan.validate()?;
        Ok(plan)
    }
    pub fn encode(&self) -> Result<Vec<u8>> {
        self.validate()?;
        encode(self)
    }
    pub(crate) fn validate(&self) -> Result<()> {
        check(self.schema == SCHEMA, "unsupported plan schema")?;
        check(
            !self.files.is_empty() && self.files.len() + self.metadata.len() <= MAX_FILES,
            "selection count limit",
        )?;
        let mut targets = BTreeSet::new();
        let mut owners = BTreeMap::new();
        for item in &self.files {
            item.validate()?;
            check(
                targets.insert(item.target.to_ascii_lowercase()),
                "duplicate output alias",
            )?;
            if item.kind == Kind::Class
                && let Some(old) = owners.insert(&item.path, item.id)
            {
                check(
                    old == item.id,
                    "binary class comes from more than one archive",
                )?
            }
        }
        check(
            owners.len() <= relay_vm::MAX_CLASSES,
            "VM class count limit",
        )?;
        for name in &self.metadata {
            files::target(name)?;
            check(
                name.ends_with(".json") && targets.insert(name.to_ascii_lowercase()),
                "invalid or duplicate local metadata target",
            )?
        }
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub source: Selection,
    pub bytes: usize,
    pub sha256: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sidecar {
    pub target: String,
    pub sha256: String,
    pub text: String,
}
impl Sidecar {
    pub(crate) fn validate(&self) -> Result<()> {
        check(self.text.len() <= MAX_SIDECAR_BYTES, "metadata size limit")?;
        checked_hash(self.text.as_bytes(), &self.sha256, &self.target)?;
        let _: serde_json::Value = json(self.text.as_bytes())?;
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub schema: u32,
    pub jars: Vec<Jar>,
    pub files: Vec<Entry>,
    #[serde(default)]
    pub metadata: Vec<Sidecar>,
}
fn check_sources(jars: &[Jar]) -> Result<BTreeSet<u64>> {
    check(
        !jars.is_empty() && jars.len() <= MAX_JARS,
        "source count limit",
    )?;
    let mut ids = BTreeSet::new();
    let mut bytes = 0;
    for jar in jars {
        jar.validate()?;
        check(ids.insert(jar.id), "duplicate jar ID")?;
        bytes += jar.file_length;
        check(bytes <= MAX_JARS_BYTES, "combined jar length limit")?;
    }
    Ok(ids)
}
impl Manifest {
    pub fn parse(raw: &[u8]) -> Result<Self> {
        let lock: Self = json(raw)?;
        lock.validate()?;
        Ok(lock)
    }
    pub fn encode(&self) -> Result<Vec<u8>> {
        self.validate()?;
        encode(self)
    }
    pub fn digest(&self) -> Result<String> {
        Ok(sha256(&self.encode()?))
    }
    pub fn plan(&self) -> Plan {
        Plan {
            schema: self.schema,
            files: self.files.iter().map(|x| x.source.clone()).collect(),
            metadata: self.metadata.iter().map(|x| x.target.clone()).collect(),
        }
    }
    pub fn check_catalog(&self, catalog: &Catalog) -> Result<()> {
        self.validate()?;
        for jar in &self.jars {
            check(
                catalog.jar(jar.id)? == jar,
                "manifest differs from local catalog",
            )?
        }
        Ok(())
    }
    pub fn validate(&self) -> Result<()> {
        let ids = check_sources(&self.jars)?;
        check(
            self.files.len() + self.metadata.len() <= MAX_FILES,
            "manifest file count limit",
        )?;
        self.plan().validate()?;
        let mut used = BTreeSet::new();
        let mut selections = BTreeMap::new();
        let mut total = 0;
        let mut classes = 0;
        for entry in &self.files {
            let s = &entry.source;
            used.insert(s.id);
            check(hash_text(&entry.sha256), "malformed entry SHA-256")?;
            check(
                (1..=s.kind.max_bytes()).contains(&entry.bytes),
                "entry size limit",
            )?;
            total += entry.bytes;
            check(total <= MAX_PACKAGE_BYTES, "combined output size limit")?;
            let props = (entry.bytes, &entry.sha256);
            if let Some(old) = selections.insert((s.id, &s.path), props) {
                check(old == props, "inconsistent aliases for one member")?;
            } else if s.kind == Kind::Class {
                classes += entry.bytes;
                check(
                    classes <= relay_vm::MAX_PACKAGE_BYTES,
                    "VM class byte limit",
                )?;
            }
        }
        check(used == ids, "missing or unused source")?;
        let mut text = 0;
        for m in &self.metadata {
            m.validate()?;
            total += m.text.len();
            text += m.text.len();
            check(
                total <= MAX_PACKAGE_BYTES && text <= MAX_JSON_BYTES / 2,
                "combined metadata limit",
            )?;
        }
        Ok(())
    }
}
