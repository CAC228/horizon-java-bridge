//! Single-session atomic value semantics. No guest threads or callbacks.
use super::*;

const INTEGER: &str = "java/util/concurrent/atomic/AtomicInteger";
const LONG: &str = "java/util/concurrent/atomic/AtomicLong";
const BOOLEAN: &str = "java/util/concurrent/atomic/AtomicBoolean";
const REF: &str = "java/util/concurrent/atomic/AtomicReference";

pub(crate) fn atomic_class(owner: &str) -> bool {
    matches!(owner, INTEGER | LONG | BOOLEAN | REF)
}
pub(super) fn numeric(owner: &str) -> bool {
    matches!(owner, INTEGER | LONG)
}

impl Session<'_> {
    pub(super) fn atomic_call(
        &mut self,
        m: Member<'_>,
        v: Value,
        args: &[Value],
    ) -> Res<Option<Option<Value>>> {
        let (ty, zero) = match self.class_of(v)? {
            INTEGER => ("I", I(0)),
            LONG => ("J", J(0)),
            BOOLEAN => ("Z", I(0)),
            REF => ("Ljava/lang/Object;", Null),
            _ => return Ok(None),
        };
        let narrow = |value| match (ty, value) {
            ("Z", I(x)) => I(x & 1),
            _ => value,
        };
        let old = self.heap.atomic_value(v)?;
        match (m.name, m.desc, args) {
            ("<init>", "()V", []) => {
                self.heap.atomic_set(v, zero)?;
                return Ok(Some(None));
            }
            ("<init>" | "set" | "lazySet", d, [x]) if d == format!("({ty})V") => {
                self.heap.atomic_set(v, narrow(*x))?;
                return Ok(Some(None));
            }
            ("get", d, []) if d == format!("(){ty}") => return Ok(Some(Some(old))),
            ("getAndSet", d, [x]) if d == format!("({ty}){ty}") => {
                self.heap.atomic_set(v, narrow(*x))?;
                return Ok(Some(Some(old)));
            }
            ("compareAndSet" | "compareAndExchange", d, [x, y])
                if d == format!(
                    "({ty}{ty}){}",
                    if m.name == "compareAndSet" { "Z" } else { ty }
                ) =>
            {
                let matched = old == narrow(*x);
                if matched {
                    self.heap.atomic_set(v, narrow(*y))?;
                }
                return Ok(Some(Some(if m.name == "compareAndSet" {
                    I(matched as i32)
                } else {
                    old
                })));
            }
            ("toString", "()Ljava/lang/String;", []) if ty != "Ljava/lang/Object;" => {
                let text = scalar(old, Ty::parse(ty)?)?;
                return Ok(Some(Some(self.string(&text)?)));
            }
            _ => {}
        }
        if !matches!(ty, "I" | "J") {
            return Ok(None);
        }
        if args.is_empty()
            && matches!(
                m.name,
                "intValue" | "longValue" | "floatValue" | "doubleValue"
            )
        {
            for (_, desc, name) in BOXES {
                if name == m.name && m.desc == format!("(){desc}") {
                    let value = super::numeric(old, Ty::parse(desc)?)?;
                    return Ok(Some(Some(value)));
                }
            }
        }
        let delta = match (m.name, m.desc, args) {
            ("incrementAndGet" | "getAndIncrement", d, []) if d == format!("(){ty}") => 1,
            ("decrementAndGet" | "getAndDecrement", d, []) if d == format!("(){ty}") => -1,
            ("addAndGet" | "getAndAdd", "(I)I", [I(x)]) if ty == "I" => *x as i64,
            ("addAndGet" | "getAndAdd", "(J)J", [J(x)]) if ty == "J" => *x,
            _ => return Ok(None),
        };
        let next = match old {
            I(x) => I(x.wrapping_add(delta as i32)),
            J(x) => J(x.wrapping_add(delta)),
            _ => return Err("atomic number has no value".into()),
        };
        self.heap.atomic_set(v, next)?;
        Ok(Some(Some(if m.name.starts_with("getAnd") {
            old
        } else {
            next
        })))
    }
}
