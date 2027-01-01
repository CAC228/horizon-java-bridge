//! A bounded interpreter over preselected Java class files. No classpath,
//! implicit initialization, file access, reflection, JNI, networking, class
//! generation or native fallback. A Host must explicitly implement each
//! binding. Use a fresh host and session per transaction, and commit effects
//! only after every call succeeds. An execution error poisons the session.
#![forbid(unsafe_code)]
mod class;
mod frame;
mod heap;
mod machine;
mod math;
mod pattern;
mod types;

pub use class::{BusRegistration, Class, EventOrder, FieldInfo, Instruction, Member, MethodInfo};
pub use heap::{Heap, Ref, Value};
pub use machine::{Session, Translations, Vm};
pub type Result<T> = std::result::Result<T, String>;
pub(crate) type Res<T> = Result<T>;

pub const MAX_FUEL: u32 = 131_072;
pub const MAX_CLASS_BYTES: usize = 4 * 1024 * 1024;
/// Limit for a complete method descriptor, including all argument owners.
/// A separate bound of 255 argument slots still applies.
pub const MAX_METHOD_DESCRIPTOR_BYTES: usize = 4096;
pub const MAX_PACKAGE_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_CLASSES: usize = 512;
pub const MAX_OBJECTS: usize = 2048;
pub const MAX_ARRAY_LEN: usize = 16384;
pub const MAX_DEPTH: usize = 24;

/// Hosts should match the complete (owner, name, descriptor, receiver) tuple.
/// Returned values are type-checked by the VM. Never map arbitrary guest names
/// to external resources. Store proposed writes locally until the call succeeds.
pub trait Host {
    fn registered_field(&mut self, _h: &mut Heap, _m: Member<'_>) -> Result<Option<Value>> {
        Ok(None)
    }
    /// Explicit opt-in for invoking a linked interface's default implementation
    /// on a host-backed receiver. The generic default keeps legacy dispatch.
    /// This does not grant guest code access to an arbitrary native method.
    fn use_interface_default(&self, _heap: &Heap, _receiver: Value, _method: Member<'_>) -> bool {
        false
    }
    /// Session-local registries may request lazy initialization of linked
    /// registrar classes, followed by bounded Supplier.get calls. Unresolved
    /// or empty registries are not approximated by an empty stream.
    fn static_binding(&mut self, _heap: &Heap, _field: Member<'_>, _v: Value) -> Result<()> {
        Ok(())
    }
    fn registry_classes(&mut self, _heap: &Heap, _id: u32) -> Result<Option<Vec<String>>> {
        Ok(None)
    }
    fn registry_suppliers(&self, _id: u32) -> Result<Vec<Value>> {
        Err("unknown registry".into())
    }
    fn publish_registry(&mut self, _id: u32, _values: Vec<Value>) -> Result<()> {
        Err("unknown registry".into())
    }
    fn registry_values(&self, _id: u32) -> Option<&[Value]> {
        None
    }
    /// True only when the identified world has been checked and the key
    /// does not exist. No implicit empty world on error or lack of support.
    fn restored_record(
        &mut self,
        _h: &mut Heap,
        _name: &str,
    ) -> Result<Option<(Value, Value, String)>> {
        Ok(None)
    }
    fn missing_saved_record(&self, _key: &str) -> bool {
        false
    }
    /// Bounded read-only palette for an actual section. The predicate stays
    /// inside the interpreter and shares the enclosing listener's fuel.
    fn section_palette(&mut self, _heap: &mut Heap, _section: Value) -> Result<Vec<Value>> {
        Err("unavailable section palette".into())
    }
    fn allocate(&mut self, _heap: &mut Heap, owner: &str) -> Result<Value> {
        Err(format!("unbound allocation {owner}"))
    }
    fn invoke(
        &mut self,
        _heap: &mut Heap,
        m: Member<'_>,
        _receiver: Option<Value>,
        _args: &[Value],
    ) -> Result<Option<Value>> {
        Err(format!("unbound call {}.{}{}", m.owner, m.name, m.desc))
    }
    fn read(&mut self, _heap: &mut Heap, m: Member<'_>, _receiver: Option<Value>) -> Result<Value> {
        Err(format!("unbound read {}.{}:{}", m.owner, m.name, m.desc))
    }
    fn write(
        &mut self,
        _heap: &mut Heap,
        m: Member<'_>,
        _receiver: Option<Value>,
        _value: Value,
    ) -> Result<()> {
        Err(format!("unbound write {}.{}:{}", m.owner, m.name, m.desc))
    }
    /// Explicit additional supertypes of opaque references.
    fn is_instance(&self, _heap: &Heap, _value: Value, _owner: &str) -> bool {
        false
    }
}
/// Denies non-intrinsic external methods, fields and additional supertypes.
#[derive(Default, Debug)]
pub struct NoHost;
impl Host for NoHost {}
