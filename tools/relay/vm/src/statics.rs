//! Optional, explicit per-session ownership of static fields. By default
//! all non-constant static state remains an external capability of the host.
//! Only pre-approved, already loaded classes can opt into first-use
//! initialization. No additional bytecode or dependencies are discovered.
use super::super::Ref;
use super::*;
use Value::{I, Null};

const ENUM: &str = "java/lang/Enum";
const ENUM_FIELD: u16 = 0x4000 | 0x08 | 0x10;
#[derive(Clone, Debug)]
struct EnumItem {
    owner: String,
    slot: u32,
    name: Value,
    ordinal: i32,
}

#[derive(Default)]
pub(super) struct Statics {
    pub(super) local: BTreeSet<String>,
    pub(super) delegated: BTreeSet<String>,
    approved: BTreeSet<String>,
    preparing: usize,
    values: BTreeMap<u32, Value>,
    enums: BTreeMap<Ref, EnumItem>,
    enum_maps: BTreeMap<Ref, String>,
    order: BTreeMap<String, Vec<Value>>,
}
impl Statics {
    pub(super) fn store(&mut self, slot: u32, value: Value) -> Res<()> {
        if self.values.len() >= 32768 && !self.values.contains_key(&slot) {
            return Err("isolated static field budget exhausted".into());
        }
        self.values.insert(slot, value);
        Ok(())
    }
    pub(super) fn value(&self, slot: u32, ty: Ty<'_>) -> Value {
        self.values
            .get(&slot)
            .copied()
            .unwrap_or_else(|| ty.default_value())
    }
    fn validate(&self, c: &Class) -> Res<()> {
        if c.parent() != Some(ENUM) {
            return Ok(());
        }
        let declared = c
            .fields
            .values()
            .filter(|f| f.flags & ENUM_FIELD == ENUM_FIELD)
            .count();
        let items = self
            .order
            .get(c.name())
            .map(Vec::as_slice)
            .unwrap_or_default();
        if items.len() != declared {
            return Err("enum constant count mismatch".into());
        }
        for &v in items {
            let info = self
                .enums
                .get(&v.reference()?)
                .ok_or("missing enum metadata")?;
            if self.values.get(&info.slot) != Some(&v) {
                return Err("enum field identity mismatch".into());
            }
        }
        Ok(())
    }
}

impl Session<'_> {
    /// Opt in before the first guest invocation. Only the exact named,
    /// already-loaded classes can initialize on first active use. Calls
    /// to all other owners retain the ordinary explicit initialization
    /// policy. Calling this method does not execute any guest bytecode.
    pub fn allow_initializers(&mut self, owners: &[&str]) -> Res<()> {
        self.guard(|s| {
            if s.calls != 0 || !s.initialized.is_empty() || !s.statics.delegated.is_empty() {
                return Err("select initializers before execution".into());
            }
            if owners.len() > MAX_CLASSES {
                return Err("initializer selection budget".into());
            }
            for &owner in owners {
                if s.vm.class(owner).is_none() {
                    return Err("initializer selection includes unloaded class".into());
                }
            }
            s.statics
                .approved
                .extend(owners.iter().map(|name| (*name).to_owned()));
            Ok(())
        })
    }
    pub(super) fn selected(&self, owner: &str) -> bool {
        self.statics.approved.contains(owner)
    }
    pub(super) fn first_use(&mut self, host: &mut dyn Host, owner: &str) -> Res<()> {
        if self.statics.approved.is_empty()
            || !self.selected(owner)
            || self.statics.local.contains(owner)
        {
            return Ok(());
        }
        if let Err(reason) = self.start_local(host, owner) {
            // This VM cannot model a permanently erroneous class loader.
            // A guest catch around getstatic or invokestatic must not expose
            // partially initialized state if a nested initializer failed.
            self.pending = None;
            return Err(format!("initializer failed for {owner}: {reason}"));
        }
        Ok(())
    }
    fn interface_order(
        &self,
        c: &Class,
        seen: &mut BTreeSet<String>,
        order: &mut Vec<String>,
        depth: usize,
    ) -> Res<()> {
        if depth >= MAX_DEPTH {
            return Err("initializer interface depth".into());
        }
        for owner in c.interfaces() {
            if !seen.insert(owner.to_owned()) {
                continue;
            }
            if seen.len() > 512 {
                return Err("initializer interface count".into());
            }
            let Some(interface) = self.vm.class(owner) else {
                continue;
            };
            if interface.flags & 0x200 == 0 {
                return Err("invalid superinterface kind".into());
            }
            self.interface_order(interface, seen, order, depth + 1)?;
            if self.selected(owner)
                && interface
                    .methods()
                    .any(|m| m.flags & (0x0002 | 0x0008 | 0x0400) == 0 && !m.name.starts_with('<'))
            {
                order.push(owner.to_owned());
            }
        }
        Ok(())
    }
    /// Explicitly claim the declared static fields of *one* approved class
    /// and run its own initializer once. Any superclass or dependency needed
    /// by this initializer must already be prepared or authorized by Host.
    /// A class whose static state was previously delegated cannot be claimed.
    pub fn initialize_local(&mut self, host: &mut dyn Host, owner: &str) -> Res<()> {
        self.guard(|s| s.start_local(host, owner))
    }
    fn start_local(&mut self, host: &mut dyn Host, owner: &str) -> Res<()> {
        let s = self;
        let c = s.vm.class(owner).ok_or("initializer class missing")?;
        if s.statics.local.contains(owner) {
            return Ok(());
        }
        if s.initialized.contains(owner) || s.statics.delegated.contains(owner) {
            return Err("static state already delegated".into());
        }
        if s.statics.preparing >= MAX_DEPTH {
            return Err("initializer nesting limit".into());
        }
        s.statics.preparing += 1;
        s.statics.local.insert(owner.to_owned());
        if !s.statics.approved.is_empty() && c.flags & 0x0200 == 0 {
            if let Some(parent) = c.parent() {
                s.first_use(host, parent)?;
            }
            let mut defaults = Vec::new();
            s.interface_order(c, &mut BTreeSet::new(), &mut defaults, 0)?;
            for interface in defaults {
                s.first_use(host, &interface)?;
            }
        }
        if c.has_static_initializer() {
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
        }
        s.statics.validate(c)?;
        s.initialized.insert(owner.to_owned());
        s.statics.preparing -= 1;
        Ok(())
    }
    /// Read a declared, locally initialized field. The operation has no
    /// implicit fallback to the host and never executes guest code.
    pub fn local_static(&mut self, owner: &str, name: &str, desc: &str) -> Res<Value> {
        if self.failed || !self.statics.local.contains(owner) || !self.initialized.contains(owner) {
            return Err("static state not ready".into());
        }
        let c = self.vm.class(owner).ok_or("static class missing")?;
        let f = c.field(name, desc).ok_or("declared static field missing")?;
        if f.flags & 8 == 0 {
            return Err("expected static field".into());
        }
        let ty = Ty::parse(desc)?;
        if let Some(ix) = f.constant {
            if matches!(c.constant(ix)?, Constant::Type(_)) {
                return Err("invalid static constant".into());
            }
            let v = self.constant(c, ix)?;
            self.check(&super::super::NoHost, v, ty)?;
            Ok(ty.narrow(v))
        } else {
            Ok(self.statics.value(f.slot, ty))
        }
    }
    fn register_enum(&mut self, v: Value, name: Value, ordinal: i32) -> Res<Option<()>> {
        let owner = self
            .vm
            .chain(self.class_of(v)?)
            .find(|c| c.parent() == Some(ENUM) && c.flags & 0x4000 != 0);
        let Some(c) = owner else { return Ok(None) };
        let owner = c.name();
        if !self.statics.local.contains(owner) {
            return Ok(None);
        }
        if self.initialized.contains(owner) || self.statics.enums.contains_key(&v.reference()?) {
            return Err("enum construction outside initializer".into());
        }
        let field = c
            .field(self.text(name)?, &format!("L{owner};"))
            .ok_or("unnamed enum constant")?;
        if field.flags & ENUM_FIELD != ENUM_FIELD {
            return Err("not an enum constant field".into());
        }
        let order = self.statics.order.entry(owner.to_owned()).or_default();
        if ordinal as usize != order.len() {
            return Err("enum declaration order mismatch".into());
        }
        order.push(v);
        self.statics.enums.insert(
            v.reference()?,
            EnumItem {
                owner: owner.to_owned(),
                name,
                slot: field.slot,
                ordinal,
            },
        );
        self.heap.allow_identity(v)?;
        Ok(Some(()))
    }
    pub(super) fn enum_map_init(&mut self, map: Value, token: Value) -> Res<()> {
        let name = self.heap.represented_type(token)?;
        if self.vm.enum_symbols_for(name).is_none() {
            let def = self
                .vm
                .class(name)
                .ok_or_else(|| format!("unbound class {name}"))?;
            if def.parent() != Some(ENUM) || def.flags & 0x4000 == 0 {
                return Err("EnumMap requires a verified enum class".into());
            }
        }
        if self
            .statics
            .enum_maps
            .insert(map.reference()?, name.into())
            .is_some()
        {
            return Err("EnumMap already initialized".into());
        }
        Ok(())
    }
    pub(super) fn enum_map_copy_domain(&mut self, map: Value, source: Value) -> Res<()> {
        let owner = if let Some(value) = self.statics.enum_maps.get(&source.reference()?) {
            value.clone()
        } else {
            let item = self
                .heap
                .rows(source)?
                .first()
                .ok_or("no EnumMap domain")?
                .0;
            self.statics
                .enums
                .get(&item.reference()?)
                .ok_or("expected enum keys")?
                .owner
                .clone()
        };
        if self
            .statics
            .enum_maps
            .insert(map.reference()?, owner)
            .is_some()
        {
            return Err("EnumMap already initialized".into());
        }
        Ok(())
    }
    pub(super) fn enum_key_order(&self, map: Value, key: Value) -> Res<Option<i32>> {
        let owner = self
            .statics
            .enum_maps
            .get(&map.reference()?)
            .ok_or("uninitialized enum map")?;
        Ok(key
            .reference()
            .ok()
            .and_then(|k| self.statics.enums.get(&k))
            .filter(|item| &item.owner == owner)
            .map(|item| item.ordinal))
    }
    pub(super) fn enum_intrinsic(
        &mut self,
        m: Member<'_>,
        recv: Option<Value>,
        args: &[Value],
    ) -> Res<Option<Option<Value>>> {
        if let Some(v) = recv {
            if m.owner == ENUM && m.name == "<init>" && m.desc == "(Ljava/lang/String;I)V" {
                let [name, I(ordinal)] = args else {
                    return Err("enum constructor descriptor".into());
                };
                return Ok(self.register_enum(v, *name, *ordinal)?.map(|_| None));
            }
            let Some(entry) = self.statics.enums.get(&v.reference()?) else {
                return Ok(None);
            };
            let out = match (m.name, m.desc, args) {
                ("name" | "toString", "()Ljava/lang/String;", []) => entry.name,
                ("ordinal", "()I", []) => I(entry.ordinal),
                ("getDeclaringClass", "()Ljava/lang/Class;", []) => {
                    self.heap.class_literal(&entry.owner)?
                }
                ("equals", "(Ljava/lang/Object;)Z", [x]) => I((*x == v) as i32),
                ("compareTo", "(Ljava/lang/Enum;)I" | "(Ljava/lang/Object;)I", [x]) => {
                    if *x == Null {
                        return self.raise("java/lang/NullPointerException");
                    }
                    let other = self.statics.enums.get(&x.reference()?);
                    if other.is_none_or(|o| o.owner != entry.owner) {
                        return self.raise("java/lang/ClassCastException");
                    }
                    I(entry.ordinal - other.ok_or("enum comparison")?.ordinal)
                }
                _ => return Ok(None),
            };
            return Ok(Some(Some(out)));
        }
        if let (
            ENUM,
            "valueOf",
            "(Ljava/lang/Class;Ljava/lang/String;)Ljava/lang/Enum;",
            [token, name],
        ) = (m.owner, m.name, m.desc, args)
        {
            if *token == Null || *name == Null {
                return self.raise("java/lang/NullPointerException");
            }
            let owner = self.represented_type(*token)?;
            if !self.statics.local.contains(owner) {
                return Ok(None);
            }
            let c = self.vm.class(owner).ok_or("enum class missing")?;
            if c.parent() != Some(ENUM) {
                return self.raise("java/lang/IllegalArgumentException");
            }
            let field = c
                .field(self.text(*name)?, &format!("L{owner};"))
                .filter(|f| f.flags & ENUM_FIELD == ENUM_FIELD);
            let Some(&v) = field.and_then(|f| self.statics.values.get(&f.slot)) else {
                return self.raise("java/lang/IllegalArgumentException");
            };
            if !self.statics.enums.contains_key(&v.reference()?) {
                return Err("enum not initialized".into());
            }
            return Ok(Some(Some(v)));
        }
        Ok(None)
    }
}

// Catalog enums cannot run user-defined initializers or obtain native handles.
// Allocate only the constants touched by this call, preserving JVM identity.
impl Session<'_> {
    pub(super) fn external_enum_value(&mut self, owner: &str, key: &str) -> Res<Option<Value>> {
        let Some(symbols) = self.vm.enum_symbols_for(owner) else {
            return Ok(None);
        };
        if symbols.len() > 16384 {
            return Err("enum domain budget".into());
        }
        self.charge(symbols.len() / 8 + 1)?;
        let Some(ordinal) = symbols.split(',').position(|name| name == key) else {
            return Ok(None);
        };
        if ordinal >= 1024 {
            return Err("enum ordinal budget".into());
        }
        let v = self.heap.external(owner, 0xe000_0000 + ordinal as u32)?;
        let r = v.reference()?;
        if !self.statics.enums.contains_key(&r) {
            let name = self.heap.string(key)?;
            self.statics.enums.insert(
                r,
                EnumItem {
                    owner: owner.to_string(),
                    name,
                    slot: u32::MAX,
                    ordinal: ordinal as i32,
                },
            );
            self.heap.allow_identity(v)?;
        }
        Ok(Some(v))
    }
    pub(super) fn external_enum_method(
        &mut self,
        m: Member<'_>,
        recv: Option<Value>,
        args: &[Value],
    ) -> Res<Option<Option<Value>>> {
        if self.vm.enum_symbols.is_none() {
            return Ok(None);
        }
        // The fixed 3D ordering is the Direction catalog's declaration order.
        if m.owner == "net/minecraft/core/Direction"
            && self.vm.enum_symbols_for(m.owner) == Some("DOWN,UP,NORTH,SOUTH,WEST,EAST")
        {
            match (m.name, m.desc, recv, args) {
                ("get3DDataValue", "()I", Some(v), []) => {
                    let item = self
                        .statics
                        .enums
                        .get(&v.reference()?)
                        .filter(|e| e.owner == m.owner)
                        .ok_or("direction item")?;
                    return Ok(Some(Some(I(item.ordinal))));
                }
                ("from3DDataValue", "(I)Lnet/minecraft/core/Direction;", None, [I(i)]) => {
                    let key =
                        ["DOWN", "UP", "NORTH", "SOUTH", "WEST", "EAST"][i.rem_euclid(6) as usize];
                    return Ok(Some(self.external_enum_value(m.owner, key)?));
                }
                _ => {}
            }
        }
        let owner = match (m.owner, m.name, m.desc, recv, args) {
            ("java/lang/Class", "getEnumConstants", "()[Ljava/lang/Object;", Some(token), []) => {
                self.heap.represented_type(token)?.to_owned()
            }
            (
                ENUM,
                "valueOf",
                "(Ljava/lang/Class;Ljava/lang/String;)Ljava/lang/Enum;",
                None,
                [token, _],
            ) if *token != Null => self.heap.represented_type(*token)?.to_owned(),
            (t, "valueOf", sig, None, [_])
                if self.vm.enum_symbols_for(t).is_some()
                    && sig == format!("(Ljava/lang/String;)L{t};") =>
            {
                t.to_owned()
            }
            (t, "values", sig, None, [])
                if self.vm.enum_symbols_for(t).is_some() && sig == format!("()[L{t};") =>
            {
                t.to_owned()
            }
            ("java/lang/Class", "isEnum", "()Z", Some(token), [])
                if self
                    .vm
                    .enum_symbols_for(self.heap.represented_type(token)?)
                    .is_some() =>
            {
                return Ok(Some(Some(I(1))));
            }
            _ => return Ok(None),
        };
        let Some(symbols) = self.vm.enum_symbols_for(&owner) else {
            return Ok(None);
        };
        if m.name == "valueOf" {
            let v = *args.last().ok_or("enum name")?;
            if v == Null {
                return self.raise("java/lang/NullPointerException");
            }
            let name = self.heap.text(v)?.to_owned();
            let Some(v) = self.external_enum_value(&owner, &name)? else {
                return self.raise("java/lang/IllegalArgumentException");
            };
            return Ok(Some(Some(v)));
        }
        let mut values = Vec::new();
        for key in symbols.split(',').filter(|v| !v.is_empty()) {
            values.push(
                self.external_enum_value(&owner, key)?
                    .ok_or("missing enum value")?,
            );
        }
        Ok(Some(Some(
            self.heap.array(&format!("[L{owner};"), &values)?,
        )))
    }
}
