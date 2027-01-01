//! Single-threaded value collections used by mod data and event callbacks.
//! All keys, iterators and defaults belong to one bounded guest heap.
use super::*;
const LONGS: &str = "it/unimi/dsi/fastutil/longs/";
const INTS: &str = "it/unimi/dsi/fastutil/ints/";
const OBJECTS: &str = "it/unimi/dsi/fastutil/objects/";
pub(super) const ENUM_SET: &str = "java/util/EnumSet";
#[derive(PartialEq, Eq, Clone, Copy)]
enum Shape {
    Map(char, char),
    Set(char),
    List(char),
}
fn shape(t: &str) -> Option<Shape> {
    use Shape::*;
    if let Some(name) = t.strip_prefix(LONGS) {
        return Some(match name {
            "LongOpenHashSet" | "LongLinkedOpenHashSet" => Set('J'),
            "LongArrayList" => List('J'),
            "Long2ObjectOpenHashMap" | "Long2ObjectLinkedOpenHashMap" => Map('J', 'L'),
            "Long2FloatOpenHashMap" => Map('J', 'F'),
            "Long2DoubleOpenHashMap" => Map('J', 'D'),
            "Long2ByteOpenHashMap" | "Long2ByteLinkedOpenHashMap" => Map('J', 'B'),
            "Long2LongOpenHashMap" | "Long2LongLinkedOpenHashMap" => Map('J', 'J'),
            "Long2IntOpenHashMap" | "Long2IntLinkedOpenHashMap" => Map('J', 'I'),
            _ => return None,
        });
    }
    if let Some(name) = t.strip_prefix(INTS) {
        return Some(match name {
            "IntOpenHashSet" | "IntLinkedOpenHashSet" => Set('I'),
            "IntArrayList" => List('I'),
            "Int2ObjectArrayMap" | "Int2ObjectOpenHashMap" | "Int2ObjectLinkedOpenHashMap" => {
                Map('I', 'L')
            }
            "Int2IntOpenHashMap" => Map('I', 'I'),
            _ => return None,
        });
    }
    if let Some(name) = t.strip_prefix(OBJECTS) {
        return Some(match name {
            "ObjectOpenHashSet" | "ObjectLinkedOpenHashSet" => Set('L'),
            "Object2ObjectArrayMap"
            | "Object2ObjectOpenHashMap"
            | "Object2ObjectLinkedOpenHashMap" => Map('L', 'L'),
            _ => return None,
        });
    }
    None
}
pub(super) fn typed_set(t: &str) -> bool {
    t == ENUM_SET || matches!(shape(t), Some(Shape::Set(_)))
}
pub(crate) fn specialized(t: &str) -> bool {
    shape(t).is_some()
}
pub(super) fn derives(t: &str, owner: &str) -> bool {
    if is_iterator(t) {
        return owner == "java/util/Iterator"
            || matches!(
                (short(t), short(owner)),
                ("IntListIterator", "IntIterator")
                    | ("LongListIterator", "LongIterator")
                    | ("ObjectBidirectionalIterator", "ObjectIterator")
            ) && owner.starts_with(FAST);
    }
    if is_entries(t) {
        return matches!(
            owner,
            SET | COLLECTION | ITERABLE | "it/unimi/dsi/fastutil/objects/ObjectSet"
        );
    }
    if t == "it/unimi/dsi/fastutil/longs/Long2LongMap$Entry" && owner == "java/util/Map$Entry" {
        return true;
    }
    if t == "it/unimi/dsi/fastutil/ints/Int2ObjectArrayMap"
        && owner == "it/unimi/dsi/fastutil/ints/Int2ObjectMap"
    {
        return true;
    }

    if t == ENUM_SET {
        return matches!(
            owner,
            SET | COLLECTION
                | ITERABLE
                | "java/util/AbstractSet"
                | "java/util/AbstractCollection"
                | "java/lang/Cloneable"
                | "java/io/Serializable"
        );
    }
    let Some(kind) = shape(t) else { return false };
    let (key, base) = match kind {
        Shape::List(key) => (key, LIST),
        Shape::Set(key) => (key, SET),
        Shape::Map(key, _) => (key, MAP),
    };
    if owner == base || (base != MAP && matches!(owner, COLLECTION | ITERABLE)) {
        return true;
    }
    let Some(name) = owner.strip_prefix(match key {
        'J' => LONGS,
        'I' => INTS,
        _ => OBJECTS,
    }) else {
        return false;
    };
    if base == MAP {
        let prefix = t
            .rsplit('/')
            .next()
            .unwrap()
            .trim_end_matches("OpenHashMap")
            .trim_end_matches("ArrayMap")
            .trim_end_matches("Linked");
        return ["Map", "Function"]
            .iter()
            .any(|s| name.strip_suffix(s) == Some(prefix))
            || (t.contains("LinkedOpenHashMap") && name.strip_suffix("SortedMap") == Some(prefix));
    }
    let ty = if key == 'J' {
        "Long"
    } else if key == 'I' {
        "Int"
    } else {
        "Object"
    };
    match name.strip_prefix(ty) {
        Some("Collection" | "Iterable") => true,
        Some("Set") => base == SET,
        Some("List" | "Stack") => base == LIST,
        _ => false,
    }
}
pub(crate) fn allocate(h: &mut Heap, t: &str) -> Res<Value> {
    if matches!(shape(t), Some(Shape::List(_))) {
        h.named_list(t, vec![], true, false)
    } else {
        h.make_map(t, true, false)
    }
}
const FAST: &str = "it/unimi/dsi/fastutil/";
fn short(t: &str) -> &str {
    t.rsplit('/').next().unwrap_or(t)
}
fn is_iterator(t: &str) -> bool {
    matches!(
        t,
        "it/unimi/dsi/fastutil/objects/ObjectIterator"
            | "it/unimi/dsi/fastutil/objects/ObjectBidirectionalIterator"
            | "it/unimi/dsi/fastutil/longs/LongIterator"
            | "it/unimi/dsi/fastutil/longs/LongListIterator"
            | "it/unimi/dsi/fastutil/ints/IntIterator"
            | "it/unimi/dsi/fastutil/ints/IntListIterator"
    )
}
fn is_entries(t: &str) -> bool {
    matches!(
        t,
        "it/unimi/dsi/fastutil/longs/Long2LongMap$FastEntrySet"
            | "it/unimi/dsi/fastutil/longs/Long2LongSortedMap$FastSortedEntrySet"
            | "it/unimi/dsi/fastutil/objects/ObjectSet"
            | "it/unimi/dsi/fastutil/ints/Int2ObjectMap$FastEntrySet"
            | "it/unimi/dsi/fastutil/longs/Long2ObjectMap$FastEntrySet"
            | "it/unimi/dsi/fastutil/longs/LongSet"
            | "it/unimi/dsi/fastutil/ints/IntSet"
    )
}
pub(super) fn handled(t: &str) -> bool {
    specialized(t)
        || is_iterator(t)
        || is_entries(t)
        || t == "it/unimi/dsi/fastutil/longs/Long2LongMap$Entry"
}
fn tagged(h: &mut Heap, t: char, v: Value) -> Res<Value> {
    match (t, v) {
        ('J', J(_)) => h.box_value("java/lang/Long", v),
        ('I', I(_)) => h.box_value("java/lang/Integer", v),
        ('F', F(_)) => h.box_value("java/lang/Float", v),
        ('D', D(_)) => h.box_value("java/lang/Double", v),
        ('B', I(x)) => h.box_value("java/lang/Byte", I(x as i8 as i32)),
        ('L', Null | Value::Ref(_)) => Ok(v),
        _ => Err("primitive collection type".into()),
    }
}
impl Session<'_> {
    pub(super) fn primitive_call(
        &mut self,
        host: &mut dyn Host,
        m: Member<'_>,
        recv: Option<Value>,
        a: &[Value],
    ) -> Res<Option<Option<Value>>> {
        if m.owner == ENUM_SET
            && m.name == "of"
            && recv.is_none()
            && (1..=5).contains(&a.len())
            && m.desc
                == format!(
                    "({})Ljava/util/EnumSet;",
                    "Ljava/lang/Enum;".repeat(a.len())
                )
        {
            if a.contains(&Null) {
                return self.raise(optional::NPE);
            }
            let name = self.heap.class_of(a[0])?.to_owned();
            let cls = self.heap.class_literal(&name)?;
            let s = self.heap.make_map(ENUM_SET, true, true)?;
            self.enum_map_init(s, cls)?;
            for e in a {
                if self.enum_key_order(s, *e)?.is_none() {
                    return Err("invalid EnumSet element".into());
                }
                let (at, old) = self.map_position(s, *e)?;
                if old.is_none() {
                    self.map_put(s, at, *e, *e)?;
                }
            }
            return Ok(Some(Some(s)));
        }
        let Some(v) = recv else { return Ok(None) };
        let name = self.heap.class_of(v)?.to_owned();
        if name == ENUM_SET {
            if let ("add", "(Ljava/lang/Object;)Z", [x]) = (m.name, m.desc, a) {
                if self.enum_key_order(v, *x)?.is_none() {
                    return Err("invalid EnumSet element".into());
                }
                let (at, old) = self.map_position(v, *x)?;
                if old.is_none() {
                    self.map_put(v, at, *x, *x)?
                }
                return Ok(Some(Some(I(old.is_none() as i32))));
            }
            return self.map_call(host, Member { owner: SET, ..m }, v, a);
        }
        if is_iterator(&name) {
            let item = match (m.name, m.desc, a) {
                ("hasNext", "()Z", []) => Some(I(self.heap.advance(v, false)?.is_some() as i32)),
                (
                    op @ ("next" | "nextLong" | "nextInt"),
                    "()Ljava/lang/Object;" | "()J" | "()I",
                    [],
                ) => {
                    let Some(next) = self.heap.advance(v, true)? else {
                        return self.raise(optional::ABSENT);
                    };
                    Some(if op == "next" {
                        next
                    } else {
                        self.heap.unbox(next)?
                    })
                }
                ("remove", "()V", []) => {
                    if let Some(cost) = self.heap.iterator_remove(v)? {
                        self.charge(cost)?;
                        None
                    } else {
                        return self.raise(optional::STATE);
                    }
                }
                _ => return Ok(None),
            };
            return Ok(Some(item));
        }
        if name == "it/unimi/dsi/fastutil/longs/Long2LongMap$Entry"
            && m.desc == "()J"
            && matches!(m.name, "getLongKey" | "getLongValue")
        {
            let (k, x) = self.heap.entry(v)?;
            return Ok(Some(Some(self.heap.unbox(if m.name == "getLongKey" {
                k
            } else {
                x
            })?)));
        }
        if matches!(m.name, "iterator" | "fastIterator")
            && a.is_empty()
            && let Some(t) = m.desc.strip_prefix("()L").and_then(|d| d.strip_suffix(';'))
            && (is_iterator(t) || t == "java/util/Iterator")
            && (is_entries(&name) || matches!(shape(&name), Some(Shape::Set(_) | Shape::List(_))))
        {
            return self.heap.specialized_cursor(v, t).map(|o| Some(Some(o)));
        }
        if is_entries(&name)
            && let Some((source, _)) = self.heap.view_source(v)
        {
            let len = self.heap.rows(source)?.len();
            return Ok(match (m.name, m.desc) {
                ("size", "()I") => Some(Some(I(len as i32))),
                ("isEmpty", "()Z") => Some(Some(I((len == 0) as i32))),
                _ => None,
            });
        }
        if matches!(shape(&name), Some(Shape::Map(_, _)))
            && a.is_empty()
            && let Some(t) = m.desc.strip_prefix("()L").and_then(|d| d.strip_suffix(';'))
            && is_entries(t)
        {
            let mode = match m.name {
                "keySet" => 2,
                "long2LongEntrySet" | "int2ObjectEntrySet" | "long2ObjectEntrySet" => 0,
                _ => return Ok(None),
            };
            return self
                .heap
                .specialized_view(v, mode, t)
                .map(|o| Some(Some(o)));
        }
        let Some(kind) = shape(&name) else {
            return Ok(None);
        };
        let mut standard = m;
        let result = match kind {
            Shape::List(t) => {
                standard.owner = LIST;
                let n = self.heap.list(v)?.len();
                match (m.name, m.desc, a) {
                    ("<init>", "()V", []) => None,
                    ("<init>", "(I)V", [I(size)]) if (0..=16384).contains(size) => None,
                    ("add", "(J)Z" | "(I)Z", [x]) => {
                        let boxed = tagged(&mut self.heap, t, *x)?;
                        self.heap.list_add(v, n, boxed)?;
                        Some(I(1))
                    }
                    ("getLong", "(I)J", [I(i)]) if t == 'J' => Some(
                        self.heap
                            .unbox(*self.heap.list(v)?.get(*i as usize).ok_or("list index")?)?,
                    ),
                    ("getInt", "(I)I", [I(i)]) if t == 'I' => Some(
                        self.heap
                            .unbox(*self.heap.list(v)?.get(*i as usize).ok_or("list index")?)?,
                    ),
                    _ => return self.list_call(host, standard, v, a),
                }
            }
            Shape::Set(t) => {
                standard.owner = SET;
                match (m.name, m.desc, a) {
                    (op @ ("add" | "rem" | "remove" | "contains"), "(J)Z" | "(I)Z", [key]) => {
                        let key = tagged(&mut self.heap, t, *key)?;
                        let (at, old) = self.map_position(v, key)?;
                        if op == "add" && old.is_none() {
                            self.map_put(v, at, key, key)?;
                        }
                        if matches!(op, "remove" | "rem") && old.is_some() {
                            self.heap.map_edit(v, at, None)?;
                        }
                        Some(I((if op == "add" {
                            old.is_none()
                        } else {
                            old.is_some()
                        }) as i32))
                    }
                    _ => return self.map_call(host, standard, v, a),
                }
            }
            Shape::Map(k, t) => {
                standard.owner = MAP;
                let default = *self
                    .scoped
                    .primitive_defaults
                    .get(&v.reference()?)
                    .unwrap_or(&match t {
                        'J' => J(0),
                        'D' => D(0.),
                        'F' => F(0.),
                        'L' => Null,
                        _ => I(0),
                    });
                let convert = |h: &Heap, x: Value| if t == 'L' { Ok(x) } else { h.unbox(x) };
                let ret = if t == 'L' {
                    "Ljava/lang/Object;".to_owned()
                } else {
                    t.to_string()
                };
                match (m.name, m.desc, a) {
                    ("defaultReturnValue", sig, [x]) if sig == format!("({ret})V") => {
                        self.scoped.primitive_defaults.insert(v.reference()?, *x);
                        None
                    }
                    ("defaultReturnValue", sig, []) if sig == format!("(){ret}") => Some(default),
                    (op @ ("get" | "remove" | "containsKey"), sig, [x])
                        if k != 'L'
                            && sig
                                == format!(
                                    "({k}){}",
                                    if op == "containsKey" { "Z" } else { &ret }
                                ) =>
                    {
                        let key = tagged(&mut self.heap, k, *x)?;
                        let (at, old) = self.map_position(v, key)?;
                        if op == "remove" && old.is_some() {
                            self.heap.map_edit(v, at, None)?;
                        }
                        if op == "containsKey" {
                            Some(I(old.is_some() as i32))
                        } else {
                            Some(
                                old.map(|x| convert(&self.heap, x))
                                    .transpose()?
                                    .unwrap_or(default),
                            )
                        }
                    }
                    (op @ ("put" | "putIfAbsent" | "getOrDefault"), sig, [x, y])
                        if k != 'L' && sig == format!("({k}{ret}){ret}") =>
                    {
                        let key = tagged(&mut self.heap, k, *x)?;
                        let (at, old) = self.map_position(v, key)?;
                        if op != "getOrDefault" && (op == "put" || old.is_none()) {
                            let value = tagged(&mut self.heap, t, *y)?;
                            self.map_put(v, at, key, value)?;
                        }
                        Some(
                            old.map(|x| convert(&self.heap, x))
                                .transpose()?
                                .unwrap_or(if op == "getOrDefault" { *y } else { default }),
                        )
                    }
                    _ => return self.map_call(host, standard, v, a),
                }
            }
        };
        Ok(Some(result))
    }
}
