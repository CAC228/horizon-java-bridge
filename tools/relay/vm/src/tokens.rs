//! Class literals are inert symbols. Only basic identity, assignability,
//! array component and name operations are supported. No dynamic linking,
//! reflective invocation or resource access is performed.
use super::*;
use Value::{I, Null};
const CLASS: &str = "java/lang/Class";
pub(super) fn primitive(owner: &str) -> Option<&'static str> {
    Some(match owner {
        "java/lang/Integer" => "int",
        "java/lang/Long" => "long",
        "java/lang/Short" => "short",
        "java/lang/Byte" => "byte",
        "java/lang/Boolean" => "boolean",
        "java/lang/Character" => "char",
        "java/lang/Float" => "float",
        "java/lang/Double" => "double",
        "java/lang/Void" => "void",
        _ => return None,
    })
}
fn primitive_name(tag: &str) -> Option<&'static str> {
    Some(match tag {
        "B" => "byte",
        "C" => "char",
        "Z" => "boolean",
        "S" => "short",
        "I" => "int",
        "J" => "long",
        "F" => "float",
        "D" => "double",
        _ => return None,
    })
}
impl Session<'_> {
    pub fn class_literal(&mut self, owner: &str) -> Res<Value> {
        self.heap.class_literal(owner)
    }
    pub fn represented_type(&self, v: Value) -> Res<&str> {
        self.heap.represented_type(v)
    }
    pub(super) fn token_intrinsic(
        &mut self,
        host: &dyn Host,
        m: Member<'_>,
        recv: Option<Value>,
        args: &[Value],
    ) -> Res<Option<Option<Value>>> {
        let Some(v) = recv else { return Ok(None) };
        if m.owner == "java/lang/Object" && m.name == "getClass" && m.desc == "()Ljava/lang/Class;"
        {
            if self.heap.id(v).is_ok() || self.heap.closure(v).is_some() {
                return Ok(None);
            }
            let owner = self.class_of(v)?.to_owned();
            // The internals of collection views intentionally hide their
            // implementation classes. Do not invent a class for them.
            if matches!(
                owner.as_str(),
                "java/util/List"
                    | "java/util/stream/Stream"
                    | "java/util/stream/IntStream"
                    | "java/util/Comparator"
                    | "java/util/Set"
                    | "java/util/Map"
                    | "java/util/Iterator"
                    | "java/util/Collection"
                    | "java/util/Map$Entry"
            ) {
                return Ok(None);
            }
            return Ok(Some(Some(self.heap.class_literal(&owner)?)));
        }
        if self.heap.represented_type(v).is_err() {
            return Ok(None);
        }
        if matches!(m.owner, CLASS | "java/lang/Object")
            && m.name == "equals"
            && m.desc == "(Ljava/lang/Object;)Z"
        {
            return Ok(Some(Some(I((args.first() == Some(&v)) as i32))));
        }
        if m.owner != CLASS {
            return Ok(None);
        }
        let owner = self.represented_type(v)?.to_owned();
        let primitive = self.heap.is_primitive_type(v)?;
        let result = match (m.name, m.desc, args) {
            // Guest assertions are disabled. This flag is unrelated to
            // Rust's build profile, host-side checks and denial policies.
            ("desiredAssertionStatus", "()Z", []) => I(0),
            ("getName", "()Ljava/lang/String;", []) => {
                let name = owner.replace('/', ".");
                self.heap.literal(&name)?
            }
            ("getSimpleName", "()Ljava/lang/String;", [])
                if !owner.starts_with('[') && !owner.contains('$') =>
            {
                self.heap
                    .literal(owner.rsplit('/').next().ok_or("bad class name")?)?
            }
            ("isPrimitive", "()Z", []) => I(primitive as i32),
            ("isArray", "()Z", []) => I(owner.starts_with('[') as i32),
            ("isInterface", "()Z", []) => {
                if primitive || owner.starts_with('[') {
                    I(0)
                } else {
                    let Some(c) = self.vm.class(&owner) else {
                        return Ok(None);
                    };
                    I((c.flags & 0x200 != 0) as i32)
                }
            }
            ("getComponentType", "()Ljava/lang/Class;", []) => {
                if let Some(component) = owner.strip_prefix('[') {
                    if let Some(p) = primitive_name(component) {
                        self.heap.token(p, true)?
                    } else if let Ty::R(name) = Ty::parse(component)? {
                        self.heap.class_literal(name)?
                    } else {
                        return Err("invalid component descriptor".into());
                    }
                } else {
                    Null
                }
            }
            ("isInstance", "(Ljava/lang/Object;)Z", [x]) => {
                I((!primitive && self.instance(host, *x, &owner)?) as i32)
            }
            ("isAssignableFrom", "(Ljava/lang/Class;)Z", [x]) => {
                if *x == Null {
                    return self.raise("java/lang/NullPointerException");
                }
                let other = self.represented_type(*x)?;
                let yes = if primitive || self.heap.is_primitive_type(*x)? {
                    v == *x
                } else {
                    self.vm.derives(other, &owner)?
                };
                I(yes as i32)
            }
            ("cast", "(Ljava/lang/Object;)Ljava/lang/Object;", [x]) => {
                if *x != Null && (primitive || !self.instance(host, *x, &owner)?) {
                    return self.raise("java/lang/ClassCastException");
                }
                *x
            }
            _ => return Ok(None),
        };
        Ok(Some(Some(result)))
    }
}
