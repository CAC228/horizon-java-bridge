//! Host-independent version 1 SavedData journal used by Relay.
//! Input is the host's local, typed JSON. A class name is data, never a request
//! to load code. The embedding application must choose an approved serializer.
#![forbid(unsafe_code)]
use serde_json::{Value as Json, json};
use std::collections::{BTreeMap, BTreeSet};

pub const MAX_BYTES: usize = 2 << 20;
pub const MAX_RECORDS: usize = 256;
type Result<T> = std::result::Result<T, String>;

fn compound(value: &Json, level: usize, budget: &mut usize) -> Result<()> {
    for (name, row) in value.as_object().ok_or("compound expected")? {
        if name.len() > 1024 {
            return Err("tag name budget".into());
        }
        *budget = budget
            .checked_sub(name.len() / 32)
            .ok_or("tag name budget")?;
        tag(row, level + 1, budget)?;
    }
    Ok(())
}

fn tag(row: &Json, level: usize, budget: &mut usize) -> Result<()> {
    if level > 16 {
        return Err("tag nesting".into());
    }
    *budget = budget.checked_sub(1).ok_or("tag tree budget")?;
    let [kind, v] = row.as_array().ok_or("expected tag pair")?.as_slice() else {
        return Err("tag arity".into());
    };
    match kind.as_u64().ok_or("tag type")? {
        1 if v.as_i64().is_some_and(|x| i8::try_from(x).is_ok()) => {}
        2 if v.as_i64().is_some_and(|x| i16::try_from(x).is_ok()) => {}
        3 if v.as_i64().is_some_and(|x| i32::try_from(x).is_ok()) => {}
        4 if v.is_i64() => {}
        5 if v.as_f64().is_some_and(|x| (x as f32).is_finite()) => {}
        6 if v.as_f64().is_some_and(f64::is_finite) => {}
        8 => {
            let text = v.as_str().ok_or("expected text")?;
            *budget = budget
                .checked_sub(text.len() / 32)
                .ok_or("tag string budget")?;
        }
        9 => {
            let rows = v.as_array().ok_or("list expected")?;
            if rows.len() > 1024 {
                return Err("list capacity".into());
            }
            for item in rows {
                tag(item, level + 1, budget)?;
                if item[0] != rows[0][0] {
                    return Err("mixed list".into());
                }
            }
        }
        10 => compound(v, level, budget)?,
        _ => return Err("unsupported or invalid tag".into()),
    }
    Ok(())
}

fn validate(key: &str, record: &Json) -> Result<()> {
    if key.is_empty() || key.len() > 96 || record["class"].as_str().is_none_or(str::is_empty) {
        return Err("invalid world record".into());
    }
    compound(&record["tag"], 0, &mut 4095)
}

#[derive(Default, Debug)]
pub struct Journal {
    entries: BTreeMap<String, Json>,
    pending: bool,
}

impl Journal {
    /// Use Default only for a file known to be absent. A load error must
    /// leave the original file alone.
    pub fn read(bytes: &[u8]) -> Result<Self> {
        if bytes.len() > MAX_BYTES {
            return Err("saved data size".into());
        }
        let mut root: Json = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        if root["version"] != 1
            || !root["entries"].is_object()
            || root.as_object().is_none_or(|o| o.len() != 2)
        {
            return Err("unknown world journal".into());
        }
        let entries: BTreeMap<String, Json> =
            serde_json::from_value(root["entries"].take()).map_err(|e| e.to_string())?;
        if entries.len() > MAX_RECORDS {
            return Err("too many world records".into());
        }
        for (k, v) in &entries {
            validate(k, v)?;
        }
        Ok(Self {
            entries,
            pending: false,
        })
    }

    pub fn get(&self, key: &str) -> Option<&Json> {
        self.entries.get(key)
    }
    pub fn pending(&self) -> bool {
        self.pending
    }

    pub fn bytes(&self) -> Result<Vec<u8>> {
        let data = serde_json::to_vec(&json!({"version":1,"entries":self.entries}))
            .map_err(|e| e.to_string())?;
        if data.len() > MAX_BYTES {
            return Err("saved data budget".into());
        }
        Ok(data)
    }

    /// Reject the whole batch on a type, class, key or size mismatch.
    /// Omitted keys are preserved, including records from other mods.
    pub fn apply(&mut self, delta: Vec<(String, Json)>) -> Result<bool> {
        if delta.len() > MAX_RECORDS {
            return Err("too many changes".into());
        }
        let mut seen = BTreeSet::new();
        for (key, value) in &delta {
            if !seen.insert(key) {
                return Err("duplicate change".into());
            }
            validate(key, value)?;
            if self
                .entries
                .get(key)
                .is_some_and(|old| old["class"] != value["class"])
            {
                return Err("saved class changed".into());
            }
        }
        if delta.iter().all(|(k, v)| self.entries.get(k) == Some(v)) {
            return Ok(false);
        }
        let mut next = Self {
            entries: self.entries.clone(),
            pending: true,
        };
        next.entries.extend(delta);
        if next.entries.len() > MAX_RECORDS {
            return Err("too many world records".into());
        }
        next.bytes()?;
        *self = next;
        Ok(true)
    }

    /// The host owns atomic replacement and readback. A failed write or
    /// unequal readback keeps the pending state for a subsequent retry.
    pub fn flush(&mut self, write_and_read: impl FnOnce(&[u8]) -> Result<Vec<u8>>) -> Result<bool> {
        if !self.pending {
            return Ok(false);
        }
        let bytes = self.bytes()?;
        let copy = write_and_read(&bytes)?;
        if copy != bytes {
            return Err("journal verification failed".into());
        }
        *self = Self::read(&copy)?;
        Ok(true)
    }
}
