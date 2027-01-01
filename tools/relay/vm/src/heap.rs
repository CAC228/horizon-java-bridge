use super::{
    MAX_ARRAY_LEN, MAX_OBJECTS, Res,
    types::{Ty, owner},
};
use std::{
    collections::BTreeMap,
    sync::atomic::{AtomicU64, Ordering},
};

/// Opaque per-session identity. The same slot in another session is not an alias.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Ord, PartialOrd)]
pub struct Ref {
    generation: u64,
    index: u32,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Value {
    I(i32),
    J(i64),
    F(f32),
    D(f64),
    Null,
    Ref(Ref),
}
impl Value {
    pub fn int(self) -> Res<i32> {
        if let Self::I(v) = self {
            Ok(v)
        } else {
            Err("expected int".into())
        }
    }
    pub fn long(self) -> Res<i64> {
        if let Self::J(v) = self {
            Ok(v)
        } else {
            Err("expected long".into())
        }
    }
    pub fn float(self) -> Res<f32> {
        if let Self::F(v) = self {
            Ok(v)
        } else {
            Err("expected float".into())
        }
    }
    pub fn double(self) -> Res<f64> {
        if let Self::D(v) = self {
            Ok(v)
        } else {
            Err("expected double".into())
        }
    }
    pub fn reference(self) -> Res<Ref> {
        if let Self::Ref(v) = self {
            Ok(v)
        } else {
            Err("expected non-null reference".into())
        }
    }
    pub(crate) fn width(self) -> usize {
        if matches!(self, Self::J(_) | Self::D(_)) {
            2
        } else {
            1
        }
    }
    pub(crate) fn kind(self) -> u8 {
        match self {
            Self::I(_) => 0,
            Self::J(_) => 1,
            Self::F(_) => 2,
            Self::D(_) => 3,
            Self::Null | Self::Ref(_) => 4,
        }
    }
    pub(crate) fn checked(self, k: u8) -> Res<Value> {
        if self.kind() == k {
            Ok(self)
        } else {
            Err("unexpected operand type".into())
        }
    }
}
#[derive(Clone, Copy)]
pub(crate) enum ComparatorKey {
    Int(Value),
    Long(Value),
    Double(Value),
}
pub(crate) enum StreamOp {
    Filter(Value),
    Map(Value),
    Peek(Value),
    Sorted(Value),
    Skip(i64),
    Limit(i64),
}
pub(crate) struct Pipeline {
    pub(crate) source: Value,
    pub(crate) stages: Vec<StreamOp>,
}
enum Payload {
    External(u32),
    String(String),
    LocaleRoot,
    Type(String, bool),
    Charset(&'static str),
    Builder(Vec<u16>),
    Object(BTreeMap<u32, Value>),
    Array(Vec<Value>),
    Lambda {
        class: String,
        site: u16,
        args: Vec<Value>,
    },
    Boxed(Value),
    Uuid(i64, i64),
    Atomic(Value),
    Pattern(std::sync::Arc<crate::pattern::Program>),
    Matcher(Box<crate::pattern::Matcher>),
    Optional(Value),
    Pipeline(Option<Pipeline>),
    ArrayListView(Value),
    Comparator(Vec<ComparatorKey>),
    Deque {
        items: std::collections::VecDeque<Value>,
        version: u32,
    },
    IntPipeline(Option<(Pipeline, Value)>),
    IntOption(Option<i32>),
    View {
        owner: Value,
        kind: u8,
    },
    Entry {
        owner: Value,
        pos: usize,
        version: u32,
    },
    Map {
        rows: Vec<(Value, Value)>,
        mutable: bool,
        version: u32,
    },
    List {
        values: Vec<Value>,
        mutable: bool,
        version: u32,
    },
    Iterator {
        source: Value,
        next: usize,
        version: u32,
        removable: bool,
    },
}
struct Cell {
    name: String,
    payload: Payload,
    ready: bool,
    abandoned: bool,
    identity_key: bool,
}
/// Session-local store. The VM never sees a Rust address or an OS handle.
/// External IDs are interned together with their binary class name.
pub struct Heap {
    generation: u64,
    pub(crate) capacity: usize,
    cells: Vec<Cell>,
    externals: BTreeMap<(String, u32), Value>,
    literals: BTreeMap<String, Value>,
    tokens: BTreeMap<(String, bool), Value>,
    boxes: BTreeMap<(String, i64), Value>,
    empty_option: Option<Value>,
    array_slots: usize,
    text_bytes: usize,
    field_slots: usize,
}
impl Heap {
    /// Host factory for a mutable, empty HashSet or LinkedHashSet. It is
    /// already initialized, unlike an operand produced by JVM new.
    pub fn new_set(&mut self, linked: bool) -> Res<Value> {
        self.make_map(
            if linked {
                "java/util/LinkedHashSet"
            } else {
                "java/util/HashSet"
            },
            true,
            true,
        )
    }
    /// An immutable, session-local map of distinct canonical handles. Reject
    /// aliases and uninitialized objects; a guest cannot mutate host state.
    pub fn snapshot_map(&mut self, entries: &[(Value, Value)]) -> Res<Value> {
        if entries.len() > 1024 {
            return Err("snapshot map budget".into());
        }
        let mut keys = std::collections::BTreeSet::new();
        for &(key, value) in entries {
            if !self.identity_key(key)
                || !keys.insert(key.reference()?)
                || !self.ready(key)?
                || (value != Value::Null && !self.ready(value)?)
            {
                return Err("invalid snapshot map entry".into());
            }
        }
        let v = self.make_map("java/util/Map", true, true)?;
        for (i, pair) in entries.iter().enumerate() {
            self.map_edit(v, i, Some(*pair))?;
        }
        self.freeze_map(v)?;
        Ok(v)
    }
    /// Host factory for a mutable, empty HashMap or LinkedHashMap.
    pub fn new_map(&mut self, linked: bool) -> Res<Value> {
        self.make_map(
            if linked {
                "java/util/LinkedHashMap"
            } else {
                "java/util/HashMap"
            },
            true,
            true,
        )
    }
    /// Host factory for an empty mutable ArrayList.
    pub fn snapshot_list(&mut self, items: Vec<Value>) -> Res<Value> {
        for &v in &items {
            if v != Value::Null {
                self.class_of(v)?;
            }
        }
        self.make_list(items, false, true)
    }
    pub fn new_list(&mut self) -> Res<Value> {
        self.make_list(vec![], true, true)
    }
    pub(crate) fn new() -> Res<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let mut generation = NEXT.load(Ordering::Relaxed);
        loop {
            let next = generation
                .checked_add(1)
                .ok_or("session identity exhausted")?;
            match NEXT.compare_exchange_weak(generation, next, Ordering::Relaxed, Ordering::Relaxed)
            {
                Ok(_) => break,
                Err(current) => generation = current,
            }
        }
        Ok(Self {
            generation,
            cells: vec![],
            capacity: MAX_OBJECTS,
            externals: BTreeMap::new(),
            literals: BTreeMap::new(),
            tokens: BTreeMap::new(),
            boxes: BTreeMap::new(),
            empty_option: None,
            array_slots: 0,
            text_bytes: 0,
            field_slots: 0,
        })
    }
    fn put(&mut self, name: &str, payload: Payload, ready: bool) -> Res<Value> {
        if self.cells.len() >= self.capacity {
            return Err("object budget exhausted".into());
        }
        let v = Value::Ref(Ref {
            generation: self.generation,
            index: self.cells.len() as u32,
        });
        self.cells.push(Cell {
            name: name.to_string(),
            payload,
            ready,
            abandoned: false,
            identity_key: false,
        });
        Ok(v)
    }
    /// Called only by the host after decoding a local SavedData tree.
    /// Bound extra guest cells by actual live data, not a claimed count.
    /// Does not reserve memory, extend fuel or affect non-event sessions.
    pub fn allow_saved_values(&mut self, values: usize) {
        if self.capacity >= 4096 {
            self.capacity = self.capacity.max(4096 + values.min(1024) * 8);
        }
    }
    pub fn len(&self) -> usize {
        self.cells.len()
    }
    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }
    fn index(&self, v: Value) -> Res<usize> {
        let r = v.reference()?;
        if r.generation != self.generation || r.index as usize >= self.cells.len() {
            return Err("foreign object reference".into());
        }
        if self.cells[r.index as usize].abandoned {
            return Err("reference to failed construction".into());
        }
        Ok(r.index as usize)
    }
    pub(crate) fn abandon(&mut self, v: Value) {
        if let Ok(i) = self.index(v) {
            self.cells[i].abandoned = true;
        }
    }
    pub(crate) fn fresh(&self, v: Value, min: usize) -> Res<bool> {
        Ok(self.index(v)? >= min)
    }
    fn cell(&self, v: Value) -> Res<&Cell> {
        Ok(&self.cells[self.index(v)?])
    }
    pub fn external(&mut self, class: &str, id: u32) -> Res<Value> {
        owner(class)?;
        let key = (class.to_owned(), id);
        if let Some(v) = self.externals.get(&key) {
            return Ok(*v);
        }
        let value = self.put(class, Payload::External(id), true)?;
        self.externals.insert(key, value);
        Ok(value)
    }
    pub fn class_of(&self, v: Value) -> Res<&str> {
        Ok(&self.cell(v)?.name)
    }
    pub fn id(&self, v: Value) -> Res<u32> {
        if let Payload::External(id) = self.cell(v)?.payload {
            Ok(id)
        } else {
            Err("not an external handle".into())
        }
    }
    /// Opt in a specific opaque host object whose Java equals semantics
    /// are known to be identity-based. Never inferred from the class name.
    pub fn identity_equality(&mut self, v: Value) -> Res<()> {
        self.id(v)?;
        self.allow_identity(v)
    }
    pub(crate) fn allow_identity(&mut self, v: Value) -> Res<()> {
        let i = self.index(v)?;
        self.cells[i].identity_key = true;
        Ok(())
    }
    pub(crate) fn identity_key(&self, v: Value) -> bool {
        self.cell(v).is_ok_and(|cell| cell.identity_key)
    }
    pub fn text(&self, v: Value) -> Res<&str> {
        if let Payload::String(s) = &self.cell(v)?.payload {
            Ok(s)
        } else {
            Err("not a string".into())
        }
    }
    pub fn string(&mut self, text: &str) -> Res<Value> {
        if text.len() > 4096 || self.text_bytes + text.len() > 65536 {
            return Err("text budget exhausted".into());
        }
        let value = self.put("java/lang/String", Payload::String(text.to_owned()), true)?;
        self.text_bytes += text.len();
        Ok(value)
    }
    pub(crate) fn charset(&mut self, name: &'static str) -> Res<Value> {
        if let Some(i) = self
            .cells
            .iter()
            .position(|v| matches!(v.payload,Payload::Charset(s) if s==name))
        {
            return Ok(Value::Ref(Ref {
                generation: self.generation,
                index: i as u32,
            }));
        }
        self.put("java/nio/charset/Charset", Payload::Charset(name), true)
    }
    pub(crate) fn charset_name(&self, v: Value) -> Res<&'static str> {
        let Payload::Charset(name) = self.cell(v)?.payload else {
            return Err("unsupported charset".into());
        };
        Ok(name)
    }
    pub(crate) fn fresh_string(&mut self) -> Res<Value> {
        self.put("java/lang/String", Payload::String(String::new()), false)
    }
    pub(crate) fn init_string(&mut self, v: Value, s: String) -> Res<()> {
        if s.len() > 4096 || self.text_bytes + s.len() > 65536 {
            return Err("text budget exhausted".into());
        }
        let i = self.index(v)?;
        if self.cells[i].ready || !matches!(self.cells[i].payload, Payload::String(_)) {
            return Err("string initialization state".into());
        }
        self.text_bytes += s.len();
        self.cells[i].payload = Payload::String(s);
        Ok(())
    }
    /// Symbolic type tokens are local to the session. They never cause a
    /// class lookup, initialization, loading or host reflection.
    pub fn class_literal(&mut self, owner_name: &str) -> Res<Value> {
        if owner_name.starts_with('[') {
            Ty::parse(owner_name)?;
        } else {
            owner(owner_name)?;
        }
        self.token(owner_name, false)
    }
    pub(crate) fn token(&mut self, name: &str, primitive: bool) -> Res<Value> {
        let key = (name.to_owned(), primitive);
        if let Some(&v) = self.tokens.get(&key) {
            return Ok(v);
        }
        let out = self.put(
            "java/lang/Class",
            Payload::Type(name.to_owned(), primitive),
            true,
        )?;
        // Per-session class literals are canonical, including primitive tokens.
        self.cells[out.reference()?.index as usize].identity_key = true;
        self.tokens.insert(key, out);
        Ok(out)
    }
    pub fn represented_type(&self, v: Value) -> Res<&str> {
        let Payload::Type(name, _) = &self.cell(v)?.payload else {
            return Err("not a class token".into());
        };
        Ok(name)
    }
    pub fn is_primitive_type(&self, v: Value) -> Res<bool> {
        let Payload::Type(_, primitive) = self.cell(v)?.payload else {
            return Err("not a class token".into());
        };
        Ok(primitive)
    }
    pub(crate) fn root_locale(&mut self) -> Res<Value> {
        if let Some(i) = self
            .cells
            .iter()
            .position(|v| matches!(v.payload, Payload::LocaleRoot))
        {
            return Ok(Value::Ref(Ref {
                generation: self.generation,
                index: i as u32,
            }));
        }
        self.put("java/util/Locale", Payload::LocaleRoot, true)
    }
    pub(crate) fn builder(&mut self) -> Res<Value> {
        self.put("java/lang/StringBuilder", Payload::Builder(vec![]), false)
    }
    pub(crate) fn built(&self, v: Value) -> Res<&[u16]> {
        let Payload::Builder(s) = &self.cell(v)?.payload else {
            return Err("not a builder".into());
        };
        Ok(s)
    }
    pub(crate) fn resize_builder(&mut self, v: Value, size: usize) -> Res<()> {
        if size > 4096 {
            return Err("builder size limit".into());
        }
        let i = self.index(v)?;
        let Payload::Builder(s) = &mut self.cells[i].payload else {
            return Err("not a builder".into());
        };
        let extra = size.saturating_sub(s.len()) * 2;
        if self.text_bytes + extra > 65536 {
            return Err("builder byte budget exhausted".into());
        }
        s.resize(size, 0);
        self.text_bytes += extra;
        Ok(())
    }
    pub(crate) fn append_builder(&mut self, v: Value, units: &[u16]) -> Res<()> {
        let n = self.built(v)?.len();
        self.resize_builder(v, n + units.len())?;
        let i = self.index(v)?;
        let Payload::Builder(s) = &mut self.cells[i].payload else {
            return Err("not a builder".into());
        };
        s[n..].copy_from_slice(units);
        Ok(())
    }
    pub(crate) fn literal(&mut self, text: &str) -> Res<Value> {
        if let Some(v) = self.literals.get(text) {
            return Ok(*v);
        }
        let value = self.string(text)?;
        self.literals.insert(text.to_string(), value);
        Ok(value)
    }
    pub(crate) fn allocate(&mut self, name: &str, ready: bool) -> Res<Value> {
        self.put(name, Payload::Object(BTreeMap::new()), ready)
    }
    pub(crate) fn ready(&self, v: Value) -> Res<bool> {
        Ok(self.cell(v)?.ready)
    }
    pub(crate) fn set_ready(&mut self, v: Value, b: bool) -> Res<()> {
        let i = self.index(v)?;
        self.cells[i].ready = b;
        Ok(())
    }
    pub(crate) fn own(&self, v: Value) -> Res<bool> {
        Ok(matches!(&self.cell(v)?.payload, Payload::Object(_)))
    }
    pub(crate) fn load(&self, v: Value, slot: u32, ty: Ty<'_>) -> Res<Value> {
        if let Payload::Object(values) = &self.cell(v)?.payload {
            Ok(values
                .get(&slot)
                .copied()
                .unwrap_or_else(|| ty.default_value()))
        } else {
            Err("not a guest object".into())
        }
    }
    pub(crate) fn store(&mut self, v: Value, slot: u32, value: Value) -> Res<()> {
        let i = self.index(v)?;
        if let Payload::Object(values) = &mut self.cells[i].payload {
            if !values.contains_key(&slot) {
                if self.field_slots >= 32768 {
                    return Err("field budget exhausted".into());
                }
                self.field_slots += 1;
            }
            values.insert(slot, value);
            Ok(())
        } else {
            Err("not a guest object".into())
        }
    }
    pub(crate) fn blank_array(&mut self, desc: &str, count: usize) -> Res<Value> {
        if count > MAX_ARRAY_LEN || self.array_slots + count > 65536 {
            return Err("array budget exhausted".into());
        }
        let Some(component) = desc.strip_prefix('[') else {
            return Err("array descriptor".into());
        };
        Ty::parse(desc)?;
        let ty = Ty::parse(component)?;
        let v = self.put(desc, Payload::Array(vec![ty.default_value(); count]), true)?;
        self.array_slots += count;
        Ok(v)
    }
    /// Input descriptor includes '['. References must match their component
    /// type exactly or have java/lang/Object as their declared component.
    pub fn array(&mut self, desc: &str, values: &[Value]) -> Res<Value> {
        if values.len() > MAX_ARRAY_LEN {
            return Err("array length limit".into());
        }
        let component = Ty::parse(desc.strip_prefix('[').ok_or("array descriptor")?)?;
        for &v in values {
            v.checked(component.kind())?;
            if let Ty::R(name) = component
                && v != Value::Null
                && (self.class_of(v)? != name && name != "java/lang/Object" || !self.ready(v)?)
            {
                return Err("array input type".into());
            }
        }
        let v = self.blank_array(desc, values.len())?;
        for (i, &item) in values.iter().enumerate() {
            self.write_array(v, i, component.narrow(item))?;
        }
        Ok(v)
    }
    pub fn elements(&self, v: Value) -> Res<&[Value]> {
        match &self.cell(v)?.payload {
            Payload::Array(values) => Ok(values),
            _ => Err("not an array".into()),
        }
    }
    pub(crate) fn write_array(&mut self, v: Value, index: usize, value: Value) -> Res<()> {
        let i = self.index(v)?;
        let Payload::Array(values) = &mut self.cells[i].payload else {
            return Err("not an array".into());
        };
        *values.get_mut(index).ok_or("array index out of bounds")? = value;
        Ok(())
    }
}

impl Heap {
    pub(crate) fn lambda(
        &mut self,
        interface: &str,
        class: &str,
        site: u16,
        values: Vec<Value>,
    ) -> Res<Value> {
        if self.array_slots + values.len() > 65536 {
            return Err("capture budget exhausted".into());
        }
        self.array_slots += values.len();
        self.put(
            interface,
            Payload::Lambda {
                class: class.to_owned(),
                site,
                args: values,
            },
            true,
        )
    }
    pub(crate) fn closure(&self, v: Value) -> Option<(String, u16, Vec<Value>)> {
        if let Payload::Lambda { class, site, args } = &self.cell(v).ok()?.payload {
            Some((class.clone(), *site, args.clone()))
        } else {
            None
        }
    }
    pub(crate) fn boxed(&mut self, class: &str, value: Value) -> Res<Value> {
        // Cache only Java's guaranteed small constants. Float/Double are
        // never interned. Identity-sensitive uses outside this range are
        // explicitly a property of the guest VM, not the original JVM.
        let small = match value {
            Value::I(i) => Some(i as i64),
            Value::J(j) => Some(j),
            _ => None,
        }
        .filter(|n| (-128..=127).contains(n));
        if let Some(n) = small {
            let key = (class.to_owned(), n);
            if let Some(v) = self.boxes.get(&key) {
                return Ok(*v);
            }
            let result = self.put(class, Payload::Boxed(value), true)?;
            self.boxes.insert(key, result);
            Ok(result)
        } else {
            self.put(class, Payload::Boxed(value), true)
        }
    }
    /// Box a property value in this heap; preserve Boolean.TRUE/FALSE identity.
    pub fn boolean_object(&mut self, value: bool) -> Res<Value> {
        self.boxed("java/lang/Boolean", Value::I(value as i32))
    }
    /// A snapshot can export a scalar but never a foreign heap reference.
    pub fn numeric_object(&mut self, value: Value) -> Res<Value> {
        let class = match value {
            Value::I(_) => "java/lang/Integer",
            Value::J(_) => "java/lang/Long",
            Value::F(_) => "java/lang/Float",
            Value::D(_) => "java/lang/Double",
            _ => return Err("not numeric".into()),
        };
        self.boxed(class, value)
    }
    pub fn unbox(&self, v: Value) -> Res<Value> {
        if let Payload::Boxed(x) = self.cell(v)?.payload {
            Ok(x)
        } else {
            Err("not a boxed value".into())
        }
    }
    pub(crate) fn make_map(&mut self, owner: &str, mutable: bool, ready: bool) -> Res<Value> {
        self.put(
            owner,
            Payload::Map {
                rows: vec![],
                mutable,
                version: 0,
            },
            ready,
        )
    }
    pub(crate) fn freeze_map(&mut self, v: Value) -> Res<()> {
        let i = self.index(v)?;
        let Payload::Map { mutable, .. } = &mut self.cells[i].payload else {
            return Err("not a map".into());
        };
        *mutable = false;
        Ok(())
    }
    pub(crate) fn rows(&self, v: Value) -> Res<&[(Value, Value)]> {
        let Payload::Map { rows, .. } = &self.cell(v)?.payload else {
            return Err("not a map".into());
        };
        Ok(rows)
    }
    pub(crate) fn map_version(&self, v: Value, write: bool) -> Res<u32> {
        let Payload::Map {
            version, mutable, ..
        } = &self.cell(v)?.payload
        else {
            return Err("not a map".into());
        };
        if write && !mutable {
            return Err("immutable map".into());
        }
        Ok(*version)
    }
    pub(crate) fn enum_insert(&mut self, v: Value, at: usize, key: Value, value: Value) -> Res<()> {
        if !matches!(self.class_of(v)?, "java/util/EnumMap" | "java/util/EnumSet") {
            return Err("not an enum map".into());
        }
        let len = self.rows(v)?.len();
        if at > len {
            return Err("enum position".into());
        }
        self.map_edit(v, len, Some((key, value)))?;
        let i = self.index(v)?;
        let Payload::Map { rows, .. } = &mut self.cells[i].payload else {
            return Err("not a map".into());
        };
        rows[at..].rotate_right(1);
        Ok(())
    }
    pub(crate) fn map_edit(
        &mut self,
        v: Value,
        index: usize,
        put: Option<(Value, Value)>,
    ) -> Res<()> {
        let i = self.index(v)?;
        let Payload::Map {
            rows,
            mutable: true,
            version,
        } = &mut self.cells[i].payload
        else {
            return Err("immutable or missing map".into());
        };
        *version = version.checked_add(1).ok_or("map revision exhausted")?;
        if let Some((key, value)) = put {
            if let Some(row) = rows.get_mut(index) {
                row.1 = value;
            } else if index == rows.len() && index < MAX_ARRAY_LEN && self.array_slots <= 65534 {
                self.array_slots += 2;
                rows.push((key, value))
            } else {
                return Err("map slot limit".into());
            }
        } else if index == usize::MAX {
            rows.clear()
        } else if index < rows.len() {
            rows.remove(index);
        } else {
            return Err("map index".into());
        }
        Ok(())
    }
    pub fn list(&self, v: Value) -> Res<&[Value]> {
        match &self.cell(v)?.payload {
            Payload::List { values, .. } => Ok(values),
            Payload::ArrayListView(array) => self.elements(*array),
            _ => Err("not a list".into()),
        }
    }
    pub(crate) fn array_view(&mut self, array: Value) -> Res<Value> {
        self.elements(array)?;
        let desc = self.class_of(array)?.as_bytes();
        if !matches!(desc.get(1), Some(b'[' | b'L')) {
            return Err("Arrays.asList requires a reference array".into());
        }
        self.put("java/util/List", Payload::ArrayListView(array), true)
    }
    pub(crate) fn array_source(&self, list: Value) -> Option<Value> {
        match self.cell(list).ok()?.payload {
            Payload::ArrayListView(v) => Some(v),
            _ => None,
        }
    }
    /// Create a java.util.Optional for a session-local reference.
    /// Value::Null denotes the session's shared empty Optional.
    pub fn optional(&mut self, item: Value) -> Res<Value> {
        if item == Value::Null {
            if let Some(empty) = self.empty_option {
                return Ok(empty);
            }
        } else if !self.ready(item)? {
            return Err("uninitialized optional element".into());
        }
        let optional = self.put("java/util/Optional", Payload::Optional(item), true)?;
        if item == Value::Null {
            self.empty_option = Some(optional);
        }
        Ok(optional)
    }
    /// Value::Null denotes an empty Optional.
    pub fn optional_value(&self, optional: Value) -> Res<Value> {
        if let Payload::Optional(item) = self.cell(optional)?.payload {
            Ok(item)
        } else {
            Err("not a local Optional".into())
        }
    }
    pub(crate) fn comparator(&mut self, keys: Vec<ComparatorKey>) -> Res<Value> {
        if keys.len() > 32 {
            return Err("comparator stage limit".into());
        }
        self.put("java/util/Comparator", Payload::Comparator(keys), true)
    }
    pub(crate) fn comparator_keys(&self, v: Value) -> Option<&[ComparatorKey]> {
        if let Payload::Comparator(keys) = &self.cell(v).ok()?.payload {
            Some(keys)
        } else {
            None
        }
    }
    pub(crate) fn pipeline(&mut self, pipe: Pipeline) -> Res<Value> {
        self.iteration_version(pipe.source)?;
        if pipe.stages.len() > 64 {
            return Err("stream stage budget".into());
        }
        self.put(
            "java/util/stream/Stream",
            Payload::Pipeline(Some(pipe)),
            true,
        )
    }
    pub(crate) fn consume(&mut self, stream: Value) -> Res<Option<Pipeline>> {
        let index = self.index(stream)?;
        match &mut self.cells[index].payload {
            Payload::Pipeline(data) => Ok(data.take()),
            _ => Err("not a local stream".into()),
        }
    }
    pub(crate) fn linked_list(&mut self) -> Res<Value> {
        self.put(
            "java/util/LinkedList",
            Payload::List {
                values: vec![],
                mutable: true,
                version: 0,
            },
            false,
        )
    }
    pub fn immutable_list(&mut self, values: &[Value]) -> Res<Value> {
        for &v in values {
            if v == Value::Null || !self.ready(v)? {
                return Err("invalid immutable list element".into());
            }
        }
        self.named_list(
            "com/google/common/collect/ImmutableList",
            values.to_vec(),
            false,
            true,
        )
    }
    pub(crate) fn make_list(
        &mut self,
        items: Vec<Value>,
        mutable: bool,
        ready: bool,
    ) -> Res<Value> {
        self.named_list(
            if mutable {
                "java/util/ArrayList"
            } else {
                "java/util/List"
            },
            items,
            mutable,
            ready,
        )
    }
    pub(crate) fn named_list(
        &mut self,
        name: &str,
        items: Vec<Value>,
        mutable: bool,
        ready: bool,
    ) -> Res<Value> {
        if items.len() > MAX_ARRAY_LEN || self.array_slots + items.len() > 65536 {
            return Err("list size limit".into());
        }
        self.array_slots += items.len();
        self.put(
            name,
            Payload::List {
                values: items,
                mutable,
                version: 0,
            },
            ready,
        )
    }
    pub(crate) fn list_version(&self, v: Value) -> Res<u32> {
        if self.array_source(v).is_some() {
            Ok(0)
        } else if let Payload::List { version, .. } = self.cell(v)?.payload {
            Ok(version)
        } else {
            Err("not a list".into())
        }
    }
    fn edit(&mut self, v: Value, structural: bool) -> Res<&mut Vec<Value>> {
        let i = self.index(v)?;
        match &mut self.cells[i].payload {
            Payload::List {
                values,
                version,
                mutable: true,
            } => {
                if structural {
                    *version = version.checked_add(1).ok_or("list version exhausted")?;
                }
                Ok(values)
            }
            _ => Err("immutable or missing list".into()),
        }
    }
    pub(crate) fn list_set(&mut self, v: Value, index: usize, value: Value) -> Res<Value> {
        let target = self.edit(v, false)?.get_mut(index).ok_or("list index")?;
        Ok(std::mem::replace(target, value))
    }
    pub(crate) fn list_add(&mut self, v: Value, index: usize, value: Value) -> Res<()> {
        if self.array_slots >= 65536 || self.list(v)?.len() >= MAX_ARRAY_LEN {
            return Err("list size limit".into());
        }
        self.array_slots += 1;
        let values = self.edit(v, true)?;
        if index > values.len() {
            return Err("list index".into());
        }
        values.insert(index, value);
        Ok(())
    }
    pub(crate) fn list_remove(&mut self, v: Value, index: usize) -> Res<Value> {
        let values = self.edit(v, true)?;
        if index >= values.len() {
            return Err("list index".into());
        }
        Ok(values.remove(index))
    }
    pub(crate) fn list_clear(&mut self, v: Value) -> Res<()> {
        self.edit(v, true)?.clear();
        Ok(())
    }
    pub(crate) fn view(&mut self, owner: Value, kind: u8) -> Res<Value> {
        let name = if matches!(kind, 1 | 4) {
            "java/util/Collection"
        } else {
            "java/util/Set"
        };
        if let Some(i) = self
            .cells
            .iter()
            .position(|v| matches!(v.payload,Payload::View{owner:a,kind:k} if owner==a&&k==kind))
        {
            return Ok(Value::Ref(Ref {
                generation: self.generation,
                index: i as u32,
            }));
        }
        self.put(name, Payload::View { owner, kind }, true)
    }
    pub(crate) fn view_source(&self, v: Value) -> Option<(Value, u8)> {
        if let Payload::View { owner, kind } = self.cell(v).ok()?.payload {
            Some((owner, kind))
        } else {
            None
        }
    }
    pub(crate) fn entry(&self, v: Value) -> Res<(Value, Value)> {
        let Payload::Entry {
            owner,
            pos,
            version,
        } = self.cell(v)?.payload
        else {
            return Err("not an entry".into());
        };
        if self.map_version(owner, false)? != version {
            return Err("stale map entry".into());
        }
        self.rows(owner)?
            .get(pos)
            .copied()
            .ok_or_else(|| "map entry out of bounds".into())
    }
    pub(crate) fn iteration_version(&self, v: Value) -> Res<u32> {
        if let Payload::Deque { version, .. } = self.cell(v)?.payload {
            return Ok(version);
        }
        if let Some((owner, _)) = self.view_source(v) {
            self.map_version(owner, false)
        } else if self.rows(v).is_ok() {
            self.map_version(v, false)
        } else {
            self.list_version(v)
        }
    }
    pub fn iterator(&mut self, source: Value) -> Res<Value> {
        // A CopyOnWriteArrayList iterator retains the array at creation.
        // The snapshot is immutable, even when the owner is later changed.
        let source = if self.class_of(source)? == "java/util/concurrent/CopyOnWriteArrayList" {
            self.snapshot_list(self.list(source)?.to_vec())?
        } else {
            source
        };
        let version = self.iteration_version(source)?;
        self.put(
            "java/util/Iterator",
            Payload::Iterator {
                source,
                next: 0,
                version,
                removable: false,
            },
            true,
        )
    }
    pub(crate) fn specialized_cursor(&mut self, source: Value, ty: &str) -> Res<Value> {
        let v = self.iterator(source)?;
        let i = self.index(v)?;
        self.cells[i].name = ty.to_owned();
        Ok(v)
    }
    pub(crate) fn specialized_view(&mut self, source: Value, kind: u8, ty: &str) -> Res<Value> {
        self.map_version(source, false)?;
        self.put(
            ty,
            Payload::View {
                owner: source,
                kind,
            },
            true,
        )
    }
    pub(crate) fn advance(&mut self, v: Value, take: bool) -> Res<Option<Value>> {
        let i = self.index(v)?;
        let Payload::Iterator {
            source,
            next,
            version,
            ..
        } = self.cells[i].payload
        else {
            return Err("not an iterator".into());
        };
        if version != self.iteration_version(source)? {
            return Err("collection modified while iterating".into());
        }
        let result = if let Ok(list) = self.list(source) {
            list.get(next).copied()
        } else if let Some(items) = self.deque_items(source) {
            items.get(next).copied()
        } else {
            let (owner, kind) = self.view_source(source).unwrap_or((source, 2));
            let Some(&(key, value)) = self.rows(owner)?.get(next) else {
                return Ok(None);
            };
            Some(match kind {
                0 if take => self.put(
                    if self
                        .class_of(source)?
                        .ends_with("Long2LongSortedMap$FastSortedEntrySet")
                        || self
                            .class_of(source)?
                            .ends_with("Long2LongMap$FastEntrySet")
                    {
                        "it/unimi/dsi/fastutil/longs/Long2LongMap$Entry"
                    } else {
                        "java/util/Map$Entry"
                    },
                    Payload::Entry {
                        owner,
                        pos: next,
                        version,
                    },
                    true,
                )?,
                1 | 4 => value,
                _ => key,
            })
        };
        if result.is_some() && take {
            self.cells[i].payload = Payload::Iterator {
                source,
                next: next + 1,
                version,
                removable: true,
            };
        }
        Ok(result)
    }
    pub(crate) fn iterator_remove(&mut self, v: Value) -> Res<Option<usize>> {
        let i = self.index(v)?;
        let Payload::Iterator {
            source,
            next,
            version,
            removable,
        } = self.cells[i].payload
        else {
            return Err("not an iterator".into());
        };
        if self.view_source(source).is_some_and(|(_, mode)| mode == 4) {
            return Err("unmodifiable values view".into());
        }
        if !removable {
            return Ok(None);
        }
        if self.iteration_version(source)? != version {
            return Err("collection modified while iterating".into());
        }
        let at = next.checked_sub(1).ok_or("invalid iterator state")?;
        let moved = if let Ok(items) = self.list(source) {
            let n = items.len();
            self.list_remove(source, at)?;
            n - at
        } else if let Some(items) = self.deque_items(source) {
            let n = items.len();
            self.remove_deque(source, at)?;
            n - at
        } else {
            let owner = self.view_source(source).map(|p| p.0).unwrap_or(source);
            let n = self.rows(owner)?.len();
            self.map_edit(owner, at, None)?;
            n - at
        };
        self.cells[i].payload = Payload::Iterator {
            source,
            next: at,
            version: self.iteration_version(source)?,
            removable: false,
        };
        Ok(Some(moved))
    }
}

impl Heap {
    pub(crate) fn make_deque(&mut self) -> Res<Value> {
        self.put(
            "java/util/ArrayDeque",
            Payload::Deque {
                items: std::collections::VecDeque::new(),
                version: 0,
            },
            false,
        )
    }
    pub(crate) fn deque_items(&self, v: Value) -> Option<&std::collections::VecDeque<Value>> {
        if let Payload::Deque { items, .. } = &self.cell(v).ok()?.payload {
            Some(items)
        } else {
            None
        }
    }
    fn edit_deque(&mut self, v: Value) -> Res<&mut std::collections::VecDeque<Value>> {
        let i = self.index(v)?;
        match &mut self.cells[i].payload {
            Payload::Deque { items, version } => {
                *version = version.checked_add(1).ok_or("deque edits exhausted")?;
                Ok(items)
            }
            _ => Err("not a local deque".into()),
        }
    }
    pub(crate) fn add_deque(&mut self, v: Value, item: Value, first: bool) -> Res<()> {
        if item == Value::Null || !self.ready(item)? {
            return Err("invalid queue element".into());
        }
        if self.array_slots >= 65536
            || self.deque_items(v).ok_or("not a queue")?.len() >= MAX_ARRAY_LEN
        {
            return Err("deque limit".into());
        }
        let items = self.edit_deque(v)?;
        if first {
            items.push_front(item)
        } else {
            items.push_back(item)
        }
        self.array_slots += 1;
        Ok(())
    }
    pub(crate) fn remove_deque(&mut self, v: Value, at: usize) -> Res<Value> {
        self.edit_deque(v)?
            .remove(at)
            .ok_or("queue position".into())
    }
    pub(crate) fn clear_deque(&mut self, v: Value) -> Res<()> {
        self.edit_deque(v)?.clear();
        Ok(())
    }
    pub(crate) fn int_pipeline(&mut self, pipe: Pipeline, f: Value) -> Res<Value> {
        if pipe.stages.len() >= 64 {
            return Err("stream stage budget".into());
        }
        self.put(
            "java/util/stream/IntStream",
            Payload::IntPipeline(Some((pipe, f))),
            true,
        )
    }
    pub(crate) fn consume_int(&mut self, v: Value) -> Res<Option<(Pipeline, Value)>> {
        let i = self.index(v)?;
        match &mut self.cells[i].payload {
            Payload::IntPipeline(data) => Ok(data.take()),
            _ => Err("not a local IntStream".into()),
        }
    }
    pub(crate) fn int_option(&mut self, v: Option<i32>) -> Res<Value> {
        self.put("java/util/OptionalInt", Payload::IntOption(v), true)
    }
    pub(crate) fn int_value(&self, v: Value) -> Res<Option<i32>> {
        if let Payload::IntOption(value) = self.cell(v)?.payload {
            Ok(value)
        } else {
            Err("not a local OptionalInt".into())
        }
    }
}

impl Heap {
    /// Fresh immutable local UUID. A separate reference with the same bits
    /// compares by value, including in maps and sets.
    pub fn uuid(&mut self, raw: u128) -> Res<Value> {
        self.put(
            "java/util/UUID",
            Payload::Uuid((raw >> 64) as i64, raw as i64),
            true,
        )
    }
    pub fn uuid_value(&self, v: Value) -> Res<u128> {
        let cell = self.cell(v)?;
        match cell.payload {
            Payload::Uuid(hi, lo) if cell.ready => Ok(((hi as u128) << 64) | (lo as u64 as u128)),
            _ => Err("not an initialized local UUID".into()),
        }
    }
    pub(crate) fn uuid_uninitialized(&mut self) -> Res<Value> {
        self.put("java/util/UUID", Payload::Uuid(0, 0), false)
    }
    pub(crate) fn uuid_init(&mut self, v: Value, hi: i64, lo: i64) -> Res<()> {
        let i = self.index(v)?;
        if self.cells[i].ready || !matches!(self.cells[i].payload, Payload::Uuid(_, _)) {
            return Err("invalid UUID constructor".into());
        }
        self.cells[i].payload = Payload::Uuid(hi, lo);
        Ok(())
    }
    pub(crate) fn new_atomic(&mut self, name: &str) -> Res<Value> {
        self.put(name, Payload::Atomic(Value::Null), false)
    }
    pub(crate) fn atomic_value(&self, v: Value) -> Res<Value> {
        match self.cell(v)?.payload {
            Payload::Atomic(x) => Ok(x),
            _ => Err("not a local atomic reference".into()),
        }
    }
    pub(crate) fn atomic_set(&mut self, v: Value, x: Value) -> Res<()> {
        let index = self.index(v)?;
        match &mut self.cells[index].payload {
            Payload::Atomic(value) => {
                *value = x;
                Ok(())
            }
            _ => Err("not a local atomic reference".into()),
        }
    }
}

impl Heap {
    pub(crate) fn make_pattern(&mut self, program: crate::pattern::Program) -> Res<Value> {
        if self.array_slots + program.size > 65536 {
            return Err("regex slot limit".into());
        }
        self.array_slots += program.size;
        self.put(
            crate::pattern::PATTERN,
            Payload::Pattern(std::sync::Arc::new(program)),
            true,
        )
    }
    pub(crate) fn pattern(&self, v: Value) -> Res<std::sync::Arc<crate::pattern::Program>> {
        let Payload::Pattern(program) = &self.cell(v)?.payload else {
            return Err("unsupported pattern handle".into());
        };
        Ok(program.clone())
    }
    pub(crate) fn make_matcher(&mut self, state: crate::pattern::Matcher) -> Res<Value> {
        self.put(
            crate::pattern::MATCHER,
            Payload::Matcher(Box::new(state)),
            true,
        )
    }
    pub(crate) fn matcher(&self, v: Value) -> Res<crate::pattern::Matcher> {
        let Payload::Matcher(state) = &self.cell(v)?.payload else {
            return Err("unsupported matcher handle".into());
        };
        Ok(**state)
    }
    pub(crate) fn update_matcher(&mut self, v: Value, state: crate::pattern::Matcher) -> Res<()> {
        let idx = self.index(v)?;
        let Payload::Matcher(prior) = &mut self.cells[idx].payload else {
            return Err("unsupported matcher handle".into());
        };
        **prior = state;
        Ok(())
    }
}

impl Heap {
    /// For auditing inert guest patterns without executing their matchers.
    pub fn pattern_source(&self, v: Value) -> Res<&str> {
        self.text(self.pattern(v)?.source)
    }
}
