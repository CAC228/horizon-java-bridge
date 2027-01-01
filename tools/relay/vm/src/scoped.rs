//! All state belongs to one bounded guest invocation. There is no native
//! thread creation, cross-session storage or access to the Rust call stack.
use super::*;
const WALKER: &str = "java/lang/StackWalker";
const OPTION: &str = "java/lang/StackWalker$Option";
pub(super) const READ_ONLY: &str = "java/util/Collections$UnmodifiableMap";
pub(super) const SYNC: &str = "java/util/Collections$SynchronizedMap";
const TL: &str = "java/lang/ThreadLocal";
const SUP: &str = "java/util/function/Supplier";
pub(super) const LAZY: &str = "net/neoforged/neoforge/common/util/Lazy";
#[derive(Default)]
pub(super) struct Scope<'a> {
    pub(super) frames: Vec<&'a str>,
    pub(super) services: BTreeMap<u32, Option<Value>>,
    pub(super) providers: Vec<(String, String, Option<Value>)>,
    deferred: BTreeMap<crate::Ref, Cell>,
    next: u32,
    maps: BTreeMap<crate::Ref, Value>,
    pub(super) by_identity: BTreeMap<crate::Ref, (u32, usize, BTreeMap<crate::Ref, usize>)>,
    events: BTreeMap<crate::Ref, ArrayEvent>,
    factories: BTreeMap<crate::Ref, (Value, Value)>,
    saved: BTreeMap<(crate::Ref, String), Option<Value>>,
    dirty: BTreeMap<crate::Ref, bool>,
    pub(super) primitive_defaults: BTreeMap<crate::Ref, Value>,
    pub(super) int_defaults: BTreeMap<crate::Ref, i32>,
}
struct ArrayEvent {
    ty: String,
    build: Value,
    entries: Vec<Value>,
    cached: Option<Value>,
    busy: bool,
}
struct Cell {
    init: Value,
    current: Option<Value>,
    busy: bool,
}
impl Session<'_> {
    /// Expose changes to the caller. A dirty in-memory record is not a disk write.
    pub fn dirty_records(&self) -> Vec<(String, Value)> {
        self.scoped
            .saved
            .iter()
            .filter_map(|((_, name), item)| {
                let record = (*item)?;
                self.scoped
                    .dirty
                    .get(&record.reference().ok()?)
                    .copied()
                    .unwrap_or(false)
                    .then_some((name.clone(), record))
            })
            .collect()
    }
    pub fn dirty_record_names(&self) -> Vec<String> {
        self.scoped
            .saved
            .iter()
            .filter_map(|((_, name), item)| {
                let key = item.as_ref()?.reference().ok()?;
                self.scoped
                    .dirty
                    .get(&key)
                    .copied()
                    .unwrap_or(false)
                    .then_some(name.clone())
            })
            .collect()
    }
    pub(super) fn private_sync_monitor(&self, v: Value) -> bool {
        self.vm.guest_utilities
            && self.heap.class_of(v).ok() == Some(SYNC)
            && v.reference()
                .is_ok_and(|r| self.scoped.maps.contains_key(&r))
    }
    pub(super) fn scoped_method(
        &mut self,
        host: &mut dyn Host,
        m: Member<'_>,
        recv: Option<Value>,
        args: &[Value],
    ) -> Res<Option<Option<Value>>> {
        if let Some(v) = self.service_method(host, m, recv, args)? {
            return Ok(Some(v));
        }
        if (m.owner, m.name, m.desc)
            == (
                "net/minecraft/world/level/chunk/LevelChunkSection",
                "maybeHas",
                "(Ljava/util/function/Predicate;)Z",
            )
            && let (Some(section), [predicate]) = (recv, args)
        {
            let rows = host.section_palette(&mut self.heap, section)?;
            if rows.is_empty() || rows.len() > 4096 {
                return Err("invalid palette".into());
            }
            for state in rows {
                let ok = self.dispatch(
                    host,
                    Member {
                        owner: "java/util/function/Predicate",
                        name: "test",
                        desc: "(Ljava/lang/Object;)Z",
                    },
                    Some(*predicate),
                    &[state],
                    Kind::Interface,
                )?;
                match ok {
                    Some(Value::I(1)) => return Ok(Some(Some(Value::I(1)))),
                    Some(Value::I(0)) => {}
                    _ => return Err("section predicate result".into()),
                }
            }
            return Ok(Some(Some(Value::I(0))));
        }
        const FACTORY: &str = "net/minecraft/world/level/saveddata/SavedData$Factory";
        const DATA: &str = "net/minecraft/world/level/saveddata/SavedData";
        const STORAGE: &str = "net/minecraft/world/level/storage/DimensionDataStorage";
        // Dirty flags belong to the same isolated storage as the factory.
        if let Some(record) = recv
            && matches!(m.name, "setDirty" | "isDirty")
            && self.instance(host, record, DATA)?
        {
            let slot = record.reference()?;
            match (m.name, m.desc, args) {
                ("setDirty", "()V", []) => {
                    self.scoped.dirty.insert(slot, true);
                    return Ok(Some(None));
                }
                ("setDirty", "(Z)V", [Value::I(b)]) => {
                    self.scoped.dirty.insert(slot, *b != 0);
                    return Ok(Some(None));
                }
                ("isDirty", "()Z", []) => {
                    return Ok(Some(Some(Value::I(
                        self.scoped.dirty.get(&slot).copied().unwrap_or(false) as i32,
                    ))));
                }
                _ => {}
            }
        }
        if m.owner == FACTORY
            && m.name == "<init>"
            && let Some(v) = recv
            && let (
                "(Ljava/util/function/Supplier;Ljava/util/function/BiFunction;)V",
                [construct, load],
            )
            | (
                "(Ljava/util/function/Supplier;Ljava/util/function/BiFunction;Lnet/minecraft/util/datafix/DataFixTypes;)V",
                [construct, load, Value::Null],
            ) = (m.desc, args)
        {
            if [*construct, *load].contains(&Value::Null) || self.scoped.factories.len() >= 32 {
                return Err("saved data factory".into());
            }
            self.scoped
                .factories
                .insert(v.reference()?, (*construct, *load));
            return Ok(Some(None));
        }
        if m.owner == DATA
            && m.name == "<init>"
            && m.desc == "()V"
            && recv.is_some()
            && args.is_empty()
        {
            return Ok(Some(None));
        }
        if m.owner == STORAGE
            && m.name == "computeIfAbsent"
            && m.desc
                == "(Lnet/minecraft/world/level/saveddata/SavedData$Factory;Ljava/lang/String;)Lnet/minecraft/world/level/saveddata/SavedData;"
            && let (Some(v), [factory, name]) = (recv, args)
        {
            let name = self.heap.text(*name)?;
            if self.scoped.saved.len() >= 32
                || name.is_empty()
                || name.len() > 96
                || !name
                    .bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_' || c == b'-')
            {
                return Err("invalid world key".into());
            }
            let key = (v.reference()?, name.to_owned());
            if let Some(record) = self.scoped.saved.get(&key) {
                return record
                    .map(|r| Some(Some(r)))
                    .ok_or("recursive world record".into());
            }
            if !host.missing_saved_record(name) {
                return Err("existing or unavailable world data".into());
            }
            let &(factory, load) = self
                .scoped
                .factories
                .get(&factory.reference()?)
                .ok_or("unbound record factory")?;
            self.scoped.saved.insert(key.clone(), None);
            let result = if let Some((tag, provider, expected)) =
                host.restored_record(&mut self.heap, &key.1)?
            {
                let data = self
                    .dispatch(
                        host,
                        Member {
                            owner: "java/util/function/BiFunction",
                            name: "apply",
                            desc: "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
                        },
                        Some(load),
                        &[tag, provider],
                        Kind::Interface,
                    )?
                    .ok_or("no loaded record")?;
                if self.heap.class_of(data)? != expected {
                    return Err("incompatible restored saved data class".into());
                }
                data
            } else {
                self.dispatch(
                    host,
                    Member {
                        owner: SUP,
                        name: "get",
                        desc: "()Ljava/lang/Object;",
                    },
                    Some(factory),
                    &[],
                    Kind::Interface,
                )?
                .ok_or("no saved data")?
            };
            if !self.instance(host, result, DATA)? {
                return Err("saved data type".into());
            }
            self.scoped.saved.insert(key, Some(result));
            return Ok(Some(Some(result)));
        }
        // Fabric array-backed events are implemented by the callback's own
        // invoker factory, including the zero-listener case. Never invent PASS.
        const EVENT: &str = "net/fabricmc/fabric/api/event/Event";
        if m.owner == "net/fabricmc/fabric/api/event/EventFactory"
            && m.name == "createArrayBacked"
            && m.desc
                == "(Ljava/lang/Class;Ljava/util/function/Function;)Lnet/fabricmc/fabric/api/event/Event;"
            && recv.is_none()
            && let [class, build] = args
        {
            let ty = self.heap.represented_type(*class)?.to_owned();
            if self.scoped.events.len() >= 32
                || *build == Value::Null
                || self.heap.is_primitive_type(*class)?
                || !self.vm.class(&ty).is_some_and(|c| c.is_interface())
            {
                return Err("unsupported event factory".into());
            }
            let event = self
                .heap
                .external(EVENT, 0xd300_0000 + self.scoped.events.len() as u32)?;
            self.scoped.events.insert(
                event.reference()?,
                ArrayEvent {
                    ty,
                    build: *build,
                    entries: Vec::new(),
                    cached: None,
                    busy: false,
                },
            );
            return Ok(Some(Some(event)));
        }
        if m.owner == EVENT
            && let Some(v) = recv
        {
            let key = v.reference()?;
            if let Some(evt) = self.scoped.events.get(&key) {
                if evt.busy {
                    return Err("recursive event factory".into());
                }
                match (m.name, m.desc, args) {
                    ("register", "(Ljava/lang/Object;)V", [entry]) => {
                        if *entry == Value::Null
                            || evt.entries.len() >= 128
                            || !self.instance(host, *entry, &evt.ty)?
                        {
                            return Err("unavailable event registration".into());
                        }
                        let evt = self.scoped.events.get_mut(&key).ok_or("lost event")?;
                        evt.entries.push(*entry);
                        evt.cached = None;
                        return Ok(Some(None));
                    }
                    ("invoker", "()Ljava/lang/Object;", []) => {
                        if let Some(value) = evt.cached {
                            return Ok(Some(Some(value)));
                        }
                        let ty = evt.ty.clone();
                        let build = evt.build;
                        let array = self.heap.array(&format!("[L{ty};"), &evt.entries)?;
                        self.scoped.events.get_mut(&key).ok_or("lost event")?.busy = true;
                        let invoke = self.dispatch(
                            host,
                            Member {
                                owner: "java/util/function/Function",
                                name: "apply",
                                desc: "(Ljava/lang/Object;)Ljava/lang/Object;",
                            },
                            Some(build),
                            &[array],
                            Kind::Interface,
                        );
                        self.scoped.events.get_mut(&key).ok_or("lost event")?.busy = false;
                        let out = invoke?.ok_or("event invoker")?;
                        if out == Value::Null || !self.instance(host, out, &ty)? {
                            return Err("event invoker type".into());
                        }
                        self.scoped.events.get_mut(&key).ok_or("lost event")?.cached = Some(out);
                        return Ok(Some(Some(out)));
                    }
                    _ => return Err("unsupported event method".into()),
                }
            }
        }
        // All guest sessions are exclusive. Keep wrapper identity separate
        // and dispatch operations (including writes) to the same backing map.
        if m.owner == "java/util/Collections"
            && matches!(m.name, "synchronizedMap" | "unmodifiableMap")
            && m.desc == "(Ljava/util/Map;)Ljava/util/Map;"
            && recv.is_none()
            && let [backing] = args
        {
            if !self.scoped.maps.contains_key(&backing.reference()?) {
                self.heap.rows(*backing)?;
            }
            if self.scoped.maps.len() >= 64 {
                return Err("synchronized map budget".into());
            }
            let wrapper = self.heap.external(
                if m.name == "synchronizedMap" {
                    SYNC
                } else {
                    READ_ONLY
                },
                0xd2000000 + self.scoped.maps.len() as u32,
            )?;
            self.scoped.maps.insert(wrapper.reference()?, *backing);
            return Ok(Some(Some(wrapper)));
        }
        if m.owner == "java/util/Map"
            && let Some(v) = recv
            && let Some(&backing) = self.scoped.maps.get(&v.reference()?)
        {
            if self.heap.class_of(v)? == READ_ONLY
                && m.name == "values"
                && m.desc == "()Ljava/util/Collection;"
                && args.is_empty()
            {
                let values = self
                    .heap
                    .rows(backing)?
                    .iter()
                    .map(|(_, value)| *value)
                    .collect::<Vec<_>>();
                self.charge(values.len() + 1)?;
                return self
                    .heap
                    .make_list(values, false, true)
                    .map(|v| Some(Some(v)));
            }
            if self.heap.class_of(v)? == READ_ONLY
                && !matches!(
                    m.name,
                    "isEmpty"
                        | "size"
                        | "get"
                        | "getOrDefault"
                        | "containsKey"
                        | "containsValue"
                        | "forEach"
                        | "equals"
                        | "hashCode"
                )
            {
                return Err("unavailable mutator or mutable view on a read-only map".into());
            }
            return self
                .dispatch(host, m, Some(backing), args, Kind::Interface)
                .map(Some);
        }
        if !matches!(m.owner, WALKER | TL | LAZY | SUP) {
            return Ok(None);
        }
        let result = match (m.owner, m.name, m.desc, recv, args) {
            (
                WALKER,
                "getInstance",
                "(Ljava/lang/StackWalker$Option;)Ljava/lang/StackWalker;",
                None,
                [option],
            ) => {
                if self.external_enum_value(OPTION, "RETAIN_CLASS_REFERENCE")? != Some(*option) {
                    return Err("unsupported stack option".into());
                }
                self.heap.external(WALKER, 0xd2000000)?
            }
            (WALKER, "getCallerClass", "()Ljava/lang/Class;", Some(w), [])
                if self.heap.id(w)? == 0xd2000000 =>
            {
                let name = *self
                    .scoped
                    .frames
                    .iter()
                    .rev()
                    .nth(1)
                    .ok_or("no guest caller")?;
                self.heap.class_literal(name)?
            }
            (
                TL,
                "withInitial",
                "(Ljava/util/function/Supplier;)Ljava/lang/ThreadLocal;",
                None,
                [init],
            )
            | (
                LAZY,
                "of",
                "(Ljava/util/function/Supplier;)Lnet/neoforged/neoforge/common/util/Lazy;",
                None,
                [init],
            ) => {
                if *init == Value::Null || self.scoped.next >= 256 {
                    return Err("deferred initializer".into());
                }
                let value = self.heap.external(m.owner, 0xd1000000 + self.scoped.next)?;
                self.scoped.next += 1;
                self.heap.allow_identity(value)?;
                self.scoped.deferred.insert(
                    value.reference()?,
                    Cell {
                        init: *init,
                        current: None,
                        busy: false,
                    },
                );
                value
            }
            (TL | LAZY | SUP, "get", "()Ljava/lang/Object;", Some(v), []) => {
                let key = v.reference()?;
                let Some(slot) = self.scoped.deferred.get_mut(&key) else {
                    return Ok(None);
                };
                if let Some(value) = slot.current {
                    return Ok(Some(Some(value)));
                }
                if slot.busy {
                    return Err("recursive deferred initializer".into());
                }
                slot.busy = true;
                let init = slot.init;
                let result = self.dispatch(
                    host,
                    Member {
                        owner: SUP,
                        name: "get",
                        desc: "()Ljava/lang/Object;",
                    },
                    Some(init),
                    &[],
                    Kind::Interface,
                );
                let slot = self
                    .scoped
                    .deferred
                    .get_mut(&key)
                    .ok_or("missing initializer")?;
                slot.busy = false;
                let value = result?.ok_or("missing supplier result")?;
                slot.current = Some(value);
                value
            }
            (TL, "set", "(Ljava/lang/Object;)V", Some(v), [x]) => {
                let Some(cell) = self.scoped.deferred.get_mut(&v.reference()?) else {
                    return Ok(None);
                };
                cell.current = Some(*x);
                return Ok(Some(None));
            }
            (TL, "remove", "()V", Some(v), []) => {
                let Some(cell) = self.scoped.deferred.get_mut(&v.reference()?) else {
                    return Ok(None);
                };
                cell.current = None;
                return Ok(Some(None));
            }
            _ => return Ok(None),
        };
        Ok(Some(Some(result)))
    }
}
