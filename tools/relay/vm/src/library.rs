//! Value-based built-ins. These are isolated data structures, not calls to
//! host language reflection or any externally loaded standard library.
use super::*;
#[path = "arrays.rs"]
mod arrays;
#[path = "atomic.rs"]
mod atomic;
#[path = "collections.rs"]
mod collections;
#[path = "deque.rs"]
mod deque;
#[path = "linked.rs"]
mod linked;
const LINKED_LIST: &str = "java/util/LinkedList";
#[path = "primitives20.rs"]
pub(super) mod primitives20;
const ENUM_MAP: &str = "java/util/EnumMap";
#[path = "formatter.rs"]
mod formatter;
#[path = "optional.rs"]
mod optional;
#[path = "regex.rs"]
mod regex;
#[path = "streams.rs"]
mod streams;
#[path = "strings.rs"]
mod strings;
#[path = "uuid.rs"]
mod uuid;
use Value::{D, F, I, J, Null};
pub(super) use atomic::atomic_class;

const STRING: &str = "java/lang/String";
const BUILDER: &str = "java/lang/StringBuilder";
const SEQUENCE: &str = "java/lang/CharSequence";
const OBJECT: &str = "java/lang/Object";
pub(super) const COW_LIST: &str = "java/util/concurrent/CopyOnWriteArrayList";
pub(super) const OBJECT_LIST: &str = "it/unimi/dsi/fastutil/objects/ObjectArrayList";
const ARRAYLIST: &str = "java/util/ArrayList";
const LIST: &str = "java/util/List";
const COLLECTION: &str = "java/util/Collection";
const ITERABLE: &str = "java/lang/Iterable";
const MAP: &str = "java/util/Map";
const IDENTITY_MAP: &str = "java/util/IdentityHashMap";
const KEY_SET: &str = "java/util/concurrent/ConcurrentHashMap$KeySetView";
const HASHMAP: &str = "java/util/HashMap";
// No asynchronous collection is performed within an event session. Every key
// is released when its owning guest heap is discarded.
pub(super) const WEAK_MAP: &str = "java/util/WeakHashMap";
pub(super) const INT_OPEN: &str = "it/unimi/dsi/fastutil/objects/Object2IntOpenHashMap";
pub(super) const INT_LINKED: &str = "it/unimi/dsi/fastutil/objects/Object2IntLinkedOpenHashMap";
const INT_MAP: &str = "it/unimi/dsi/fastutil/objects/Object2IntMap";
const INT_SORTED: &str = "it/unimi/dsi/fastutil/objects/Object2IntSortedMap";
const INT_FN: &str = "it/unimi/dsi/fastutil/objects/Object2IntFunction";
const LINKEDMAP: &str = "java/util/LinkedHashMap";
const CONCURRENT: &str = "java/util/concurrent/ConcurrentHashMap";
const CONCURRENT_MAP: &str = "java/util/concurrent/ConcurrentMap";
const SET: &str = "java/util/Set";
const HASHSET: &str = "java/util/HashSet";
const LINKEDSET: &str = "java/util/LinkedHashSet";
const NUMBER: &str = "java/lang/Number";
const BOXES: [(&str, &str, &str); 8] = [
    ("java/lang/Boolean", "Z", "booleanValue"),
    ("java/lang/Byte", "B", "byteValue"),
    ("java/lang/Short", "S", "shortValue"),
    ("java/lang/Character", "C", "charValue"),
    ("java/lang/Integer", "I", "intValue"),
    ("java/lang/Long", "J", "longValue"),
    ("java/lang/Float", "F", "floatValue"),
    ("java/lang/Double", "D", "doubleValue"),
];
pub(super) fn boxed_name(ty: Ty<'_>) -> Res<&'static str> {
    for (name, desc, _) in BOXES {
        if Ty::parse(desc)? == ty {
            return Ok(name);
        }
    }
    Err("not a boxable primitive".into())
}
pub(super) fn boxed_type(name: &str) -> Option<Ty<'static>> {
    BOXES
        .iter()
        .find(|row| row.0 == name)
        .and_then(|row| Ty::parse(row.1).ok())
}
pub(super) fn inherits(class: &str, owner: &str) -> bool {
    if primitives20::derives(class, owner) {
        return true;
    }
    match class {
        crate::pattern::PATTERN => owner == "java/io/Serializable",
        crate::pattern::MATCHER => owner == "java/util/regex/MatchResult",
        uuid::UUID => matches!(owner, "java/lang/Comparable" | "java/io/Serializable"),
        CONCURRENT => matches!(
            owner,
            MAP | CONCURRENT_MAP | "java/util/AbstractMap" | "java/io/Serializable"
        ),
        owner_name if atomic_class(owner_name) => {
            owner == "java/io/Serializable" || owner == NUMBER && atomic::numeric(owner_name)
        }
        deque::ARRAY_DEQUE => matches!(
            owner,
            COLLECTION
                | ITERABLE
                | deque::DEQUE
                | deque::QUEUE
                | "java/util/AbstractCollection"
                | "java/util/SequencedCollection"
                | "java/lang/Cloneable"
                | "java/io/Serializable"
        ),
        streams::STREAM | streams::INT_STREAM => matches!(
            owner,
            "java/util/stream/BaseStream" | "java/lang/AutoCloseable"
        ),
        INT_OPEN | INT_LINKED => {
            matches!(
                owner,
                INT_MAP
                    | INT_FN
                    | MAP
                    | "it/unimi/dsi/fastutil/objects/AbstractObject2IntMap"
                    | "java/io/Serializable"
                    | "java/lang/Cloneable"
            ) || class == INT_LINKED && matches!(owner, INT_SORTED | "java/util/SortedMap")
        }
        WEAK_MAP => matches!(owner, MAP | "java/util/AbstractMap"),
        HASHMAP | LINKEDMAP | IDENTITY_MAP => {
            matches!(
                owner,
                MAP | "java/util/AbstractMap" | "java/io/Serializable" | "java/lang/Cloneable"
            ) || class == LINKEDMAP && matches!(owner, HASHMAP | "java/util/SequencedMap")
        }
        KEY_SET => matches!(
            owner,
            SET | COLLECTION
                | ITERABLE
                | "java/util/concurrent/ConcurrentHashMap$CollectionView"
                | "java/io/Serializable"
        ),
        HASHSET | LINKEDSET => {
            matches!(
                owner,
                SET | COLLECTION
                    | ITERABLE
                    | "java/util/AbstractSet"
                    | "java/util/AbstractCollection"
                    | "java/io/Serializable"
                    | "java/lang/Cloneable"
            ) || class == LINKEDSET
                && matches!(
                    owner,
                    HASHSET | "java/util/SequencedSet" | "java/util/SequencedCollection"
                )
        }
        SET => matches!(owner, COLLECTION | ITERABLE),
        BUILDER => matches!(
            owner,
            SEQUENCE | "java/lang/Appendable" | "java/io/Serializable" | "java/lang/Comparable"
        ),
        LINKED_LIST => matches!(
            owner,
            LIST | COLLECTION
                | ITERABLE
                | deque::DEQUE
                | deque::QUEUE
                | "java/util/AbstractSequentialList"
                | "java/util/AbstractList"
                | "java/util/AbstractCollection"
                | "java/util/SequencedCollection"
                | "java/io/Serializable"
                | "java/lang/Cloneable"
        ),
        ENUM_MAP => matches!(
            owner,
            MAP | "java/util/AbstractMap" | "java/io/Serializable" | "java/lang/Cloneable"
        ),
        COW_LIST => matches!(
            owner,
            LIST | COLLECTION
                | ITERABLE
                | "java/util/RandomAccess"
                | "java/io/Serializable"
                | "java/lang/Cloneable"
                | "java/util/SequencedCollection"
        ),
        OBJECT_LIST
            if matches!(
                owner,
                "it/unimi/dsi/fastutil/objects/ObjectList"
                    | "it/unimi/dsi/fastutil/objects/ObjectCollection"
            ) =>
        {
            true
        }
        ARRAYLIST | OBJECT_LIST => matches!(
            owner,
            LIST | COLLECTION
                | ITERABLE
                | "java/util/RandomAccess"
                | "java/io/Serializable"
                | "java/lang/Cloneable"
                | "java/util/AbstractList"
                | "java/util/AbstractCollection"
        ),
        "com/google/common/collect/ImmutableList" => matches!(owner, LIST | COLLECTION | ITERABLE),
        LIST => matches!(owner, COLLECTION | ITERABLE),
        COLLECTION => owner == ITERABLE,
        _ if boxed_type(class).is_some() => {
            matches!(owner, "java/lang/Comparable" | "java/io/Serializable")
                || (owner == NUMBER
                    && !matches!(class, "java/lang/Character" | "java/lang/Boolean"))
        }
        _ => false,
    }
}

fn java_whitespace(c: char) -> bool {
    matches!(c, '\u{1c}'..='\u{1f}')
        || c.is_whitespace() && !matches!(c, '\u{85}' | '\u{a0}' | '\u{2007}' | '\u{202f}')
}
fn float_repr(n: f64, short: bool) -> String {
    if n.is_nan() {
        return "NaN".into();
    }
    if n == f64::INFINITY {
        return "Infinity".into();
    }
    if n == f64::NEG_INFINITY {
        return "-Infinity".into();
    }
    let scientific = n != 0.0 && !(0.001..10_000_000.).contains(&n.abs());
    let mut repr = if scientific {
        if short {
            format!("{:E}", n as f32)
        } else {
            format!("{n:E}")
        }
    } else if short {
        (n as f32).to_string()
    } else {
        n.to_string()
    };
    if !repr.contains('.') {
        let exponent = repr.find('E').unwrap_or(repr.len());
        repr.insert_str(exponent, ".0");
    }
    repr
}

fn scalar(v: Value, ty: Ty<'_>) -> Res<String> {
    Ok(match (ty, v) {
        (Ty::I(b'Z'), I(n)) => ((n & 1) != 0).to_string(),
        (Ty::I(b'C'), I(n)) => char::from_u32(n as u16 as u32)
            .ok_or("unpaired surrogate")?
            .to_string(),
        (Ty::I(_), I(n)) => n.to_string(),
        (Ty::J, J(n)) => n.to_string(),
        (Ty::F, F(n)) => float_repr(n as f64, true),
        (Ty::D, D(n)) => float_repr(n, false),
        _ => return Err("value not supported by string conversion".into()),
    })
}

pub(super) fn equal(heap: &Heap, x: Value, y: Value) -> Res<bool> {
    if x == y {
        return Ok(true);
    }
    if x == Null || y == Null || heap.identity_key(x) {
        return Ok(false);
    }
    if let Ok(s) = heap.text(x) {
        return Ok(heap.text(y).ok() == Some(s));
    }
    if let Ok(id) = heap.uuid_value(x) {
        if heap.class_of(y)? != uuid::UUID {
            return Ok(false);
        }
        return Ok(id == heap.uuid_value(y)?);
    }
    if let Ok(a) = heap.unbox(x) {
        if heap.class_of(x)? != heap.class_of(y)? {
            return Ok(false);
        }
        let b = heap.unbox(y)?;
        return Ok(match (a, b) {
            (F(a), F(b)) => a.to_bits() == b.to_bits() || a.is_nan() && b.is_nan(),
            (D(a), D(b)) => a.to_bits() == b.to_bits() || a.is_nan() && b.is_nan(),
            _ => a == b,
        });
    }
    // A user class may override equals; guessing identity would be incorrect.
    Err("object equality requires explicit implementation".into())
}
fn numeric(v: Value, to: Ty<'_>) -> Res<Value> {
    Ok(match to {
        Ty::I(_) => to.narrow(I(match v {
            I(n) => n,
            J(n) => n as i32,
            F(n) => n as i32,
            D(n) => n as i32,
            _ => return Err("number".into()),
        })),
        Ty::J => J(match v {
            I(n) => n.into(),
            J(n) => n,
            F(n) => n as i64,
            D(n) => n as i64,
            _ => return Err("number".into()),
        }),
        Ty::F => F(match v {
            I(n) => n as f32,
            J(n) => n as f32,
            F(n) => n,
            D(n) => n as f32,
            _ => return Err("number".into()),
        }),
        Ty::D => D(match v {
            I(n) => n as f64,
            J(n) => n as f64,
            F(n) => n as f64,
            D(n) => n,
            _ => return Err("number".into()),
        }),
        _ => return Err("numeric result class".into()),
    })
}
impl Heap {
    /// As Session::box_value, for a typed value returned from a host callback.
    pub fn box_value(&mut self, owner: &str, v: Value) -> Res<Value> {
        let ty = boxed_type(owner).ok_or("unsupported box")?;
        self.boxed(owner, ty.narrow(v.checked(ty.kind())?))
    }
}
impl Session<'_> {
    /// Explicit helper for invoking an erased functional interface, for
    /// example s.box_value("java/lang/Float", Value::F(0.5)).
    pub fn box_value(&mut self, owner: &str, v: Value) -> Res<Value> {
        self.heap.box_value(owner, v)
    }
    pub fn unbox(&self, v: Value) -> Res<Value> {
        self.heap.unbox(v)
    }
    pub fn list(&self, v: Value) -> Res<&[Value]> {
        self.heap.list(v)
    }
    /// Session-local mutable ArrayList for a host-supplied method argument.
    pub fn new_list(&mut self) -> Res<Value> {
        self.heap.new_list()
    }
    pub fn new_set(&mut self, linked: bool) -> Res<Value> {
        self.heap.new_set(linked)
    }
    pub fn new_map(&mut self, linked: bool) -> Res<Value> {
        self.heap.new_map(linked)
    }
    pub(super) fn repr(&self, v: Value, t: Ty<'_>) -> Res<String> {
        match v {
            Null => Ok("null".into()),
            Value::Ref(_) => {
                if let Ok(text) = self.heap.text(v) {
                    return Ok(text.to_owned());
                }
                if let Ok(id) = self.heap.uuid_value(v) {
                    return Ok(uuid::show(id));
                }
                if let Ok(chars) = self.heap.built(v) {
                    return String::from_utf16(chars).map_err(|_| "unpaired surrogate".into());
                }
                let class = self.heap.class_of(v)?;
                let ty = boxed_type(class).ok_or("unknown toString() object")?;
                scalar(self.heap.unbox(v)?, ty)
            }
            _ => scalar(v, t),
        }
    }
    pub(super) fn charge(&mut self, size: usize) -> Res<()> {
        let units = (size / 16) as u32;
        if self.fuel - self.steps < units {
            return Err("insufficient library fuel".into());
        }
        self.steps += units;
        Ok(())
    }
    fn builder_call(
        &mut self,
        m: Member<'_>,
        v: Value,
        args: &[Value],
    ) -> Res<Option<Option<Value>>> {
        let out = match (m.name, m.desc, args) {
            ("<init>", "()V", []) => None,
            ("<init>", "(I)V", [I(size)]) if (0..=65536).contains(size) => None,
            ("<init>", "(Ljava/lang/String;)V" | "(Ljava/lang/CharSequence;)V", [x]) => {
                x.reference()?;
                let begin = self.repr(*x, Ty::R(SEQUENCE))?;
                self.heap
                    .append_builder(v, &begin.encode_utf16().collect::<Vec<_>>())?;
                None
            }
            ("length", "()I", []) => Some(I(self.heap.built(v)?.len() as i32)),
            ("charAt", "(I)C", [I(i)]) => Some(I(*self
                .heap
                .built(v)?
                .get(*i as usize)
                .ok_or("builder char index")?
                as i32)),
            ("setLength", "(I)V", [I(n)]) => {
                self.heap.resize_builder(v, *n as usize)?;
                None
            }
            ("toString", "()Ljava/lang/String;", []) => {
                let out =
                    String::from_utf16(self.heap.built(v)?).map_err(|_| "unpaired surrogate")?;
                Some(self.heap.string(&out)?)
            }
            ("append", _, [arg]) => {
                let sig = Sig::parse(m.desc)?;
                let ty = sig.args[0];
                if sig.result != Some(Ty::R(BUILDER))
                    || !matches!(
                        ty,
                        Ty::I(b'Z' | b'C' | b'I')
                            | Ty::F
                            | Ty::D
                            | Ty::J
                            | Ty::R(OBJECT | SEQUENCE | STRING)
                    )
                {
                    return Ok(None);
                }
                if ty == Ty::I(b'C') {
                    self.heap.append_builder(v, &[arg.int()? as u16])?;
                } else {
                    let text = self.repr(*arg, ty)?;
                    self.heap
                        .append_builder(v, &text.encode_utf16().collect::<Vec<_>>())?;
                }
                Some(v)
            }
            _ => return Ok(None),
        };
        Ok(Some(out))
    }
    fn string_call(&mut self, m: Member<'_>, v: Value, args: &[Value]) -> Res<Option<Value>> {
        let text = self.heap.text(v)?;
        Ok(Some(match (m.name, m.desc, args) {
            ("toString", "()Ljava/lang/String;", []) => v,
            ("toLowerCase" | "toUpperCase", "()Ljava/lang/String;", []) => {
                let value = if m.name == "toLowerCase" {
                    text.to_lowercase()
                } else {
                    text.to_uppercase()
                };
                if value == text {
                    v
                } else {
                    self.heap.string(&value)?
                }
            }
            ("isBlank", "()Z", []) => I(text.chars().all(java_whitespace) as i32),
            ("isEmpty", "()Z", []) => I(text.is_empty() as i32),
            ("toLowerCase" | "toUpperCase", "(Ljava/util/Locale;)Ljava/lang/String;", [locale]) => {
                let value = if m.name == "toLowerCase" {
                    text.to_lowercase()
                } else {
                    text.to_uppercase()
                };
                let unchanged = text == value;
                if self.heap.root_locale()? != *locale {
                    return Err("only Locale.ROOT is supported".into());
                }
                if unchanged {
                    v
                } else {
                    self.heap.string(&value)?
                }
            }
            (
                "replace",
                "(Ljava/lang/CharSequence;Ljava/lang/CharSequence;)Ljava/lang/String;",
                [from, to],
            ) => {
                from.reference()?;
                to.reference()?;
                let old = self.repr(*from, Ty::R(SEQUENCE))?;
                let new = self.repr(*to, Ty::R(SEQUENCE))?;
                if old.is_empty() && !new.is_empty() && text.chars().any(|c| c as u32 > 65535) {
                    return Err("replacement splits surrogate pair".into());
                }
                let count = text.matches(old.as_str()).count();
                if text.len() - old.len() * count + new.len() * count > 4096 {
                    return Err("replace result limit".into());
                }
                if count == 0 {
                    v
                } else {
                    let replaced = text.replace(&old, &new);
                    self.heap.string(&replaced)?
                }
            }
            ("replace", "(CC)Ljava/lang/String;", [I(from), I(to)]) => {
                if from == to {
                    return Ok(Some(v));
                }
                let mut chars: Vec<_> = text.encode_utf16().collect();
                let mut changed = false;
                for unit in &mut chars {
                    if *unit == *from as u16 {
                        *unit = *to as u16;
                        changed = true;
                    }
                }
                if !changed {
                    v
                } else {
                    let replaced = String::from_utf16(&chars).map_err(|_| "unpaired surrogate")?;
                    self.heap.string(&replaced)?
                }
            }
            ("indexOf" | "lastIndexOf", "(Ljava/lang/String;)I", [needle]) => {
                let needle = self.heap.text(*needle)?;
                let pos = if m.name == "lastIndexOf" {
                    text.rfind(needle)
                } else {
                    text.find(needle)
                };
                I(pos.map_or(-1, |i| text[..i].encode_utf16().count() as i32))
            }
            ("substring", "(I)Ljava/lang/String;", [I(start)])
            | ("substring", "(II)Ljava/lang/String;", [I(start), _]) => {
                let chars: Vec<_> = text.encode_utf16().collect();
                let end = if args.len() == 1 {
                    chars.len()
                } else {
                    args[1].int()? as usize
                };
                if *start == 0 && end == chars.len() {
                    return Ok(Some(v));
                }
                let part = chars
                    .get(*start as usize..end)
                    .ok_or("bad substring range")?;
                let s = String::from_utf16(part)
                    .map_err(|_| "substring contains unpaired surrogate")?;
                self.heap.string(&s)?
            }
            ("concat", "(Ljava/lang/String;)Ljava/lang/String;", [x]) => {
                let t = self.heap.text(*x)?;
                if t.is_empty() {
                    v
                } else {
                    let s = format!("{text}{t}");
                    self.heap.string(&s)?
                }
            }
            ("startsWith", "(Ljava/lang/String;)Z", [x]) => {
                I(text.starts_with(self.heap.text(*x)?) as i32)
            }
            ("endsWith", "(Ljava/lang/String;)Z", [x]) => {
                I(text.ends_with(self.heap.text(*x)?) as i32)
            }
            ("contains", "(Ljava/lang/CharSequence;)Z", [x]) => {
                I(text.contains(self.heap.text(*x)?) as i32)
            }
            ("indexOf", "(I)I", [I(n)]) | ("lastIndexOf", "(I)I", [I(n)]) => {
                if !(0..=65535).contains(n) {
                    return Err("only a single UTF-16 code unit is supported".into());
                }
                let mut hits = text
                    .encode_utf16()
                    .enumerate()
                    .filter(|(_, c)| *c == *n as u16);
                let found = if m.name == "indexOf" {
                    hits.next()
                } else {
                    hits.last()
                };
                I(found.map_or(-1, |(i, _)| i as i32))
            }
            ("trim" | "strip" | "stripLeading" | "stripTrailing", "()Ljava/lang/String;", []) => {
                let trimmed = match m.name {
                    "trim" => text.trim_matches(|c: char| c <= '\u{20}'),
                    "stripLeading" => text.trim_start_matches(java_whitespace),
                    "stripTrailing" => text.trim_end_matches(java_whitespace),
                    _ => text.trim_matches(java_whitespace),
                };
                if trimmed.len() == text.len() {
                    v
                } else {
                    let owned = trimmed.to_owned();
                    self.heap.string(&owned)?
                }
            }
            _ => return Ok(None),
        }))
    }
    fn boxes(&mut self, m: Member<'_>, recv: Option<Value>, args: &[Value]) -> Res<Option<Value>> {
        let Some(v) = recv else {
            if let Some(ty) = boxed_type(m.owner) {
                let sig = Sig::parse(m.desc)?;
                if let [a] = args
                    && sig.args == [ty]
                {
                    if m.name == "valueOf" && sig.result == Some(Ty::R(m.owner)) {
                        return Ok(Some(self.box_value(m.owner, *a)?));
                    }
                    if m.name == "toString" && sig.result == Some(Ty::R(STRING)) {
                        return Ok(Some(self.heap.string(&self.repr(*a, ty)?)?));
                    }
                }
            }
            return Ok(None);
        };
        let Ok(value) = self.heap.unbox(v) else {
            return Ok(None);
        };
        let name = self.heap.class_of(v)?;
        let from = boxed_type(name).ok_or("box type")?;
        if m.name == "toString" && m.desc == "()Ljava/lang/String;" {
            return Ok(Some(self.heap.string(&scalar(value, from)?)?));
        }
        if m.name == "equals" && m.desc == "(Ljava/lang/Object;)Z" {
            return Ok(Some(I(equal(&self.heap, v, args[0])? as i32)));
        }
        if args.is_empty() && (m.owner == NUMBER || m.owner == name) {
            for (target, descriptor, method) in BOXES {
                if m.name != method || !m.desc.starts_with("()") || &m.desc[2..] != descriptor {
                    continue;
                }
                if name == target {
                    return Ok(Some(value));
                }
                if inherits(name, NUMBER) && inherits(target, NUMBER) {
                    return Ok(Some(numeric(value, Ty::parse(descriptor)?)?));
                }
            }
        }
        Ok(None)
    }
    pub(super) fn library_call(
        &mut self,
        host: &mut dyn Host,
        m: Member<'_>,
        recv: Option<Value>,
        args: &[Value],
    ) -> Res<Option<Option<Value>>> {
        if let Some(v) = recv
            && self.heap.id(v).is_ok()
        {
            return Ok(None);
        }
        if self.vm.guest_utilities
            && (m.owner == primitives20::ENUM_SET
                || recv.is_some_and(|v| {
                    self.heap
                        .class_of(v)
                        .is_ok_and(|t| t == primitives20::ENUM_SET || primitives20::handled(t))
                }))
            && let Some(result) = self.primitive_call(host, m, recv, args)?
        {
            return Ok(Some(result));
        }
        if (m.owner == uuid::UUID
            || recv.is_some_and(|v| self.heap.class_of(v).is_ok_and(|c| c == uuid::UUID)))
            && let Some(result) = self.uuid_call(m, recv, args)?
        {
            return Ok(Some(result));
        }
        if let Some(v) = recv
            && self.heap.class_of(v).is_ok_and(atomic_class)
            && let Some(result) = self.atomic_call(m, v, args)?
        {
            return Ok(Some(result));
        }
        if (matches!(
            m.owner,
            crate::pattern::PATTERN | crate::pattern::MATCHER | "java/util/regex/MatchResult"
        ) || m.owner == STRING && matches!(m.name, "matches" | "replaceAll" | "replaceFirst"))
            && let Some(result) = self.regex_call(m, recv, args)?
        {
            return Ok(Some(result));
        }
        if m.owner == optional::OPTIONAL {
            return self.optional_call(host, m, recv, args);
        }
        if m.owner == CONCURRENT && m.name == "newKeySet" && recv.is_none() {
            match (m.desc, args) {
                ("()Ljava/util/concurrent/ConcurrentHashMap$KeySetView;", []) => {}
                ("(I)Ljava/util/concurrent/ConcurrentHashMap$KeySetView;", [I(n)]) => {
                    if *n < 0 {
                        return self.raise("java/lang/IllegalArgumentException");
                    }
                }
                _ => return Err("unexpected key set signature".into()),
            }
            return Ok(Some(Some(self.heap.make_map(KEY_SET, true, true)?)));
        }
        if m.owner == "java/util/Comparator" {
            return self.comparator_call(host, m, recv, args);
        }
        if let Some(v) = recv
            && self.heap.deque_items(v).is_some()
            && let Some(result) = self.deque_call(m, v, args)?
        {
            return Ok(Some(result));
        }
        if matches!(m.owner, streams::INT_STREAM | streams::INT_OPTION) {
            return self.int_stream_call(host, m, recv, args);
        }
        if (m.owner == streams::STREAM
            || m.owner == "java/util/stream/Collectors"
            || m.name == "stream")
            && let Some(out) = self.stream_call(host, m, recv, args)?
        {
            return Ok(Some(out));
        }
        if let Some(out) = self.collection_ext(host, m, recv, args)? {
            return Ok(Some(out));
        }
        if let Some(v) = recv
            && matches!(m.owner, BUILDER | SEQUENCE | OBJECT)
            && self.heap.built(v).is_ok()
        {
            return self.builder_call(m, v, args);
        }
        if let Some(v) = recv
            && m.owner == "java/util/Map$Entry"
            && m.desc == "()Ljava/lang/Object;"
            && matches!(m.name, "getKey" | "getValue")
        {
            let (key, value) = self.heap.entry(v)?;
            return Ok(Some(Some(if m.name == "getKey" { key } else { value })));
        }
        if let Some(v) = recv
            && matches!(m.owner, SET | COLLECTION | ITERABLE)
            && let Some((source, mode)) = self.heap.view_source(v)
        {
            let count = self.heap.rows(source)?.len();
            return match (m.name, m.desc) {
                ("contains", "(Ljava/lang/Object;)Z") if args.len() == 1 => {
                    let needle = args[0];
                    let found = match mode {
                        2 | 3 => self.map_position(source, needle)?.1.is_some(),
                        1 | 4 => {
                            self.charge(count)?;
                            let mut found = false;
                            for &(_, val) in self.heap.rows(source)? {
                                if equal(&self.heap, needle, val)? {
                                    found = true;
                                    break;
                                }
                            }
                            found
                        }
                        0 => {
                            if let Ok((k, x)) = self.heap.entry(needle) {
                                if let Some(val) = self.map_position(source, k)?.1 {
                                    equal(&self.heap, x, val)?
                                } else {
                                    false
                                }
                            } else {
                                false
                            }
                        }
                        _ => return Err("unknown map view".into()),
                    };
                    Ok(Some(Some(I(found as i32))))
                }
                ("add" | "remove", "(Ljava/lang/Object;)Z") if mode == 3 && args.len() == 1 => {
                    let key = args[0];
                    if key == Null && self.heap.class_of(source)? == CONCURRENT {
                        return self.raise(optional::NPE);
                    }
                    let (at, old) = self.map_position(source, key)?;
                    let add = m.name == "add";
                    if add {
                        let yes = self.heap.boxed("java/lang/Boolean", I(1))?;
                        self.heap.map_edit(source, at, Some((key, yes)))?;
                    } else if old.is_some() {
                        self.heap.map_edit(source, at, None)?;
                    }
                    Ok(Some(Some(I((add == old.is_none()) as i32))))
                }
                ("clear", "()V") if mode == 3 => {
                    self.charge(count)?;
                    self.heap.map_version(source, true)?;
                    for i in (0..count).rev() {
                        self.heap.map_edit(source, i, None)?;
                    }
                    Ok(Some(None))
                }
                ("size", "()I") => Ok(Some(Some(I(count as i32)))),
                ("isEmpty", "()Z") => Ok(Some(Some(I((count == 0) as i32)))),
                ("iterator", "()Ljava/util/Iterator;") => Ok(Some(Some(self.heap.iterator(v)?))),
                _ => Ok(None),
            };
        }
        if let Some(v) = recv
            && self.heap.rows(v).is_ok()
        {
            return self.map_call(host, m, v, args);
        }
        if let Some(out) = self.array_library(host, m, recv, args)? {
            return Ok(Some(out));
        }
        if let Some(out) = self.string_extension(m, recv, args)? {
            return Ok(Some(out));
        }
        if recv.is_none() && m.owner == STRING && m.name == "valueOf" && args.len() == 1 {
            let sig = Sig::parse(m.desc)?;
            if sig.result == Some(Ty::R(STRING))
                && matches!(
                    sig.args[0],
                    Ty::I(_) | Ty::J | Ty::F | Ty::D | Ty::R(OBJECT)
                )
            {
                if self.heap.text(args[0]).is_ok() {
                    return Ok(Some(Some(args[0])));
                }
                let text = self.repr(args[0], sig.args[0])?;
                return Ok(Some(Some(self.heap.string(&text)?)));
            }
        }
        if let Some(v) = recv
            && m.owner == STRING
            && let Some(x) = self.string_call(m, v, args)?
        {
            return Ok(Some(Some(x)));
        }
        if let Some(v) = self.boxes(m, recv, args)? {
            return Ok(Some(Some(v)));
        }
        if recv.is_none() {
            if m.owner == "java/util/Objects" {
                match (m.name, m.desc, args) {
                    ("requireNonNull", "(Ljava/lang/Object;)Ljava/lang/Object;", [v])
                    | (
                        "requireNonNull",
                        "(Ljava/lang/Object;Ljava/lang/String;)Ljava/lang/Object;",
                        [v, _],
                    ) => {
                        v.reference()?;
                        return Ok(Some(Some(*v)));
                    }
                    ("equals", "(Ljava/lang/Object;Ljava/lang/Object;)Z", [a, b]) => {
                        return Ok(Some(Some(I(equal(&self.heap, *a, *b)? as i32))));
                    }
                    _ => {}
                }
            }
            match (m.owner, m.name, m.desc, args) {
                (
                    "java/util/Collections",
                    "newSetFromMap",
                    "(Ljava/util/Map;)Ljava/util/Set;",
                    [backing],
                ) => {
                    if *backing == Null {
                        return self.raise(optional::NPE);
                    }
                    if !self.heap.rows(*backing)?.is_empty() {
                        return self.raise("java/lang/IllegalArgumentException");
                    }
                    return Ok(Some(Some(self.heap.view(*backing, 3)?)));
                }
                (MAP, "copyOf", "(Ljava/util/Map;)Ljava/util/Map;", [src]) => {
                    if *src == Null {
                        return self.raise(optional::NPE);
                    }
                    let n = self.heap.rows(*src)?.len();
                    self.charge(n)?;
                    let map = self.heap.make_map(MAP, true, true)?;
                    for i in 0..n {
                        let (key, value) = self.heap.rows(*src)?[i];
                        if key == Null || value == Null {
                            return self.raise(optional::NPE);
                        }
                        let (pos, old) = self.map_position(map, key)?;
                        if old.is_some() {
                            return self.raise("java/lang/IllegalArgumentException");
                        }
                        self.heap.map_edit(map, pos, Some((key, value)))?;
                    }
                    self.heap.freeze_map(map)?;
                    return Ok(Some(Some(map)));
                }
                (MAP, "ofEntries", "([Ljava/util/Map$Entry;)Ljava/util/Map;", [entries]) => {
                    if *entries == Null {
                        return self.raise(optional::NPE);
                    }
                    let n = self.heap.elements(*entries)?.len();
                    self.charge(n)?;
                    let map = self.heap.make_map(MAP, true, true)?;
                    for i in 0..n {
                        let entry = self.heap.elements(*entries)?[i];
                        if entry == Null {
                            return self.raise(optional::NPE);
                        }
                        let (key, value) = self.heap.entry(entry)?;
                        if key == Null || value == Null {
                            return self.raise(optional::NPE);
                        }
                        let (pos, old) = self.map_position(map, key)?;
                        if old.is_some() {
                            return self.raise("java/lang/IllegalArgumentException");
                        }
                        self.heap.map_edit(map, pos, Some((key, value)))?;
                    }
                    self.heap.freeze_map(map)?;
                    return Ok(Some(Some(map)));
                }
                (MAP, "of", _, _) | (SET, "of", _, _) => {
                    let sig = Sig::parse(m.desc)?;
                    let width = if m.owner == SET { 1 } else { 2 };
                    if !args.len().is_multiple_of(width)
                        || args.len() > width * 10
                        || !sig.args.iter().all(|t| *t == Ty::R(OBJECT))
                        || sig.result != Some(Ty::R(m.owner))
                        || args.contains(&Null)
                    {
                        return Err("unsupported factory signature or null".into());
                    }
                    let x = self.heap.make_map(m.owner, true, true)?;
                    for pair in args.chunks_exact(width) {
                        let (pos, old) = self.map_position(x, pair[0])?;
                        if old.is_some() {
                            return Err("duplicate key".into());
                        }
                        self.heap
                            .map_edit(x, pos, Some((pair[0], pair[width - 1])))?;
                    }
                    self.heap.freeze_map(x)?;
                    return Ok(Some(Some(x)));
                }
                ("java/util/Collections", "emptyMap", "()Ljava/util/Map;", []) => {
                    return Ok(Some(Some(self.heap.make_map(MAP, false, true)?)));
                }
                ("java/util/Collections", "emptySet", "()Ljava/util/Set;", []) => {
                    return Ok(Some(Some(self.heap.make_map(SET, false, true)?)));
                }
                ("java/util/Collections", "emptyList", "()Ljava/util/List;", []) => {
                    return Ok(Some(Some(self.heap.make_list(vec![], false, true)?)));
                }
                (
                    "java/util/Collections",
                    "singletonList",
                    "(Ljava/lang/Object;)Ljava/util/List;",
                    [v],
                ) => return Ok(Some(Some(self.heap.make_list(vec![*v], false, true)?))),
                (LIST, "of", _, _) => {
                    let sig = Sig::parse(m.desc)?;
                    let items = if sig.args == [Ty::R("[Ljava/lang/Object;")] {
                        self.heap.elements(args[0])?.to_vec()
                    } else if sig.args.len() <= 10 && sig.args.iter().all(|t| *t == Ty::R(OBJECT)) {
                        args.to_vec()
                    } else {
                        return Err("unsupported List.of signature".into());
                    };
                    if sig.result != Some(Ty::R(LIST)) || items.contains(&Null) {
                        return Err("List.of null or result mismatch".into());
                    }
                    return Ok(Some(Some(self.heap.make_list(items, false, true)?)));
                }
                _ => {}
            }
            return Ok(None);
        }
        let v = recv.ok_or("missing receiver")?;
        if m.owner == "java/util/Iterator" {
            return match (m.name, m.desc) {
                ("hasNext", "()Z") => {
                    Ok(Some(Some(I(self.heap.advance(v, false)?.is_some() as i32))))
                }
                ("next", "()Ljava/lang/Object;") => {
                    Ok(Some(Some(match self.heap.advance(v, true)? {
                        Some(x) => x,
                        None => return self.raise(optional::ABSENT),
                    })))
                }
                ("remove", "()V") => {
                    if let Some(cost) = self.heap.iterator_remove(v)? {
                        self.charge(cost)?;
                        Ok(Some(None))
                    } else {
                        self.raise(optional::STATE)
                    }
                }
                _ => Ok(None),
            };
        }
        if self.heap.class_of(v)? == LINKED_LIST
            && self.heap.list(v).is_ok()
            && matches!(
                m.owner,
                LINKED_LIST
                    | LIST
                    | COLLECTION
                    | ITERABLE
                    | deque::DEQUE
                    | deque::QUEUE
                    | "java/util/SequencedCollection"
            )
        {
            if let Some(result) = self.linked_call(m, v, args)? {
                return Ok(Some(result));
            }
            return self.list_call(host, m, v, args);
        }
        if !matches!(
            m.owner,
            ARRAYLIST
                | OBJECT_LIST
                | COW_LIST
                | LIST
                | COLLECTION
                | ITERABLE
                | "it/unimi/dsi/fastutil/objects/ObjectList"
                | "it/unimi/dsi/fastutil/objects/ObjectCollection"
        ) || self.heap.list(v).is_err()
        {
            return Ok(None);
        }
        self.list_call(host, m, v, args)
    }
    fn list_call(
        &mut self,
        host: &mut dyn Host,
        m: Member<'_>,
        v: Value,
        args: &[Value],
    ) -> Res<Option<Option<Value>>> {
        let n = self.heap.list(v)?.len();
        let result = match (m.name, m.desc, args) {
            ("<init>", "()V", []) if matches!(m.owner, ARRAYLIST | COW_LIST | OBJECT_LIST) => None,
            ("<init>", "(I)V", [I(size)])
                if matches!(m.owner, ARRAYLIST | OBJECT_LIST)
                    && (0..=super::super::MAX_ARRAY_LEN as i32).contains(size) =>
            {
                None
            }
            ("size", "()I", []) => Some(I(n as i32)),
            ("isEmpty", "()Z", []) => Some(I((n == 0) as i32)),
            ("get", "(I)Ljava/lang/Object;", [I(i)]) => {
                Some(*self.heap.list(v)?.get(*i as usize).ok_or("list index")?)
            }
            ("set", "(ILjava/lang/Object;)Ljava/lang/Object;", [I(i), x]) => {
                if let Some(array) = self.heap.array_source(v) {
                    let name = self.class_of(array)?.to_owned();
                    let ty = Ty::parse(name.strip_prefix('[').ok_or("backing array type")?)?;
                    self.check(host, *x, ty)?;
                    let index = *i as usize;
                    let old = *self.heap.elements(array)?.get(index).ok_or("list index")?;
                    self.heap.write_array(array, index, *x)?;
                    Some(old)
                } else {
                    Some(self.heap.list_set(v, *i as usize, *x)?)
                }
            }
            ("add", "(Ljava/lang/Object;)Z", [x]) => {
                self.heap.list_add(v, n, *x)?;
                Some(I(1))
            }
            ("add", "(ILjava/lang/Object;)V", [I(i), x]) => {
                self.charge(n)?;
                self.heap.list_add(v, *i as usize, *x)?;
                None
            }
            ("remove", "(I)Ljava/lang/Object;", [I(i)]) => {
                self.charge(n)?;
                Some(self.heap.list_remove(v, *i as usize)?)
            }
            ("contains", "(Ljava/lang/Object;)Z", [x])
            | ("remove", "(Ljava/lang/Object;)Z", [x]) => {
                self.charge(n)?;
                let mut found = false;
                for i in 0..n {
                    if equal(&self.heap, *x, self.heap.list(v)?[i])? {
                        found = true;
                        if m.name == "remove" {
                            self.heap.list_remove(v, i)?;
                        }
                        break;
                    }
                }
                Some(I(found as i32))
            }
            ("iterator", "()Ljava/util/Iterator;", []) => Some(self.heap.iterator(v)?),
            ("clear", "()V", []) => {
                self.heap.list_clear(v)?;
                None
            }
            ("forEach", "(Ljava/util/function/Consumer;)V", [func])
            | ("removeIf", "(Ljava/util/function/Predicate;)Z", [func]) => {
                let remove = m.name == "removeIf";
                func.reference()?;
                let method = if remove {
                    Member {
                        owner: "java/util/function/Predicate",
                        name: "test",
                        desc: "(Ljava/lang/Object;)Z",
                    }
                } else {
                    Member {
                        owner: "java/util/function/Consumer",
                        name: "accept",
                        desc: "(Ljava/lang/Object;)V",
                    }
                };
                let version = self.heap.list_version(v)?;
                let mut indices = vec![];
                for i in 0..n {
                    let item = self.heap.list(v)?[i];
                    let result =
                        self.dispatch(host, method, Some(*func), &[item], Kind::Interface)?;
                    if self.heap.list_version(v)? != version {
                        return Err("list changed during callback".into());
                    }
                    if remove && result == Some(I(1)) {
                        indices.push(i)
                    }
                }
                for &i in indices.iter().rev() {
                    self.charge(n - i)?;
                    self.heap.list_remove(v, i)?;
                }
                if remove {
                    Some(I((!indices.is_empty()) as i32))
                } else {
                    None
                }
            }
            _ => return Ok(None),
        };
        Ok(Some(result))
    }
}

// No implicit callbacks for guest hashCode/equals. Supported key domains are
// disjoint and deterministic. No ordering guarantee is made for HashMap.
impl Session<'_> {
    fn map_put(&mut self, map: Value, at: usize, key: Value, value: Value) -> Res<()> {
        if matches!(self.heap.class_of(map)?, ENUM_MAP | primitives20::ENUM_SET)
            && at == self.heap.rows(map)?.len()
        {
            let order = self
                .enum_key_order(map, key)?
                .ok_or("invalid EnumMap key")?;
            self.charge(at)?;
            let mut index = 0;
            for &(other, _) in self.heap.rows(map)? {
                if self
                    .enum_key_order(map, other)?
                    .ok_or("invalid existing enum key")?
                    >= order
                {
                    break;
                }
                index += 1;
            }
            return self.heap.enum_insert(map, index, key, value);
        }
        self.heap.map_edit(map, at, Some((key, value)))
    }
    fn map_position(&mut self, v: Value, key: Value) -> Res<(usize, Option<Value>)> {
        if self.heap.class_of(v)? == ENUM_MAP && self.enum_key_order(v, key)?.is_none() {
            return Ok((self.heap.rows(v)?.len(), None));
        }
        if self.heap.class_of(v)? == IDENTITY_MAP {
            let count = self.heap.rows(v)?.len();
            self.charge(count)?;
            return Ok(self
                .heap
                .rows(v)?
                .iter()
                .enumerate()
                .find_map(|(i, &(k, val))| (k == key).then_some((i, Some(val))))
                .unwrap_or((count, None)));
        }
        // Equality for interned host identities is exact reference equality.
        // Large registration maps are append-heavy. Rebuild on every other
        // kind of change. Never apply this to ordered enum insertions.
        if self.vm.guest_utilities
            && self.heap.identity_key(key)
            && self.heap.class_of(v)? != ENUM_MAP
            && self.heap.rows(v)?.len() >= 16
        {
            let version = self.heap.map_version(v, false)?;
            let map = v.reference()?;
            let n = self.heap.rows(v)?.len();
            let start = match self.scoped.by_identity.get(&map) {
                Some((old, len, _)) if *old == version && *len == n => n,
                Some((old, len, _)) if old.checked_add(1) == Some(version) && *len + 1 == n => *len,
                _ => 0,
            };
            self.charge(1 + n - start)?;
            let (last, len, idx) = self.scoped.by_identity.entry(map).or_default();
            if start == 0 {
                idx.clear()
            }
            let rows = self.heap.rows(v)?;
            for (i, (k, _)) in rows.iter().enumerate().skip(start) {
                if let Value::Ref(r) = k {
                    idx.entry(*r).or_insert(i);
                }
            }
            *last = version;
            *len = n;
            if let Some(&i) = idx.get(&key.reference()?) {
                if rows[i].0 != key {
                    return Err("stale map index".into());
                }
                return Ok((i, Some(rows[i].1)));
            }
            return Ok((n, None));
        }
        let width = if key == Null
            || self.heap.unbox(key).is_ok()
            || self.heap.identity_key(key)
            || self.heap.uuid_value(key).is_ok()
        {
            1
        } else if let Ok(text) = self.heap.text(key) {
            1 + text.len() / 32
        } else {
            if self.vm.guest_utilities
                && self.heap.own(key)?
                && self
                    .vm
                    .class(self.heap.class_of(key)?)
                    .is_some_and(|c| c.parent() == Some("java/lang/Record"))
            {
                self.record_key_eq(key, key, 0)?;
                let n = self.heap.rows(v)?.len();
                for i in 0..n {
                    let (other, value) = self.heap.rows(v)?[i];
                    if self.record_key_eq(key, other, 0)? {
                        return Ok((i, Some(value)));
                    }
                }
                return Ok((n, None));
            }
            return Err(format!(
                "unsupported map key type {}",
                self.heap.class_of(key)?
            ));
        };
        let count = self.heap.rows(v)?.len();
        self.charge(count * width)?;
        for (i, &(existing, val)) in self.heap.rows(v)?.iter().enumerate() {
            if equal(&self.heap, key, existing)? {
                return Ok((i, Some(val)));
            }
        }
        Ok((count, None))
    }
    fn map_call(
        &mut self,
        host: &mut dyn Host,
        m: Member<'_>,
        v: Value,
        args: &[Value],
    ) -> Res<Option<Option<Value>>> {
        let set = matches!(self.heap.class_of(v)?, SET | HASHSET | LINKEDSET | KEY_SET)
            || primitives20::typed_set(self.heap.class_of(v)?);
        if set
            && !matches!(
                m.owner,
                SET | HASHSET | LINKEDSET | KEY_SET | COLLECTION | ITERABLE
            )
            || !set
                && !matches!(
                    m.owner,
                    MAP | HASHMAP
                        | LINKEDMAP
                        | ENUM_MAP
                        | IDENTITY_MAP
                        | CONCURRENT
                        | CONCURRENT_MAP
                        | WEAK_MAP
                        | INT_MAP
                        | INT_FN
                        | INT_OPEN
                        | INT_LINKED
                        | INT_SORTED
                )
        {
            return Ok(None);
        }
        let count = self.heap.rows(v)?.len();
        if matches!(self.heap.class_of(v)?, INT_OPEN | INT_LINKED) {
            let id = v.reference()?;
            let default = *self.scoped.int_defaults.get(&id).unwrap_or(&0);
            match (m.name, m.desc, args) {
                ("defaultReturnValue", "()I", []) => return Ok(Some(Some(I(default)))),
                ("defaultReturnValue", "(I)V", [I(x)]) => {
                    self.scoped.int_defaults.insert(id, *x);
                    return Ok(Some(None));
                }
                ("getInt" | "removeInt", "(Ljava/lang/Object;)I", [key]) => {
                    let (at, old) = self.map_position(v, *key)?;
                    let value = old
                        .map(|v| self.heap.unbox(v))
                        .transpose()?
                        .unwrap_or(I(default));
                    if old.is_some() && m.name == "removeInt" {
                        self.heap.map_edit(v, at, None)?;
                    }
                    return Ok(Some(Some(value)));
                }
                (
                    "put" | "putIfAbsent" | "getOrDefault" | "addTo",
                    "(Ljava/lang/Object;I)I",
                    [key, I(x)],
                ) => {
                    let (at, old) = self.map_position(v, *key)?;
                    let prev = if let Some(prev) = old {
                        self.heap.unbox(prev)?.int()?
                    } else if m.name == "getOrDefault" {
                        *x
                    } else {
                        default
                    };
                    if m.name != "getOrDefault" && (m.name != "putIfAbsent" || old.is_none()) {
                        let amount = if m.name == "addTo" {
                            prev.wrapping_add(*x)
                        } else {
                            *x
                        };
                        let boxed = self.heap.box_value("java/lang/Integer", I(amount))?;
                        self.map_put(v, at, *key, boxed)?;
                    }
                    return Ok(Some(Some(I(prev))));
                }
                (
                    "put" | "putIfAbsent",
                    "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
                    [_, x],
                ) if *x == Null || self.heap.class_of(*x)? != "java/lang/Integer" => {
                    return Err("Object2IntMap value must be Integer".into());
                }
                _ => {}
            }
        }
        let enum_map = self.heap.class_of(v)? == ENUM_MAP;
        if enum_map {
            match (m.name, m.desc, args) {
                ("<init>", "(Ljava/lang/Class;)V", [token]) => {
                    if *token == Null {
                        return self.raise(optional::NPE);
                    }
                    self.enum_map_init(v, *token)?;
                    return Ok(Some(None));
                }
                ("<init>", "(Ljava/util/Map;)V" | "(Ljava/util/EnumMap;)V", [src]) => {
                    if *src == Null {
                        return self.raise(optional::NPE);
                    }
                    self.enum_map_copy_domain(v, *src)?;
                }
                ("<init>", _, _) => return Err("unsupported EnumMap constructor".into()),
                ("put" | "putIfAbsent", _, [key, _]) if *key == Null => {
                    return self.raise(optional::NPE);
                }
                _ => {}
            }
        }
        if self.heap.class_of(v)? == KEY_SET
            && matches!(m.name, "contains" | "remove" | "add")
            && args.first() == Some(&Null)
        {
            return self.raise(optional::NPE);
        }
        let concurrent = self.heap.class_of(v)? == CONCURRENT;
        if concurrent
            && (matches!(m.name, "put" | "putIfAbsent" | "computeIfAbsent") && args.contains(&Null)
                || matches!(m.name, "get" | "containsKey" | "remove" | "getOrDefault")
                    && args.first() == Some(&Null))
        {
            return self.raise(optional::NPE);
        }
        let value = match (m.name, m.desc, args) {
            ("putAll" | "<init>", "(Ljava/util/Map;)V", [source])
            | ("<init>", "(Ljava/util/EnumMap;)V", [source])
                if !set && (m.desc != "(Ljava/util/EnumMap;)V" || enum_map) =>
            {
                if *source == Null {
                    return self.raise(optional::NPE);
                }
                self.heap.map_version(v, true)?;
                let rows = self.heap.rows(*source)?.to_vec();
                self.charge(rows.len())?;
                for (key, value) in rows {
                    if concurrent && (key == Null || value == Null) {
                        return self.raise(optional::NPE);
                    }
                    let (at, _) = self.map_position(v, key)?;
                    self.map_put(v, at, key, value)?;
                }
                None
            }
            ("<init>", "()V", []) => None,
            ("<init>", "(I)V", [I(size)]) if (0..=65536).contains(size) => None,
            ("<init>", "(IF)V", [I(size), F(factor)])
                if (0..=65536).contains(size) && *factor > 0. =>
            {
                None
            }
            ("size", "()I", []) => Some(I(count as i32)),
            ("isEmpty", "()Z", []) => Some(I((count == 0) as i32)),
            ("entrySet", "()Ljava/util/Set;", []) if !set => Some(self.heap.view(v, 0)?),
            ("values", "()Ljava/util/Collection;", []) if !set => Some(self.heap.view(v, 1)?),
            ("keySet", "()Ljava/util/Set;", []) if !set => Some(self.heap.view(v, 2)?),
            ("iterator", "()Ljava/util/Iterator;", []) if set => Some(self.heap.iterator(v)?),
            ("forEach", "(Ljava/util/function/BiConsumer;)V", [callback]) if !set => {
                if *callback == Null {
                    return self.raise(optional::NPE);
                }
                let version = self.heap.map_version(v, false)?;
                let consumer = Member {
                    owner: "java/util/function/BiConsumer",
                    name: "accept",
                    desc: "(Ljava/lang/Object;Ljava/lang/Object;)V",
                };
                for i in 0..count {
                    let (key, value) = self.heap.rows(v)?[i];
                    self.action(host, consumer, *callback, &[key, value])?;
                    if self.heap.map_version(v, false)? != version {
                        return Err("map changed during forEach".into());
                    }
                }
                None
            }
            ("clear", "()V", []) => {
                self.charge(count)?;
                self.heap.map_edit(v, usize::MAX, None)?;
                None
            }
            ("add", "(Ljava/lang/Object;)Z", [x]) if set => {
                self.heap.map_version(v, true)?;
                let (pos, old) = self.map_position(v, *x)?;
                if old.is_none() {
                    self.heap.map_edit(v, pos, Some((*x, *x)))?
                }
                Some(I(old.is_none() as i32))
            }
            ("contains" | "remove", "(Ljava/lang/Object;)Z", [x]) if set => {
                let remove = m.name == "remove";
                self.heap.map_version(v, remove)?;
                let (pos, old) = self.map_position(v, *x)?;
                if remove && old.is_some() {
                    self.heap.map_edit(v, pos, None)?
                }
                Some(I(old.is_some() as i32))
            }
            ("containsValue", "(Ljava/lang/Object;)Z", [x])
                if !set && self.heap.class_of(v)? == IDENTITY_MAP =>
            {
                self.charge(count)?;
                Some(I(self.heap.rows(v)?.iter().any(|r| r.1 == *x) as i32))
            }
            ("containsKey", "(Ljava/lang/Object;)Z", [key]) if !set => {
                Some(I(self.map_position(v, *key)?.1.is_some() as i32))
            }
            ("get" | "remove", "(Ljava/lang/Object;)Ljava/lang/Object;", [key]) if !set => {
                let remove = m.name == "remove";
                self.heap.map_version(v, remove)?;
                let (pos, old) = self.map_position(v, *key)?;
                if remove && old.is_some() {
                    self.heap.map_edit(v, pos, None)?
                }
                Some(old.unwrap_or(Null))
            }
            ("put", "(Ljava/lang/Enum;Ljava/lang/Object;)Ljava/lang/Object;", [key, val])
            | (
                "put" | "putIfAbsent" | "getOrDefault",
                "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
                [key, val],
            ) if !set
                && (m.desc != "(Ljava/lang/Enum;Ljava/lang/Object;)Ljava/lang/Object;"
                    || enum_map && m.owner == ENUM_MAP) =>
            {
                let write = m.name != "getOrDefault";
                self.heap.map_version(v, write)?;
                let (pos, old) = self.map_position(v, *key)?;
                if write && (m.name == "put" || old.is_none() || old == Some(Null)) {
                    self.map_put(v, pos, *key, *val)?
                }
                Some(old.unwrap_or(if write { Null } else { *val }))
            }
            (
                "computeIfAbsent",
                "(Ljava/lang/Object;Ljava/util/function/Function;)Ljava/lang/Object;",
                [key, callback],
            ) if !set => {
                callback.reference()?;
                let version = self.heap.map_version(v, true)?;
                let (pos, old) = self.map_position(v, *key)?;
                if let Some(value) = old
                    && value != Null
                {
                    Some(value)
                } else {
                    let method = Member {
                        owner: "java/util/function/Function",
                        name: "apply",
                        desc: "(Ljava/lang/Object;)Ljava/lang/Object;",
                    };
                    let value = self
                        .dispatch(host, method, Some(*callback), &[*key], Kind::Interface)?
                        .ok_or("map callback returned void")?;
                    if self.heap.map_version(v, true)? != version {
                        return Err("map changed during callback".into());
                    }
                    if value != Null {
                        self.map_put(v, pos, *key, value)?
                    }
                    Some(value)
                }
            }
            _ => return Ok(None),
        };
        Ok(Some(value))
    }
}
