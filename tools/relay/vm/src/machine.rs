#[path = "dynamic.rs"]
mod dynamic;
#[path = "exceptions.rs"]
mod exceptions;
#[path = "records.rs"]
mod records;
#[path = "scoped.rs"]
mod scoped;
#[path = "statics.rs"]
mod statics;
#[path = "tick21.rs"]
mod tick21;
#[path = "tokens.rs"]
mod tokens;
#[path = "weave.rs"]
mod weave;
pub(crate) use dynamic::accepts_site;
#[path = "language.rs"]
mod language;
#[path = "library.rs"]
mod library;
use super::{
    Class, Heap, Host, MAX_CLASSES, MAX_DEPTH, MAX_FUEL, MAX_PACKAGE_BYTES, Member, Res, Value,
    class::{Constant, Method},
    frame::Frame,
    math,
    types::{self, Sig, Ty},
};
pub use language::Translations;
use std::collections::{BTreeMap, BTreeSet};

/// Immutable once published to the game. A class is never located via a
/// user-supplied path. The caller supplies exactly the selected bytes.
#[derive(Default)]
pub struct Vm {
    language: Option<Translations>,
    enable_components: bool,
    guest_utilities: bool,
    registered_events: bool,
    tick: Option<(String, String, String)>,
    services: BTreeMap<String, String>,
    singletons: BTreeMap<u32, String>,
    hooks: Vec<weave::Hook>,
    enum_symbols: Option<fn(&str) -> Option<&'static str>>,
    classes: BTreeMap<String, Class>,
    external_parents: BTreeMap<String, BTreeSet<String>>,
    external_edges: usize,
    source_bytes: usize,
    symbol_bytes: usize,
    field_slots: u32,
    members: usize,
}
impl Vm {
    pub fn new() -> Self {
        Self::default()
    }
    /// A read-only catalog supplied by the Rust host. Guest classes always
    /// take precedence. No reflection, IO or classpath construction.
    pub fn install_enum_symbols(&mut self, lookup: fn(&str) -> Option<&'static str>) {
        self.enum_symbols = Some(lookup);
    }
    /// Enable single-session suppliers and guest-only caller information.
    /// Registered subscribers already exist in the engine snapshot. Static event
    /// entry does not replay mod registration. Static state reads, writes and
    /// allocations still have to complete first_use, or the handler is rejected.
    /// Strict VM sessions (including mixins) keep normal class initialization.
    pub fn use_registered_events(&mut self) {
        self.registered_events = true;
    }
    pub fn enable_guest_utilities(&mut self) {
        self.guest_utilities = true;
    }
    fn enum_symbols_for(&self, owner: &str) -> Option<&'static str> {
        if self.class(owner).is_some() {
            return None;
        }
        (self.enum_symbols?)(owner)
    }
    pub fn len(&self) -> usize {
        self.classes.len()
    }
    pub fn is_empty(&self) -> bool {
        self.classes.is_empty()
    }
    pub fn class(&self, owner: &str) -> Option<&Class> {
        self.classes.get(owner)
    }
    pub fn classes(&self) -> impl Iterator<Item = &Class> {
        self.classes.values()
    }
    /// Declare one additional superclass or interface edge for a class
    /// implemented by the host. This affects assignability only. It cannot
    /// override methods, fields or the ancestors of a loaded guest class.
    pub fn add_supertype(&mut self, external_owner: &str, parent: &str) -> Res<()> {
        for name in [external_owner, parent] {
            types::owner(name)?;
            if ["java/", "javax/", "jdk/", "sun/", "com/sun/"]
                .iter()
                .any(|prefix| name.starts_with(prefix))
            {
                return Err("reserved external type".into());
            }
        }
        if self.class(external_owner).is_some() {
            return Err("external type conflicts with a loaded class".into());
        }
        if self.external_edges >= 512
            || self
                .external_parents
                .get(external_owner)
                .is_some_and(|p| p.len() >= 64)
        {
            return Err("external hierarchy limit".into());
        }
        if self.derives(parent, external_owner)? {
            return Err("cyclic external hierarchy".into());
        }
        if !self
            .external_parents
            .entry(external_owner.to_owned())
            .or_default()
            .insert(parent.to_owned())
        {
            return Err("duplicate external parent".into());
        }
        self.external_edges += 1;
        Ok(())
    }
    pub fn load(&mut self, bytes: &[u8]) -> Res<String> {
        if self.classes.len() >= MAX_CLASSES || bytes.len() > MAX_PACKAGE_BYTES - self.source_bytes
        {
            return Err("class package limit".into());
        }
        let mut class = Class::parse(bytes)?;
        let name = class.name().to_owned();
        if self.classes.contains_key(&name)
            || self.external_parents.contains_key(&name)
            || name.starts_with("java/")
            || name.starts_with("jdk/")
            || name == "module-info"
        {
            return Err(format!("reserved or duplicate type {name}"));
        }
        let count = class.fields.len() + class.methods().count();
        if self.symbol_bytes + class.symbols > 8 * 1024 * 1024 || self.members + count > 131_072 {
            return Err("linked type budget".into());
        }
        for parent in class.parent().into_iter().chain(class.interfaces()) {
            if self.derives(parent, &name)? {
                return Err("cyclic class hierarchy".into());
            }
        }
        for f in class.fields.values_mut() {
            f.slot = self.field_slots;
            self.field_slots += 1;
        }
        self.members += count;
        self.source_bytes += class.source_len;
        self.symbol_bytes += class.symbols;
        self.classes.insert(name.clone(), class);
        Ok(name)
    }
    pub fn session(&self, fuel: u32) -> Res<Session<'_>> {
        if !(1..=MAX_FUEL).contains(&fuel) {
            return Err("invalid fuel".into());
        }
        Ok(Session {
            vm: self,
            heap: {
                let mut h = Heap::new()?;
                // Registration maps can include several hundred variants.
                // Grow on demand; ordinary sessions keep the strict cap.
                if self.registered_events && fuel >= 32768 {
                    h.capacity = 4096;
                }
                h
            },
            fuel,
            steps: 0,
            calls: 0,
            depth: 0,
            peak: 0,
            constructors: vec![],
            scoped: scoped::Scope::default(),
            initialized: BTreeSet::new(),
            statics: statics::Statics::default(),
            pending: None,
            components: BTreeMap::new(),
            styles: BTreeMap::new(),
            exception_data: BTreeMap::new(),
            failed: false,
        })
    }
    fn derives(&self, source: &str, target: &str) -> Res<bool> {
        if self.guest_utilities
            && matches!(source, scoped::SYNC | scoped::READ_ONLY)
            && target == "java/util/Map"
        {
            return Ok(true);
        }
        if self.guest_utilities && source == scoped::LAZY && target == "java/util/function/Supplier"
        {
            return Ok(true);
        }
        if matches!(
            target,
            "java/lang/Enum" | "java/lang/Comparable" | "java/io/Serializable"
        ) && self.enum_symbols_for(source).is_some()
        {
            return Ok(true);
        }
        if source == target || target == "java/lang/Object" || library::inherits(source, target) {
            return Ok(true);
        }
        if let Some(component) = source.strip_prefix('[') {
            if matches!(target, "java/lang/Cloneable" | "java/io/Serializable") {
                return Ok(true);
            }
            let Some(other) = target.strip_prefix('[') else {
                return Ok(false);
            };
            return match (Ty::parse(component)?, Ty::parse(other)?) {
                (Ty::R(a), Ty::R(b)) => self.derives(a, b),
                _ => Ok(false),
            };
        }
        if source == "java/lang/String"
            && matches!(
                target,
                "java/lang/CharSequence" | "java/lang/Comparable" | "java/io/Serializable"
            )
        {
            return Ok(true);
        }
        let mut queue = vec![source];
        let mut seen = BTreeSet::new();
        let mut edges = 0usize;
        while let Some(name) = queue.pop() {
            if name == target || exceptions::derives(name, target) {
                return Ok(true);
            }
            if !seen.insert(name) {
                continue;
            }
            if let Some(parents) = self.external_parents.get(name) {
                edges += parents.len();
                if edges > 512 {
                    return Err("type graph too large".into());
                }
                if parents.contains(target) {
                    return Ok(true);
                }
                queue.extend(parents.iter().map(String::as_str));
            }
            if let Some(c) = self.class(name) {
                for next in c.parent().into_iter().chain(c.interfaces()) {
                    edges += 1;
                    if edges > 512 {
                        return Err("type graph too large".into());
                    }
                    if next == target {
                        return Ok(true);
                    }
                    queue.push(next);
                }
            }
        }
        Ok(false)
    }
    fn chain<'a>(&'a self, owner: &str) -> impl Iterator<Item = &'a Class> {
        std::iter::successors(self.class(owner), |c| {
            c.parent().and_then(|p| self.class(p))
        })
        .take(MAX_CLASSES)
    }
    fn method(
        &self,
        kind: Kind,
        m: Member<'_>,
        actual: Option<&str>,
    ) -> Res<Option<(&Class, &Method)>> {
        let virtual_call = matches!(kind, Kind::Virtual | Kind::Interface);
        let start = if virtual_call {
            actual.unwrap_or(m.owner)
        } else {
            m.owner
        };
        let mut interfaces = Vec::new();
        let mut walked = 0usize;
        for c in self.chain(start) {
            if walked >= 64 {
                return Err("method hierarchy depth".into());
            }
            walked += 1;
            if let Some(f) = c.lookup(m.name, m.desc) {
                return Ok(Some((c, f)));
            }
            if m.name.starts_with('<') {
                return Ok(None);
            }
            if virtual_call {
                interfaces.extend(c.interfaces());
            }
        }
        if interfaces.len() > 512 {
            return Err("interface graph limit".into());
        }
        let mut seen = BTreeSet::new();
        let mut candidate: Option<(&Class, &Method)> = None;
        while let Some(owner) = interfaces.pop() {
            if !seen.insert(owner) {
                continue;
            }
            let Some(c) = self.class(owner) else { continue };
            walked += 1;
            if walked > 128 || interfaces.len() + c.interfaces.len() > 512 {
                return Err("interface hierarchy limit".into());
            }
            interfaces.extend(c.interfaces());
            if let Some(f) = c.lookup(m.name, m.desc)
                && f.flags & (0x0400 | 0x8 | 0x2) == 0
            {
                if let Some((old, _)) = candidate {
                    if self.derives(old.name(), owner)? {
                        continue;
                    }
                    if !self.derives(owner, old.name())? {
                        return Err("ambiguous default interface method".into());
                    }
                }
                candidate = Some((c, f));
            }
        }
        Ok(candidate)
    }
}

/// A per-event or per-menu heap. A failing invocation invalidates subsequent
/// invocations; drop both this session and its host-side staged effects.
pub struct Session<'a> {
    vm: &'a Vm,
    heap: Heap,
    fuel: u32,
    steps: u32,
    calls: u32,
    depth: usize,
    peak: usize,
    constructors: Vec<(Value, String)>,
    scoped: scoped::Scope<'a>,
    initialized: BTreeSet<String>,
    statics: statics::Statics,
    pending: Option<Value>,
    components: BTreeMap<super::Ref, language::Chat>,
    styles: BTreeMap<super::Ref, Value>,
    exception_data: BTreeMap<super::Ref, (Value, Value)>,
    failed: bool,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Static,
    Special,
    Virtual,
    Interface,
    Initializer,
}

impl<'a> Session<'a> {
    pub fn steps(&self) -> u32 {
        self.steps
    }
    pub fn calls(&self) -> u32 {
        self.calls
    }
    pub fn peak_depth(&self) -> usize {
        self.peak
    }
    pub fn failed(&self) -> bool {
        self.failed
    }
    pub fn heap(&self) -> &Heap {
        &self.heap
    }
    pub fn external(&mut self, name: &str, id: u32) -> Res<Value> {
        self.heap.external(name, id)
    }
    pub fn id(&self, v: Value) -> Res<u32> {
        self.heap.id(v)
    }
    pub fn identity_equality(&mut self, v: Value) -> Res<()> {
        self.heap.identity_equality(v)
    }
    pub fn class_of(&self, v: Value) -> Res<&str> {
        self.heap.class_of(v)
    }
    pub fn text(&self, v: Value) -> Res<&str> {
        self.heap.text(v)
    }
    pub fn string(&mut self, s: &str) -> Res<Value> {
        self.heap.string(s)
    }
    /// Construct a session-local ArrayList from host-owned snapshot references.
    pub fn list_from(&mut self, items: &[Value]) -> Res<Value> {
        self.guard(|s| {
            s.charge(items.len())?;
            let list = s.heap.new_list()?;
            for (i, &item) in items.iter().enumerate() {
                if item != Value::Null && !s.heap.ready(item)? {
                    return Err("list requires initialized values".into());
                }
                s.heap.list_add(list, i, item)?;
            }
            Ok(list)
        })
    }
    pub fn array(&mut self, desc: &str, items: &[Value]) -> Res<Value> {
        self.heap.array(desc, items)
    }
    pub fn elements(&self, v: Value) -> Res<&[Value]> {
        self.heap.elements(v)
    }
    fn guard<T>(&mut self, f: impl FnOnce(&mut Self) -> Res<T>) -> Res<T> {
        if self.failed {
            return Err("session already failed".into());
        }
        let result = f(self);
        if result.is_err() {
            self.failed = true;
        }
        result
    }
    /// Explicit opt-in initialization of one loaded class. No parent class
    /// initialization is implied. Static effects go to the supplied host.
    pub fn initialize(&mut self, host: &mut dyn Host, owner: &str) -> Res<()> {
        self.guard(|s| {
            if s.selected(owner) {
                return s.first_use(host, owner);
            }
            let c = s.vm.class(owner).ok_or("initializer class missing")?;
            if !s.initialized.contains(owner) && c.has_static_initializer() {
                s.dispatch(
                    host,
                    Member {
                        owner,
                        name: "<clinit>",
                        desc: "()V",
                    },
                    None,
                    &[],
                    Kind::Initializer,
                )?;
                s.initialized.insert(owner.to_owned());
            }
            Ok(())
        })
    }
    /// Make a default-valued receiver for a verified synthetic handler. This
    /// is an explicit host capability, not a bytecode-visible constructor.
    pub fn attach(&mut self, owner: &str) -> Res<Value> {
        self.guard(|s| {
            if s.vm.class(owner).is_none() {
                return Err("receiver class missing".into());
            }
            s.heap.allocate(owner, true)
        })
    }
    pub fn construct(
        &mut self,
        host: &mut dyn Host,
        owner: &str,
        desc: &str,
        args: &[Value],
    ) -> Res<Value> {
        self.guard(|s| {
            if s.vm.class(owner).is_none() {
                return Err("constructor class missing".into());
            }
            let v = s.allocate(host, owner)?;
            s.dispatch(
                host,
                Member {
                    owner,
                    name: "<init>",
                    desc,
                },
                Some(v),
                args,
                Kind::Special,
            )?;
            Ok(v)
        })
    }
    pub fn call_static(
        &mut self,
        host: &mut dyn Host,
        owner: &str,
        name: &str,
        desc: &str,
        args: &[Value],
    ) -> Res<Option<Value>> {
        self.guard(|s| {
            if s.vm.class(owner).is_none() {
                return Err("static target class missing".into());
            }
            s.dispatch(host, Member { owner, name, desc }, None, args, Kind::Static)
        })
    }
    pub fn call_virtual(
        &mut self,
        host: &mut dyn Host,
        v: Value,
        name: &str,
        desc: &str,
        args: &[Value],
    ) -> Res<Option<Value>> {
        self.guard(|s| {
            let owner = s.class_of(v)?.to_owned();
            s.dispatch(
                host,
                Member {
                    owner: &owner,
                    name,
                    desc,
                },
                Some(v),
                args,
                Kind::Virtual,
            )
        })
    }
    pub fn call_special(
        &mut self,
        host: &mut dyn Host,
        v: Value,
        owner: &str,
        name: &str,
        desc: &str,
        args: &[Value],
    ) -> Res<Option<Value>> {
        self.guard(|s| {
            s.dispatch(
                host,
                Member { owner, name, desc },
                Some(v),
                args,
                Kind::Special,
            )
        })
    }
    fn allocate(&mut self, host: &mut dyn Host, owner: &str) -> Res<Value> {
        types::owner(owner)?;
        if let Some(c) = self.vm.class(owner) {
            if c.flags & 0x0600 != 0 {
                return Err("abstract allocation".into());
            }
            self.first_use(host, owner)?;
            self.heap.allocate(owner, false)
        } else if owner == "java/lang/Object" {
            let v = self.heap.allocate(owner, false)?;
            self.heap.allow_identity(v)?;
            Ok(v)
        } else if self.vm.guest_utilities && library::primitives20::specialized(owner) {
            library::primitives20::allocate(&mut self.heap, owner)
        } else if owner == "java/util/UUID" {
            self.heap.uuid_uninitialized()
        } else if library::atomic_class(owner) {
            self.heap.new_atomic(owner)
        } else if owner == "java/util/ArrayDeque" {
            self.heap.make_deque()
        } else if owner == "java/util/LinkedList" {
            self.heap.linked_list()
        } else if matches!(owner, library::COW_LIST | library::OBJECT_LIST) {
            self.heap.named_list(owner, Vec::new(), true, false)
        } else if owner == "java/util/ArrayList" {
            self.heap.make_list(Vec::new(), true, false)
        } else if exceptions::is_throwable(owner) {
            self.heap.allocate(owner, false)
        } else if owner == "java/lang/StringBuilder" {
            self.heap.builder()
        } else if owner == "java/lang/String" {
            self.heap.fresh_string()
        } else if matches!(
            owner,
            "java/util/HashMap"
                | library::WEAK_MAP
                | library::INT_OPEN
                | library::INT_LINKED
                | "java/util/EnumMap"
                | "java/util/IdentityHashMap"
                | "java/util/LinkedHashMap"
                | "java/util/concurrent/ConcurrentHashMap"
                | "java/util/HashSet"
                | "java/util/LinkedHashSet"
        ) {
            self.heap.make_map(owner, true, false)
        } else {
            let before = self.heap.len();
            let v = host.allocate(&mut self.heap, owner)?;
            if self.heap.id(v).is_err()
                || !self.heap.fresh(v, before)?
                || self.heap.class_of(v)? != owner
            {
                return Err(
                    "host allocation must be a fresh external object of requested type".into(),
                );
            }
            self.heap.set_ready(v, false)?;
            Ok(v)
        }
    }
    fn instance(&self, host: &dyn Host, v: Value, owner: &str) -> Res<bool> {
        if owner.starts_with('[') {
            Ty::parse(owner)?;
        } else {
            types::owner(owner)?;
        }
        if v == Value::Null {
            return Ok(false);
        }
        let actual = self.heap.class_of(v)?;
        Ok(self.vm.derives(actual, owner)?
            || (self.heap.id(v).is_ok() && host.is_instance(&self.heap, v, owner)))
    }
    fn check(&self, host: &dyn Host, v: Value, ty: Ty<'_>) -> Res<()> {
        v.checked(ty.kind())?;
        if let Ty::R(name) = ty
            && v != Value::Null
        {
            if !self.heap.ready(v)? {
                return Err("uninitialized reference".into());
            }
            if !self.instance(host, v, name)? {
                return Err(format!("expected {name}, got {}", self.heap.class_of(v)?));
            }
        }
        Ok(())
    }
    fn check_receiver(&self, host: &dyn Host, v: Value, owner: &str, ctor: bool) -> Res<()> {
        if !self.instance(host, v, owner)? {
            return Err(format!("bad receiver for {owner}"));
        }
        if self.heap.ready(v)? == ctor {
            return Err("constructor state mismatch".into());
        }
        Ok(())
    }
    fn dispatch(
        &mut self,
        host: &mut dyn Host,
        m: Member<'_>,
        recv: Option<Value>,
        args: &[Value],
        kind: Kind,
    ) -> Res<Option<Value>> {
        if self.depth >= MAX_DEPTH {
            return Err("VM call depth exhausted".into());
        }
        // A world transaction also walks the serialized graph in the
        // mod's own save method. No larger budget for ordinary tick handlers.
        let max_calls = match (self.vm.tick.is_some(), self.heap.capacity > 4096) {
            (false, _) => 8192,
            (true, false) => 24576,
            (true, true) => 32768,
        };
        if self.calls >= max_calls {
            return Err("call count exhausted".into());
        }
        self.calls += 1;
        self.depth += 1;
        self.peak = self.peak.max(self.depth);
        let old = self.constructors.len();
        let res = self.dispatch_inner(host, m, recv, args, kind);
        // A caught exception must not make an allocation usable through
        // an alias left in locals before its constructor completed.
        if res.is_err()
            && self.pending.is_some()
            && self.constructors.len() > old
            && let Some(v) = recv
            && self.pending != Some(v)
        {
            self.heap.abandon(v);
        }
        self.constructors.truncate(old);
        self.depth -= 1;
        res.map_err(|e| format!("{}.{}{}: {e}", m.owner, m.name, m.desc))
    }
    fn dispatch_inner(
        &mut self,
        host: &mut dyn Host,
        m: Member<'_>,
        recv: Option<Value>,
        args: &[Value],
        kind: Kind,
    ) -> Res<Option<Value>> {
        types::member(m.name)?;
        let ctor = m.name == "<init>";
        let sig = Sig::parse(m.desc)?;
        if ctor && (kind != Kind::Special || sig.result.is_some())
            || (m.name == "<clinit>") != (kind == Kind::Initializer)
            || recv.is_none() != matches!(kind, Kind::Static | Kind::Initializer)
            || sig.args.len() != args.len()
        {
            return Err("invocation signature".into());
        }
        for (v, t) in args.iter().zip(&sig.args) {
            self.check(host, *v, *t)?;
        }
        if let Some(v) = recv {
            if v == Value::Null && !ctor {
                return self.raise("java/lang/NullPointerException");
            }
            self.check_receiver(host, v, m.owner, ctor)?;
            if ctor {
                if let Some((_, parent)) = self.constructors.last().filter(|(r, _)| *r == v) {
                    if parent != m.owner
                        && self.vm.class(parent).and_then(Class::parent) != Some(m.owner)
                    {
                        return Err("constructor does not target this class or its parent".into());
                    }
                } else if self.heap.class_of(v)? != m.owner {
                    return Err("wrong allocation constructor".into());
                }
                self.constructors.push((v, m.owner.to_owned()));
            }
        }
        let external = recv.is_some_and(|v| self.heap.id(v).is_ok());
        // A functional interface may expose further default methods. Run the
        // linked bytecode for those before considering the SAM adapter. Never
        // resolve an unverified target from the host or invent an implementation.
        let mut closure = recv.and_then(|v| self.heap.closure(v));
        let inherited = if closure.is_some()
            && self.vm.guest_utilities
            && matches!(kind, Kind::Interface | Kind::Special | Kind::Virtual)
        {
            self.vm
                .class(m.owner)
                .filter(|c| c.is_interface())
                .and_then(|c| {
                    c.lookup(m.name, m.desc)
                        .filter(|f| {
                            f.flags & (0x0002 | 0x0008 | 0x0100 | 0x0400) == 0 && f.body.is_some()
                        })
                        .map(|f| (c, f))
                })
        } else {
            None
        };
        if inherited.is_some() {
            closure = None;
        }
        let target = if inherited.is_some() {
            inherited
        } else if external
            && closure.is_none()
            && !ctor
            && matches!(kind, Kind::Interface | Kind::Virtual | Kind::Special)
            && let Some(receiver) = recv
            && host.use_interface_default(&self.heap, receiver, m)
        {
            // check_receiver above has already proved assignability. Resolve
            // against the declared interface, never the opaque host class.
            let class = self
                .vm
                .class(m.owner)
                .filter(|c| c.is_interface())
                .ok_or("default method requires linked interface")?;
            let method = class
                .lookup(m.name, m.desc)
                .filter(|f| f.flags & (0x0002 | 0x0008 | 0x0100 | 0x0400) == 0 && f.body.is_some())
                .ok_or("not an invocable interface default")?;
            Some((class, method))
        } else if external || closure.is_some() {
            None
        } else {
            self.vm
                .method(kind, m, recv.map(|v| self.heap.class_of(v)).transpose()?)?
        };
        let value = if let Some((origin, index, captures)) = closure {
            if !matches!(kind, Kind::Interface | Kind::Virtual) {
                return Err("lambda dispatch kind".into());
            }
            self.apply_lambda(host, &origin, index, captures, m, args)?
        } else if let Some((class, method)) = target {
            if (method.flags & 8 != 0) != recv.is_none() || method.flags & (0x100 | 0x400) != 0 {
                return Err("incompatible, native or abstract method".into());
            }
            // A stateless instanceof predicate needs no field snapshot. In a linked
            // event the registration phase has happened already, and replaying
            // an unrelated builder here can consume the whole event budget.
            let projected = kind == Kind::Static && self.vm.registered_events &&
                (class.bus_registration.is_some() ||
                 self.vm.tick.as_ref().is_some_and(|(o,n,d)|o==m.owner && n==m.name && d==m.desc) ||
                 // A constant namespace + a runtime path. In this pattern the
                 // helper only invokes the host's checked resource factory.
                 (method.flags & 0x20 == 0 && m.desc=="(Ljava/lang/String;)Lnet/minecraft/resources/ResourceLocation;" &&
                    class.instructions(m.name,m.desc).is_ok_and(|ops| matches!(ops.as_slice(),
                     [super::Instruction::Text(_),super::Instruction::Other(42),super::Instruction::Member(184,make),super::Instruction::Other(176)]
                     if make.owner=="net/minecraft/resources/ResourceLocation" &&
                      matches!(make.name,"tryBuild"|"fromNamespaceAndPath") &&
                      make.desc=="(Ljava/lang/String;Ljava/lang/String;)Lnet/minecraft/resources/ResourceLocation;"))) ||
                 method.flags & 0x20 == 0 &&
                    m.desc.ends_with(")Z") && class.has_static_initializer() &&
                    method.body.as_ref().is_some_and(|b| b.code.len()<=96) &&
                    class.instructions(m.name,m.desc).is_ok_and(|ops| ops.iter().all(|op| matches!(op,
                         super::Instruction::Type(193,_) |
                         super::Instruction::Other(1..=8|21|25..=29|42..=45|153..=167|172|198|199)))));
            if kind == Kind::Static && !projected {
                self.first_use(host, class.name())?;
            }
            // An instance can be reached only through this exclusive
            // Session and is never shared with a different heap. A static
            // synchronized method also needs a private class state.
            if method.flags & 0x20 != 0
                && (ctor
                    || kind == Kind::Initializer
                    || recv.is_none() && !self.statics.local.contains(class.name()))
            {
                return Err("synchronized method needs isolated monitor".into());
            }
            let body = method.body.as_ref().ok_or("method has no bytecode")?;
            let frame = Frame::new(body, recv, args)?;
            if self.vm.guest_utilities {
                self.scoped.frames.push(class.name());
            }
            let source = Member {
                owner: class.name(),
                name: m.name,
                desc: m.desc,
            };
            let vm = self.vm;
            let executed = if kind == Kind::Static && !vm.hooks.is_empty() {
                let initial = match vm.replacement(source) {
                    Some(to) => self.dispatch(host, to, None, args, Kind::Static),
                    None => self.execute(host, class, m, frame),
                };
                initial.and_then(|value| {
                    vm.modifiers(source)
                        .try_fold(value, |input, (to, capture)| {
                            let v = input.ok_or("void return modifier")?;
                            if capture {
                                let mut packed = Vec::with_capacity(args.len() + 1);
                                packed.push(v);
                                packed.extend_from_slice(args);
                                self.dispatch(host, to, None, &packed, Kind::Static)
                            } else {
                                self.dispatch(host, to, None, &[v], Kind::Static)
                            }
                        })
                })
            } else {
                self.execute(host, class, m, frame)
            };
            if self.vm.guest_utilities {
                self.scoped.frames.pop();
            }
            executed?
        } else {
            if self.vm.class(m.owner).is_some() && !external && (ctor || kind == Kind::Initializer)
            {
                return Err("missing special method".into());
            }
            let result = self.intrinsic(host, m, recv, args)?;
            if let Some(v) = recv
                && ctor
            {
                self.heap.set_ready(v, true)?;
            }
            result
        };
        if let Some(v) = recv
            && ctor
        {
            self.constructors.pop();
            if !self.heap.ready(v)? {
                return Err("missing superclass constructor".into());
            }
        }
        match (sig.result, value) {
            (None, None) => Ok(None),
            (Some(ty), Some(v)) => {
                self.check(host, v, ty)?;
                Ok(Some(ty.narrow(v)))
            }
            _ => Err("return signature mismatch".into()),
        }
    }
    fn intrinsic(
        &mut self,
        host: &mut dyn Host,
        m: Member<'_>,
        recv: Option<Value>,
        args: &[Value],
    ) -> Res<Option<Value>> {
        if self.vm.language.is_some()
            && let Some(v) = self.language_call(m, recv, args)?
        {
            return Ok(Some(v));
        }
        if self.vm.guest_utilities
            && let Some(out) = self.scoped_method(host, m, recv, args)?
        {
            return Ok(out);
        }
        if let Some(out) = self.external_enum_method(m, recv, args)? {
            return Ok(out);
        }
        if let Some(out) = self.token_intrinsic(host, m, recv, args)? {
            return Ok(out);
        }
        if let Some(out) = self.enum_intrinsic(m, recv, args)? {
            return Ok(out);
        }
        if let Some(out) = self.exception_intrinsic(m, recv, args)? {
            return Ok(out);
        }
        if recv.is_none()
            && matches!(
                m.owner,
                "java/lang/Math"
                    | "java/lang/Integer"
                    | "java/lang/Long"
                    | "java/lang/Float"
                    | "java/lang/Double"
                    | "net/minecraft/util/Mth"
            )
            && let Ok(v) = math::external(m, args)
        {
            return Ok(Some(v));
        }
        if let Some(v) = recv {
            if matches!(
                m.owner,
                "java/lang/Object" | "java/lang/Record" | "java/lang/Number"
            ) && m.name == "<init>"
                && m.desc == "()V"
            {
                return Ok(None);
            }
            if matches!(
                m.owner,
                "java/lang/String" | "java/lang/CharSequence" | "java/lang/Object"
            ) && let Ok(text) = self.heap.text(v)
            {
                let result = match (m.name, m.desc, args) {
                    ("length", "()I", []) => Some(text.encode_utf16().count() as i32),
                    ("isEmpty", "()Z", []) => Some(text.is_empty() as i32),
                    ("hashCode", "()I", []) => Some(
                        text.encode_utf16()
                            .fold(0_i32, |a, n| a.wrapping_mul(31).wrapping_add(n.into())),
                    ),
                    ("equals", "(Ljava/lang/Object;)Z", [x]) => {
                        Some((self.heap.text(*x).ok() == Some(text)) as i32)
                    }
                    ("charAt", "(I)C", [Value::I(i)]) => Some(
                        text.encode_utf16()
                            .nth(*i as usize)
                            .ok_or("invalid string index")? as i32,
                    ),
                    _ => None,
                };
                if let Some(n) = result {
                    return Ok(Some(Value::I(n)));
                }
            }
        }
        if let Some(out) = self.library_call(host, m, recv, args)? {
            return Ok(out);
        }
        if self.vm.registered_events
            && self.vm.enable_components
            && matches!(
                m.owner,
                "net/minecraft/network/chat/Component"
                    | "net/minecraft/network/chat/MutableComponent"
            )
            && let Some(component) = recv
            && self.components.contains_key(&component.reference()?)
            && matches!(
                (m.name, m.desc),
                (
                    "withStyle",
                    "(Ljava/util/function/UnaryOperator;)Lnet/minecraft/network/chat/MutableComponent;"
                ) | ("getStyle", "()Lnet/minecraft/network/chat/Style;")
            )
        {
            let style = "net/minecraft/network/chat/Style";
            let key = component.reference()?;
            let old = match self.styles.get(&key) {
                Some(v) => *v,
                None => host.read(
                    &mut self.heap,
                    Member {
                        owner: style,
                        name: "EMPTY",
                        desc: "Lnet/minecraft/network/chat/Style;",
                    },
                    None,
                )?,
            };
            if m.name == "getStyle" {
                return Ok(Some(old));
            }
            let [op] = args else {
                return Err("style function".into());
            };
            let v = self
                .dispatch(
                    host,
                    Member {
                        owner: "java/util/function/UnaryOperator",
                        name: "apply",
                        desc: "(Ljava/lang/Object;)Ljava/lang/Object;",
                    },
                    Some(*op),
                    &[old],
                    Kind::Interface,
                )?
                .ok_or("missing transformed style")?;
            if self.heap.class_of(v)? != style {
                return Err("invalid transformed style".into());
            }
            self.styles.insert(key, v);
            return Ok(Some(component));
        }
        if self.vm.registered_events
            && args.is_empty()
            && m.owner == "net/minecraft/core/Registry"
            && matches!(
                (m.name, m.desc),
                ("stream", "()Ljava/util/stream/Stream;") | ("iterator", "()Ljava/util/Iterator;")
            )
            && let Some(id) = recv.and_then(|v| self.heap.id(v).ok())
        {
            if host.registry_values(id).is_none()
                && let Some(classes) = host.registry_classes(&self.heap, id)?
            {
                if classes.is_empty() || classes.len() > 32 {
                    return Err("registrar count".into());
                }
                for owner in classes {
                    if !self.selected(&owner) || self.vm.class(&owner).is_none() {
                        return Err(format!("registrar not linked {owner}"));
                    }
                    self.first_use(host, &owner)?;
                }
                let suppliers = host.registry_suppliers(id)?;
                if suppliers.is_empty() || suppliers.len() > 256 {
                    return Err("unavailable registry suppliers".into());
                }
                let mut values = Vec::with_capacity(suppliers.len());
                for supplier in suppliers {
                    let v = self
                        .dispatch(
                            host,
                            Member {
                                owner: "java/util/function/Supplier",
                                name: "get",
                                desc: "()Ljava/lang/Object;",
                            },
                            Some(supplier),
                            &[],
                            Kind::Interface,
                        )?
                        .filter(|v| *v != Value::Null)
                        .ok_or("null registry entry")?;
                    values.push(v);
                }
                host.publish_registry(id, values)?;
            }
            if let Some(entries) = host.registry_values(id) {
                let snapshot = self.heap.snapshot_list(entries.to_vec())?;
                return if m.name == "stream" {
                    self.heap.pipeline(crate::heap::Pipeline {
                        source: snapshot,
                        stages: Vec::new(),
                    })
                } else {
                    self.heap.iterator(snapshot)
                }
                .map(Some);
            }
        }
        if self.vm.registered_events
            && self.vm.enable_components
            && (m.owner, m.name, m.desc)
                == (
                    "net/minecraft/client/gui/Font",
                    "width",
                    "(Lnet/minecraft/network/chat/FormattedText;)I",
                )
            && let [value] = args
            && self.components.contains_key(&value.reference()?)
        {
            // Resolve the component in the session that owns it. Delegate metrics
            // to the client's current resource-pack font, even outside a draw.
            let plain = self.chat_text(*value)?;
            let text = self.heap.string(&plain)?;
            return host.invoke(
                &mut self.heap,
                Member {
                    desc: "(Ljava/lang/String;)I",
                    ..m
                },
                recv,
                &[text],
            );
        }
        host.invoke(&mut self.heap, m, recv, args)
    }

    fn constant(&mut self, c: &Class, i: u16) -> Res<Value> {
        match c.constant(i)? {
            Constant::Number(v) => Ok(v),
            Constant::Text(s) => self.heap.literal(s),
            Constant::Type(name) => self.heap.class_literal(name),
        }
    }
    fn field(
        &mut self,
        host: &mut dyn Host,
        c: &Class,
        source: Member<'_>,
        frame: &mut Frame<'_>,
        op: u8,
    ) -> Res<()> {
        let m = c.member(frame.u16()?, true)?;
        if m.name.starts_with('<') {
            return Err("invalid field name".into());
        }
        let ty = Ty::parse(m.desc)?;
        let write = op & 1 != 0;
        let is_static = op <= 179;
        let value = if write {
            let v = frame.pop()?;
            self.check(host, v, ty)?;
            Some(ty.narrow(v))
        } else {
            None
        };
        let recv = if is_static {
            None
        } else {
            let obj = frame.pop()?.checked(4)?;
            if obj == Value::Null {
                return self.raise("java/lang/NullPointerException");
            }
            // A Java compiler may set the captured enclosing object field
            // before calling the superclass constructor.
            let early = write
                && source.name == "<init>"
                && c.name() == m.owner
                && self.constructors.last().is_some_and(|(v, _)| *v == obj)
                && !self.heap.ready(obj)?;
            if !early {
                self.check_receiver(host, obj, m.owner, false)?;
            }
            Some(obj)
        };
        let field = self
            .vm
            .chain(m.owner)
            .find_map(|o| o.field(m.name, m.desc).map(|f| (o, f)));
        if let Some((decl, f)) = field {
            if (f.flags & 8 != 0) != is_static {
                return Err("field kind mismatch".into());
            }
            if write
                && f.flags & 16 != 0
                && (decl.name() != c.name()
                    || if is_static {
                        source.name != "<clinit>"
                    } else {
                        source.name != "<init>"
                            || !self
                                .constructors
                                .last()
                                .is_some_and(|(v, _)| Some(*v) == recv)
                    })
            {
                return Err("final field write outside constructor".into());
            }
            if is_static
                && !write
                && f.constant.is_none()
                && self.vm.tick.is_some()
                && let Some(v) = self.registered_value(host, m, f.slot, ty)?
            {
                return frame.push(v);
            }
            if is_static {
                self.first_use(host, decl.name())?;
            }
            if is_static && let Some(i) = f.constant {
                if write {
                    return Err("constant field write".into());
                }
                if matches!(decl.constant(i)?, Constant::Type(_)) {
                    return Err("invalid ConstantValue class token".into());
                }
                let v = self.constant(decl, i)?;
                self.check(host, v, ty)?;
                return frame.push(ty.narrow(v));
            }
            if is_static {
                if self.statics.local.contains(decl.name()) {
                    if let Some(v) = value {
                        if self.vm.registered_events && m.desc == "Lnet/minecraft/core/Registry;" {
                            host.static_binding(&self.heap, m, v)?;
                        }
                        self.statics.store(f.slot, v)?;
                        return Ok(());
                    }
                    return frame.push(self.statics.value(f.slot, ty));
                }
                self.statics.delegated.insert(decl.name().to_owned());
            }
            if let Some(obj) = recv
                && self.heap.own(obj)?
            {
                return match value {
                    Some(v) => self.heap.store(obj, f.slot, v),
                    None => frame.push(self.heap.load(obj, f.slot, ty)?),
                };
            }
        }
        if let Some(v) = value {
            host.write(&mut self.heap, m, recv, v)
        } else {
            let v = match (m.owner, m.name, m.desc, recv) {
                (owner, name, sig, None)
                    if sig.strip_prefix('L').and_then(|v| v.strip_suffix(';')) == Some(owner)
                        && self.vm.enum_symbols_for(owner).is_some() =>
                {
                    self.external_enum_value(owner, name)?
                        .ok_or("unknown catalog enum constant")?
                }
                (owner, "TYPE", "Ljava/lang/Class;", None)
                    if tokens::primitive(owner).is_some() =>
                {
                    self.heap
                        .token(tokens::primitive(owner).ok_or("primitive owner")?, true)?
                }
                (
                    "java/nio/charset/StandardCharsets",
                    "UTF_8",
                    "Ljava/nio/charset/Charset;",
                    None,
                ) => self.heap.charset("UTF-8")?,
                (
                    "java/nio/charset/StandardCharsets",
                    "US_ASCII",
                    "Ljava/nio/charset/Charset;",
                    None,
                ) => self.heap.charset("US-ASCII")?,
                (
                    "java/nio/charset/StandardCharsets",
                    "ISO_8859_1",
                    "Ljava/nio/charset/Charset;",
                    None,
                ) => self.heap.charset("ISO-8859-1")?,
                ("java/util/Locale", "ROOT", "Ljava/util/Locale;", None) => {
                    self.heap.root_locale()?
                }
                ("java/lang/Boolean", "TRUE" | "FALSE", "Ljava/lang/Boolean;", None) => {
                    self.heap
                        .boxed(m.owner, Value::I((m.name == "TRUE") as i32))?
                }
                _ => host.read(&mut self.heap, m, recv)?,
            };
            self.check(host, v, ty)?;
            frame.push(ty.narrow(v))
        }
    }
    fn call(
        &mut self,
        host: &mut dyn Host,
        c: &Class,
        source: Member<'_>,
        frame: &mut Frame<'_>,
        op: u8,
    ) -> Res<()> {
        let index = frame.u16()?;
        let m = c.member(index, false)?;
        let kind = match (op, c.member_tag(index)?) {
            (182, 10) => Kind::Virtual,
            (183, 10 | 11) => Kind::Special,
            (184, 10 | 11) => Kind::Static,
            (185, 11) => Kind::Interface,
            _ => return Err("wrong method reference kind".into()),
        };
        let sig = Sig::parse(m.desc)?;
        if op == 185 && (frame.u8()? as usize != sig.slots + 1 || frame.u8()? != 0) {
            return Err("invokeinterface count or padding".into());
        }
        let args = frame.args(sig.args.len())?;
        let recv = if kind == Kind::Static {
            None
        } else {
            Some(frame.pop()?.checked(4)?)
        };
        let callee = if kind == Kind::Static && !self.vm.hooks.is_empty() {
            self.vm.redirect(source, m).unwrap_or(m)
        } else {
            m
        };
        let result = self.dispatch(host, callee, recv, &args, kind)?;
        if let Some(v) = result {
            frame.push(v)?;
        }
        Ok(())
    }
    fn array_access(&mut self, host: &dyn Host, f: &mut Frame<'_>, op: u8) -> Res<()> {
        let write = op >= 79;
        let kind = if write { op - 79 } else { op - 46 };
        let value = if write { Some(f.pop()?) } else { None };
        let index = f.pop()?.int()? as usize;
        let array = f.pop()?;
        if array == Value::Null {
            return self.raise("java/lang/NullPointerException");
        }
        if index >= self.heap.elements(array)?.len() {
            return self.raise("java/lang/ArrayIndexOutOfBoundsException");
        }
        let component = Ty::parse(
            self.heap
                .class_of(array)?
                .strip_prefix('[')
                .ok_or("not an array")?,
        )?;
        let expected = match component {
            Ty::I(b'I') => 0,
            Ty::J => 1,
            Ty::F => 2,
            Ty::D => 3,
            Ty::R(_) => 4,
            Ty::I(b'B' | b'Z') => 5,
            Ty::I(b'C') => 6,
            Ty::I(b'S') => 7,
            _ => return Err("bad array component".into()),
        };
        if expected != kind {
            return Err("array component type mismatch".into());
        }
        if let Some(v) = value {
            self.check(host, v, component)?;
            self.heap.write_array(array, index, component.narrow(v))
        } else {
            f.push(
                *self
                    .heap
                    .elements(array)?
                    .get(index)
                    .ok_or("array index out of bounds")?,
            )
        }
    }
    fn multi(&mut self, desc: &str, sizes: &[usize]) -> Res<Value> {
        let array = self.heap.blank_array(desc, sizes[0])?;
        if sizes.len() > 1 {
            for i in 0..sizes[0] {
                let child = self.multi(&desc[1..], &sizes[1..])?;
                self.heap.write_array(array, i, child)?;
            }
        }
        Ok(array)
    }
    fn execute(
        &mut self,
        host: &mut dyn Host,
        c: &Class,
        source: Member<'_>,
        mut f: Frame<'_>,
    ) -> Res<Option<Value>> {
        loop {
            let result = self.execute_body(host, c, source, &mut f);
            // Only errors accompanied by an explicit guest exception are
            // catchable. VM failures and host denials always propagate.
            if result.is_ok() {
                f.release()?;
                return result;
            }
            let Some(exception) = self.pending.take() else {
                return result;
            };
            let mut selected = None;
            for h in f.handlers() {
                if self.steps >= self.fuel {
                    return Err("exception dispatch fuel exhausted".into());
                }
                self.steps += 1;
                if f.site < usize::from(h.start) || f.site >= usize::from(h.end) {
                    continue;
                }
                if h.catch == 0
                    || self
                        .vm
                        .derives(self.class_of(exception)?, c.class(h.catch)?)?
                {
                    selected = Some(h.target);
                    break;
                }
            }
            if let Some(handler) = selected {
                f.catch(handler, exception)?;
            } else {
                f.release()?;
                self.pending = Some(exception);
                return result;
            }
        }
    }
    fn execute_body(
        &mut self,
        host: &mut dyn Host,
        c: &Class,
        source: Member<'_>,
        f: &mut Frame<'_>,
    ) -> Res<Option<Value>> {
        use Value::*;
        loop {
            if self.steps >= self.fuel {
                return Err("instruction fuel exhausted".into());
            }
            self.steps += 1;
            let site = f.pc;
            f.site = site;
            let op = f.u8()?;
            match op {
                0 => {}
                1 => f.push(Null)?,
                2..=8 => f.push(I(i32::from(op) - 3))?,
                9 | 10 => f.push(J(i64::from(op) - 9))?,
                11..=13 => f.push(F(f32::from(op) - 11.0))?,
                14 | 15 => f.push(D(f64::from(op) - 14.0))?,
                16 => {
                    let i = f.u8()? as i8 as i32;
                    f.push(I(i))?;
                }
                17 => {
                    let i = f.u16()? as i16 as i32;
                    f.push(I(i))?;
                }
                18..=20 => {
                    let index = if op == 18 { f.u8()? as u16 } else { f.u16()? };
                    let v = self.constant(c, index)?;
                    if (v.width() == 2) != (op == 20) {
                        return Err("constant width mismatch".into());
                    }
                    f.push(v)?;
                }
                21..=45 | 54..=78 | 132 | 196 => f.local(op)?,
                46..=53 | 79..=86 => self.array_access(host, f, op)?,
                87..=95 => f.shuffle(op)?,
                96..=115 | 120..=131 | 148..=152 => {
                    let b = f.pop()?;
                    let a = f.pop()?;
                    if matches!(
                        (op, a, b),
                        (108 | 112, I(_), I(0)) | (109 | 113, J(_), J(0))
                    ) {
                        return self.raise("java/lang/ArithmeticException");
                    }
                    f.push(math::binary(op, a, b)?)?;
                }
                116..=119 | 133..=147 => {
                    let a = f.pop()?;
                    f.push(math::unary(op, a)?)?;
                }
                153..=167 | 198 | 199 => {
                    let delta = f.u16()? as i16 as i32;
                    if op == 167 || f.condition(op)? {
                        f.jump(site, delta)?;
                    }
                }
                170 | 171 => f.switch(site, op == 170)?,
                172..=176 => return Ok(Some(f.pop()?.checked(op - 172)?)),
                177 => return Ok(None),
                178..=181 => self.field(host, c, source, f, op)?,
                182..=185 => self.call(host, c, source, f, op)?,
                186 => self.dynamic_call(host, c, f)?,
                187 => {
                    let owner = c.class(f.u16()?)?;
                    f.push(self.allocate(host, owner)?)?;
                }
                188 | 189 => {
                    let length = f.pop()?.int()?;
                    if length < 0 {
                        return self.raise("java/lang/NegativeArraySizeException");
                    }
                    let count = length as usize;
                    if count > super::MAX_ARRAY_LEN {
                        return Err("negative or oversized array".into());
                    }
                    let desc = if op == 188 {
                        match f.u8()? {
                            4 => "[Z",
                            5 => "[C",
                            6 => "[F",
                            7 => "[D",
                            8 => "[B",
                            9 => "[S",
                            10 => "[I",
                            11 => "[J",
                            _ => return Err("invalid primitive array type".into()),
                        }
                        .to_owned()
                    } else {
                        let class = c.class(f.u16()?)?;
                        if class.starts_with('[') {
                            format!("[{class}")
                        } else {
                            format!("[L{class};")
                        }
                    };
                    f.push(self.heap.blank_array(&desc, count)?)?;
                }
                190 => {
                    let array = f.pop()?;
                    if array == Null {
                        return self.raise("java/lang/NullPointerException");
                    }
                    f.push(I(self.heap.elements(array)?.len() as i32))?;
                }
                191 => return self.throw_guest(f.pop()?.checked(4)?),
                192 | 193 => {
                    let target = c.class(f.u16()?)?;
                    let v = f.pop()?.checked(4)?;
                    if v != Null && !self.heap.ready(v)? {
                        return Err("uninitialized cast".into());
                    }
                    let ok = self.instance(host, v, target)?;
                    if op == 193 {
                        f.push(I(ok as i32))?;
                    } else if ok || v == Null {
                        f.push(v)?;
                    } else {
                        return self.raise("java/lang/ClassCastException");
                    }
                }
                194 | 195 => {
                    let v = f.pop()?.checked(4)?;
                    if v == Null {
                        return self.raise("java/lang/NullPointerException");
                    }
                    if !self.heap.ready(v)?
                        || (self.heap.id(v).is_ok() && !self.private_sync_monitor(v))
                    {
                        return Err("monitor on uninitialized or external reference".into());
                    }
                    if self.class_of(v)? == "java/lang/Class"
                        && !self.statics.local.contains(self.heap.represented_type(v)?)
                    {
                        return Err("class monitor requires private class state".into());
                    }
                    f.monitor(v, op == 194)?;
                }
                197 => {
                    let desc = c.class(f.u16()?)?;
                    Ty::parse(desc)?;
                    let rank = f.u8()? as usize;
                    if rank == 0 || rank > desc.bytes().take_while(|c| *c == b'[').count() {
                        return Err("bad array dimensions".into());
                    }
                    let mut sizes = vec![0; rank];
                    for n in sizes.iter_mut().rev() {
                        let length = f.pop()?.int()?;
                        if length < 0 {
                            return self.raise("java/lang/NegativeArraySizeException");
                        }
                        *n = length as usize;
                        if *n > super::MAX_ARRAY_LEN {
                            return Err("negative or oversized array".into());
                        }
                    }
                    f.push(self.multi(desc, &sizes)?)?;
                }
                200 => {
                    let delta = f.i32()?;
                    f.jump(site, delta)?;
                }
                _ => return Err(format!("unsupported opcode {op:02x} at {site}")),
            }
        }
    }
}
