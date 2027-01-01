//! Bounded class-file decoder derived from native264/grid264/src/guest/class.rs.
//! Class loading never executes initializers or follows references on disk.
use super::types::{Sig, Ty, member, owner};
use super::{MAX_CLASS_BYTES, Res, Value};
use std::collections::BTreeMap;

#[path = "discovery.rs"]
mod discovery;
pub use discovery::{BusRegistration, EventOrder, Instruction};
const SUBSCRIBE: &str = "Lnet/neoforged/bus/api/SubscribeEvent;";
#[derive(Debug)]
enum Item {
    Hole,
    Text(Box<[u8]>),
    Number(Value),
    Class(u16),
    String(u16),
    Handle(u8, u16),
    MethodType(u16),
    InvokeDynamic(u16, u16),
    NameType(u16, u16),
    Member(u8, u16, u16),
}
#[derive(Debug)]
pub struct Class {
    pub major: u16,
    pub bus_registration: Option<BusRegistration>,
    name: String,
    pub(super) parent: Option<String>,
    pub(super) interfaces: Vec<String>,
    pub(super) symbols: usize,
    pub(super) flags: u16,
    pub(super) source_len: usize,
    pub(super) fields: BTreeMap<(String, String), Field>,
    pool: Vec<Item>,
    bootstraps: Vec<(u16, Vec<u16>)>,
    record: Option<Box<[(u16, u16)]>>,
    inner_name: Option<u16>,
    methods: BTreeMap<(String, String), Method>,
}
#[derive(Debug)]
pub(super) struct Field {
    pub slot: u32,
    pub flags: u16,
    pub constant: Option<u16>,
}
#[derive(Debug)]
pub(super) struct Method {
    pub flags: u16,
    pub subscribed: bool,
    pub order: Option<EventOrder>,
    pub body: Option<Body>,
}
#[derive(Debug)]
pub(super) struct Body {
    pub stack: u16,
    pub locals: u16,
    pub code: Box<[u8]>,
    pub handlers: Box<[Handler]>,
    pub has_handlers: bool,
    pub starts: Option<Box<[bool]>>,
}
#[derive(Debug, Clone, Copy)]
pub(super) struct Handler {
    pub start: u16,
    pub end: u16,
    pub target: u16,
    pub catch: u16,
}
#[derive(Debug)]
pub struct FieldInfo<'a> {
    pub name: &'a str,
    pub descriptor: &'a str,
    pub is_static: bool,
    pub flags: u16,
    pub constant: bool,
}
#[derive(Debug)]
pub struct MethodInfo<'a> {
    pub flags: u16,
    pub supported_body: bool,
    pub name: &'a str,
    pub descriptor: &'a str,
    pub is_static: bool,
    pub subscribed: bool,
    pub order: Option<EventOrder>,
    pub code_bytes: usize,
    pub has_handlers: bool,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct Member<'a> {
    pub owner: &'a str,
    pub name: &'a str,
    pub desc: &'a str,
}

#[derive(Clone, Copy)]
struct Reader<'a>(&'a [u8]);
// Decode Java's modified UTF-8 once. Invalid strings are kept as unusable
// pool entries, so an unreachable constant does not poison unrelated code.
fn utf8(data: &[u8]) -> Option<Box<[u8]>> {
    if data
        .iter()
        .all(|&b| b != 0 && b < 240 && b != 0xc0 && b != 0xed)
    {
        return std::str::from_utf8(data).ok().map(|_| data.into());
    }
    let mut units = Vec::with_capacity(data.len());
    let mut bytes = data.iter().copied();
    while let Some(a) = bytes.next() {
        let more = |bytes: &mut std::iter::Copied<std::slice::Iter<'_, u8>>| {
            let b = bytes.next()?;
            (b & 0xc0 == 0x80).then_some((b & 63) as u16)
        };
        let unit = match a {
            1..=0x7f => a as u16,
            0xc0 if bytes.next() == Some(0x80) => 0,
            0xc2..=0xdf => ((a as u16 & 31) << 6) | more(&mut bytes)?,
            0xe0..=0xef => {
                let n = ((a as u16 & 15) << 12) | (more(&mut bytes)? << 6) | more(&mut bytes)?;
                if n < 2048 {
                    return None;
                }
                n
            }
            _ => return None,
        };
        units.push(unit);
    }
    String::from_utf16(&units)
        .ok()
        .map(|s| s.into_bytes().into_boxed_slice())
}
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Res<&'a [u8]> {
        let (part, rest) = self.0.split_at_checked(n).ok_or("truncated class")?;
        self.0 = rest;
        Ok(part)
    }
    fn u1(&mut self) -> Res<u8> {
        Ok(self.take(1)?[0])
    }
    fn u2(&mut self) -> Res<u16> {
        Ok(u16::from_be_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn u4(&mut self) -> Res<u32> {
        Ok(u32::from_be_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn u8(&mut self) -> Res<u64> {
        Ok(u64::from_be_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn end(&self) -> Res<()> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err("trailing class or attribute data".into())
        }
    }
    fn attr(&mut self) -> Res<(u16, Self)> {
        let id = self.u2()?;
        let n = self.u4()? as usize;
        Ok((id, Self(self.take(n)?)))
    }
    fn skip_attrs(&mut self) -> Res<()> {
        for _ in 0..self.u2()? {
            self.attr()?;
        }
        Ok(())
    }
    fn pool(&mut self) -> Res<Vec<Item>> {
        let count = self.u2()? as usize;
        if count == 0 || count > 32_768 {
            return Err("constant pool limit".into());
        }
        let mut pool = Vec::with_capacity(count);
        pool.push(Item::Hole);
        while pool.len() < count {
            let tag = self.u1()?;
            let entry = match tag {
                1 => {
                    let len = self.u2()?;
                    utf8(self.take(len.into())?).map_or(Item::Hole, Item::Text)
                }
                3 => Item::Number(Value::I(self.u4()? as i32)),
                4 => Item::Number(Value::F(f32::from_bits(self.u4()?))),
                5 => Item::Number(Value::J(self.u8()? as i64)),
                6 => Item::Number(Value::D(f64::from_bits(self.u8()?))),
                7 => Item::Class(self.u2()?),
                8 => Item::String(self.u2()?),
                16 => Item::MethodType(self.u2()?),
                19 | 20 => {
                    self.take(2)?;
                    Item::Hole
                }
                9..=11 => Item::Member(tag, self.u2()?, self.u2()?),
                12 => Item::NameType(self.u2()?, self.u2()?),
                15 => Item::Handle(self.u1()?, self.u2()?),
                18 => Item::InvokeDynamic(self.u2()?, self.u2()?),
                17 => {
                    self.take(4)?;
                    Item::Hole
                }
                _ => return Err(format!("invalid constant pool tag {tag}")),
            };
            pool.push(entry);
            if tag == 5 || tag == 6 {
                pool.push(Item::Hole);
            }
        }
        if pool.len() != count {
            return Err("invalid wide constant".into());
        }
        Ok(pool)
    }
    fn annotation(&mut self, depth: u8) -> Res<u16> {
        if depth > 16 {
            return Err("annotation recursion".into());
        }
        let ty = self.u2()?;
        for _ in 0..self.u2()? {
            self.u2()?;
            self.element(depth + 1)?;
        }
        Ok(ty)
    }
    fn element(&mut self, depth: u8) -> Res<()> {
        if depth > 16 {
            return Err("annotation recursion".into());
        }
        match self.u1()? {
            b'e' => {
                self.take(4)?;
            }
            b'@' => {
                self.annotation(depth + 1)?;
            }
            b'[' => {
                for _ in 0..self.u2()? {
                    self.element(depth + 1)?;
                }
            }
            b'B' | b'C' | b'D' | b'F' | b'I' | b'J' | b'S' | b'Z' | b's' | b'c' => {
                self.u2()?;
            }
            _ => return Err("annotation type".into()),
        }
        Ok(())
    }
    fn body(mut self) -> Res<Body> {
        let stack = self.u2()?;
        let locals = self.u2()?;
        let n = self.u4()? as usize;
        if !(1..=65535).contains(&n) {
            return Err("bad Code length".into());
        }
        let code = self.take(n)?;
        let count = self.u2()?;
        let mut handlers = Vec::new();
        let mut starts = boundaries(code);
        if count > 256 {
            self.take(8 * count as usize)?;
            starts = None;
        } else {
            for _ in 0..count {
                let h = Handler {
                    start: self.u2()?,
                    end: self.u2()?,
                    target: self.u2()?,
                    catch: self.u2()?,
                };
                if let Some(valid) = &starts {
                    let at = |pc: u16| valid.get(pc as usize) == Some(&true);
                    if stack == 0
                        || h.start >= h.end
                        || !at(h.start)
                        || !(at(h.end) || h.end as usize == n)
                        || !at(h.target)
                    {
                        starts = None;
                    }
                }
                handlers.push(h);
            }
        }
        self.skip_attrs()?;
        self.end()?;
        Ok(Body {
            stack,
            locals,
            code: code.into(),
            has_handlers: count != 0,
            handlers: handlers.into_boxed_slice(),
            starts,
        })
    }
}
use super::frame::boundaries;
impl Class {
    pub fn parent(&self) -> Option<&str> {
        self.parent.as_deref()
    }
    pub fn interfaces(&self) -> impl Iterator<Item = &str> {
        self.interfaces.iter().map(|s| s.as_str())
    }
    pub fn has_static_initializer(&self) -> bool {
        self.lookup("<clinit>", "()V").is_some()
    }
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn fields(&self) -> impl Iterator<Item = FieldInfo<'_>> {
        self.fields.iter().map(|((name, descriptor), f)| FieldInfo {
            name,
            descriptor,
            is_static: f.flags & 8 != 0,
            flags: f.flags,
            constant: f.constant.is_some(),
        })
    }
    pub fn methods(&self) -> impl Iterator<Item = MethodInfo<'_>> {
        self.methods
            .iter()
            .map(|((name, descriptor), m)| MethodInfo {
                flags: m.flags,
                supported_body: m.flags & (0x100 | 0x400) == 0
                    && m.body
                        .as_ref()
                        .is_some_and(|b| b.starts.is_some() && b.stack <= 512 && b.locals <= 512),
                name,
                descriptor,
                is_static: m.flags & 8 != 0,
                subscribed: m.subscribed,
                order: m.order,
                code_bytes: m.body.as_ref().map_or(0, |b| b.code.len()),
                has_handlers: m.body.as_ref().is_some_and(|b| b.has_handlers),
            })
    }
    pub(super) fn lookup(&self, name: &str, desc: &str) -> Option<&Method> {
        self.methods.get(&(name.to_string(), desc.to_string()))
    }
    pub(super) fn field(&self, name: &str, desc: &str) -> Option<&Field> {
        self.fields.get(&(name.to_string(), desc.to_string()))
    }
    pub(super) fn constant<'a>(&'a self, i: u16) -> Res<Constant<'a>> {
        Ok(match self.item(i)? {
            Item::Number(v) => Constant::Number(*v),
            Item::Class(ix) => {
                let name = self.text(*ix)?;
                owner_check(name)?;
                Constant::Type(name)
            }
            Item::String(text) => {
                let Item::Text(bytes) = self.item(*text)? else {
                    return Err("invalid String constant".into());
                };
                if bytes.len() > 4096 {
                    return Err("invalid String or text limit".into());
                }
                Constant::Text(
                    std::str::from_utf8(bytes).map_err(|_| "not a supported UTF-8 literal")?,
                )
            }
            _ => return Err("unsupported constant type".into()),
        })
    }
    pub(super) fn member_tag(&self, i: u16) -> Res<u8> {
        let Item::Member(tag, _, _) = self.item(i)? else {
            return Err("expected member".into());
        };
        Ok(*tag)
    }
    fn item(&self, i: u16) -> Res<&Item> {
        self.pool
            .get(i as usize)
            .ok_or_else(|| "invalid constant index".into())
    }
    fn text(&self, i: u16) -> Res<&str> {
        let Item::Text(bytes) = self.item(i)? else {
            return Err("expected symbol".into());
        };
        if bytes.is_empty()
            || bytes.len() > super::MAX_METHOD_DESCRIPTOR_BYTES
            || bytes.contains(&0)
        {
            return Err("empty, oversized or NUL-containing symbol".into());
        }
        std::str::from_utf8(bytes).map_err(|_| "invalid symbol".into())
    }
    pub(super) fn class(&self, i: u16) -> Res<&str> {
        match self.item(i)? {
            Item::Class(name) => self.text(*name),
            _ => Err("expected class".into()),
        }
    }
    pub(super) fn member(&self, i: u16, field: bool) -> Res<Member<'_>> {
        let Item::Member(tag, owner, nat) = *self.item(i)? else {
            return Err("member reference".into());
        };
        if field != (tag == 9) {
            return Err("wrong member kind".into());
        }
        let Item::NameType(name, desc) = *self.item(nat)? else {
            return Err("expected name and type".into());
        };
        owner_check(self.class(owner)?)?;
        member(self.text(name)?)?;
        Ok(Member {
            owner: self.class(owner)?,
            name: self.text(name)?,
            desc: self.text(desc)?,
        })
    }
    fn symbol_bytes(&mut self, n: usize) -> Res<()> {
        self.symbols += n;
        if self.symbols > 2 * 1024 * 1024 {
            return Err("expanded name budget".into());
        }
        Ok(())
    }
    pub fn parse(bytes: &[u8]) -> Res<Self> {
        if bytes.len() > MAX_CLASS_BYTES {
            return Err("class size limit".into());
        }
        let mut r = Reader(bytes);
        if r.u4()? != 0xcafebabe {
            return Err("not a class file".into());
        }
        let minor = r.u2()?;
        let major = r.u2()?;
        if !(45..=65).contains(&major) || minor == 0xffff {
            return Err(format!("unsupported class version {major}.{minor}"));
        }
        let mut class = Self {
            major,
            bus_registration: None,
            name: String::new(),
            parent: None,
            interfaces: Vec::new(),
            symbols: 0,
            flags: 0,
            source_len: bytes.len(),
            fields: BTreeMap::new(),
            pool: r.pool()?,
            methods: BTreeMap::new(),
            bootstraps: Vec::new(),
            record: None,
            inner_name: None,
        };
        class.flags = r.u2()?;
        class.name = class.class(r.u2()?)?.to_string();
        owner(&class.name)?;
        let parent = r.u2()?;
        if parent != 0 {
            let super_name = class.class(parent)?;
            owner(super_name)?;
            if super_name == class.name {
                return Err("cyclic superclass".into());
            }
            class.parent = Some(super_name.to_owned());
        } else if class.name != "java/lang/Object" && class.name != "module-info" {
            return Err("missing parent".into());
        }
        let interfaces = r.u2()?;
        if interfaces > 256 {
            return Err("interface limit".into());
        }
        for _ in 0..interfaces {
            let it = class.class(r.u2()?)?;
            owner(it)?;
            if class.name == it || class.interfaces.iter().any(|x| x == it) {
                return Err("duplicate or cyclic interface".into());
            }
            class.interfaces.push(it.to_owned());
        }
        let fields = r.u2()?;
        if fields > 4096 {
            return Err("field limit".into());
        }
        for _ in 0..fields {
            let flags = r.u2()?;
            let name = r.u2()?;
            let ty = r.u2()?;
            member(class.text(name)?)?;
            Ty::parse(class.text(ty)?)?;
            class.symbol_bytes(class.text(name)?.len() + class.text(ty)?.len())?;
            let mut field = Field {
                slot: 0,
                flags,
                constant: None,
            };
            for _ in 0..r.u2()? {
                let (id, mut attr) = r.attr()?;
                if class.text(id)? == "ConstantValue" {
                    if field.constant.is_some() {
                        return Err("duplicate constant".into());
                    }
                    field.constant = Some(attr.u2()?);
                    attr.end()?;
                }
            }
            let key = (class.text(name)?.to_owned(), class.text(ty)?.to_owned());
            if class.fields.insert(key, field).is_some() {
                return Err("duplicate field".into());
            }
        }
        let methods = r.u2()?;
        if methods > 4096 {
            return Err("method limit".into());
        }
        for _ in 0..methods {
            let flags = r.u2()?;
            let name = class.text(r.u2()?)?.to_string();
            let desc = class.text(r.u2()?)?.to_string();
            member(&name)?;
            let signature = Sig::parse(&desc)?;
            if (name == "<init>" && (signature.result.is_some() || flags & 8 != 0))
                || (name == "<clinit>" && (desc != "()V" || flags & 8 == 0))
            {
                return Err("invalid special signature".into());
            }
            class.symbol_bytes(name.len() + desc.len())?;
            let mut method = Method {
                flags,
                subscribed: false,
                order: None,
                body: None,
            };
            for _ in 0..r.u2()? {
                let (id, mut attr) = r.attr()?;
                match class.text(id)? {
                    "Code" => {
                        if method.body.is_some() {
                            return Err("duplicate Code".into());
                        }
                        method.body = Some(attr.body()?);
                    }
                    "RuntimeVisibleAnnotations" => {
                        for _ in 0..attr.u2()? {
                            let mut raw = Reader(attr.0);
                            if class.text(attr.annotation(0)?)? == SUBSCRIBE {
                                if method.subscribed {
                                    return Err("duplicate subscriber".into());
                                }
                                method.subscribed = true;
                                method.order = class.event_order(&mut raw).ok();
                            }
                        }
                        attr.end()?;
                    }
                    _ => {}
                }
            }
            if class.methods.insert((name, desc), method).is_some() {
                return Err("duplicate method".into());
            }
        }
        let mut has_bootstrap = false;
        for _ in 0..r.u2()? {
            let (id, mut attr) = r.attr()?;
            if class.text(id)? == "BootstrapMethods" {
                if has_bootstrap {
                    return Err("duplicate BootstrapMethods".into());
                }
                has_bootstrap = true;
                let count = attr.u2()?;
                if count > 4096 {
                    return Err("bootstrap count limit".into());
                }
                for _ in 0..count {
                    let handle = attr.u2()?;
                    let n = attr.u2()?;
                    if n > 256 {
                        return Err("bootstrap arguments limit".into());
                    }
                    let mut args = Vec::with_capacity(n as usize);
                    for _ in 0..n {
                        args.push(attr.u2()?);
                    }
                    class.bootstraps.push((handle, args));
                }
                attr.end()?;
            } else if class.text(id)? == "RuntimeVisibleAnnotations" {
                for _ in 0..attr.u2()? {
                    let mut raw = Reader(attr.0);
                    if class.text(attr.annotation(0)?)?
                        == "Lnet/neoforged/fml/common/EventBusSubscriber;"
                    {
                        if class.bus_registration.is_some() {
                            return Err("duplicate event bus registration".into());
                        }
                        class.bus_registration = class.registration(&mut raw).ok();
                    }
                }
                attr.end()?;
            } else if class.text(id)? == "Record" {
                if class.record.is_some() {
                    return Err("duplicate Record attribute".into());
                }
                let count = attr.u2()?;
                if count > 255 {
                    return Err("record component limit".into());
                }
                let mut fields = Vec::with_capacity(count as usize);
                for _ in 0..count {
                    fields.push((attr.u2()?, attr.u2()?));
                    attr.skip_attrs()?;
                }
                attr.end()?;
                class.record = Some(fields.into_boxed_slice());
            } else if class.text(id)? == "InnerClasses" {
                let count = attr.u2()?;
                for _ in 0..count {
                    let inner = attr.u2()?;
                    attr.u2()?;
                    let name = attr.u2()?;
                    attr.u2()?;
                    if class.class(inner)? == class.name() && name != 0 {
                        if class.inner_name.is_some() {
                            return Err("duplicate member class info".into());
                        }
                        class.inner_name = Some(name)
                    }
                }
                attr.end()?;
            }
        }
        r.end()?;
        // Unsupported bootstrap methods fail the whole calling body before
        // host effects, even if a particular input would skip their branch.
        // Cache by pool entry to avoid repeatedly decoding a malicious site.
        let mut methods = std::mem::take(&mut class.methods);
        let mut sites = vec![None; class.pool.len()];
        for method in methods.values_mut() {
            let Some(b) = &mut method.body else { continue };
            if b.handlers.iter().any(|h| {
                h.catch != 0 && class.class(h.catch).and_then(super::types::owner).is_err()
            }) {
                b.starts = None;
            }
            if let Some(starts) = &b.starts {
                let invalid = starts.iter().enumerate().any(|(pos, start)| {
                    if !*start || b.code[pos] != 186 {
                        return false;
                    }
                    let ix = u16::from_be_bytes([b.code[pos + 1], b.code[pos + 2]]);
                    let Some(slot) = sites.get_mut(ix as usize) else {
                        return true;
                    };
                    !*slot.get_or_insert_with(|| super::machine::accepts_site(&class, ix))
                });
                if invalid {
                    b.starts = None;
                }
            }
        }
        class.methods = methods;
        Ok(class)
    }
}

pub(super) enum Constant<'a> {
    Number(Value),
    Text(&'a str),
    Type(&'a str),
}
fn owner_check(name: &str) -> Res<()> {
    if name.starts_with('[') {
        Ty::parse(name)?;
        Ok(())
    } else {
        owner(name)
    }
}

pub(super) struct Dynamic<'a> {
    pub name: &'a str,
    pub desc: &'a str,
    pub bootstrap: Member<'a>,
    pub args: &'a [u16],
}
impl Class {
    pub(super) fn simple_name(&self) -> Res<&str> {
        let name = if let Some(index) = self.inner_name {
            self.text(index)?
        } else {
            self.name().rsplit('/').next().ok_or("missing class name")?
        };
        member(name)?;
        Ok(name)
    }
    pub(super) fn record_members(&self, d: &Dynamic<'_>) -> Res<Vec<Member<'_>>> {
        if self.parent() != Some("java/lang/Record") || self.flags & 0x0610 != 0x10 {
            return Err("not a concrete final record".into());
        }
        let fields = self.record.as_deref().ok_or("missing Record attribute")?;
        let [class, names, handles @ ..] = d.args else {
            return Err("missing record bootstrap arguments".into());
        };
        if self.class(*class)? != self.name() || fields.len() != handles.len() {
            return Err("record owner or arity".into());
        }
        let Constant::Text(names) = self.constant(*names)? else {
            return Err("record component list".into());
        };
        let mut keys = names.split(';');
        let mut out = Vec::with_capacity(fields.len());
        let mut seen = std::collections::BTreeSet::new();
        for (&(name, desc), &handle) in fields.iter().zip(handles) {
            let Item::Handle(1, index) = *self.item(handle)? else {
                return Err("record component requires REF_getField".into());
            };
            let m = self.member(index, true)?;
            let f = self.field(m.name, m.desc).ok_or("missing record field")?;
            if m.owner != self.name()
                || m.name != self.text(name)?
                || m.desc != self.text(desc)?
                || f.flags & 0x1f != 0x12
                || keys.next() != Some(m.name)
                || !seen.insert(m.name)
            {
                return Err("record field mismatch".into());
            }
            out.push(m);
        }
        if fields.is_empty() && !names.is_empty() || !fields.is_empty() && keys.next().is_some() {
            return Err("record component count".into());
        }
        Ok(out)
    }
    pub(super) fn handle(&self, index: u16) -> Res<(u8, Member<'_>)> {
        let Item::Handle(kind, member) = *self.item(index)? else {
            return Err("expected method handle".into());
        };
        let m = self.member(member, false)?;
        if !matches!(
            (kind, self.member_tag(member)?),
            (5 | 8, 10) | (6 | 7, 10 | 11) | (9, 11)
        ) || ((kind == 8) != (m.name == "<init>"))
            || m.name == "<clinit>"
        {
            return Err("unsupported or inconsistent method handle".into());
        }
        Ok((kind, m))
    }
    pub(super) fn method_type(&self, index: u16) -> Res<&str> {
        let Item::MethodType(desc) = *self.item(index)? else {
            return Err("expected method type".into());
        };
        self.text(desc)
    }
    pub(super) fn dynamic(&self, index: u16) -> Res<Dynamic<'_>> {
        let Item::InvokeDynamic(ix, nt) = *self.item(index)? else {
            return Err("expected invoke dynamic".into());
        };
        let Item::NameType(name, desc) = *self.item(nt)? else {
            return Err("expected method name and descriptor".into());
        };
        let (handle, args) = self
            .bootstraps
            .get(ix as usize)
            .ok_or("missing bootstrap")?;
        let (kind, bootstrap) = self.handle(*handle)?;
        if kind != 6 {
            return Err("bootstrap must be static".into());
        }
        let name = self.text(name)?;
        member(name)?;
        if name.starts_with('<') {
            return Err("invalid dynamic name".into());
        }
        Ok(Dynamic {
            name,
            desc: self.text(desc)?,
            bootstrap,
            args,
        })
    }
}
