//! Explicit guest exceptions are separate from VM/host errors. A method
//! may catch a guest exception. It may never turn an unsupported operation,
//! resource-limit failure or missing capability into an apparent success.
use super::*;
use Value::{D, F, I, J, Null};
const THROWABLE: &str = "java/lang/Throwable";
const EXCEPTION: &str = "java/lang/Exception";
const RUNTIME: &str = "java/lang/RuntimeException";
const ARGUMENT: &str = "java/lang/IllegalArgumentException";
const INDEX: &str = "java/lang/IndexOutOfBoundsException";
const FAULT: &str = "java/lang/ArithmeticException";
const NPE: &str = "java/lang/NullPointerException";
const NUMBER: &str = "java/lang/NumberFormatException";
fn parent(name: &str) -> Option<&'static str> {
    Some(match name {
        EXCEPTION | "java/lang/Error" => THROWABLE,
        RUNTIME => EXCEPTION,
        "java/lang/AssertionError" => "java/lang/Error",
        ARGUMENT
        | INDEX
        | FAULT
        | NPE
        | "java/lang/NegativeArraySizeException"
        | "java/lang/ArrayStoreException"
        | "java/lang/ClassCastException"
        | "java/lang/IllegalStateException"
        | "java/lang/UnsupportedOperationException"
        | "java/util/NoSuchElementException"
        | "java/util/ConcurrentModificationException" => RUNTIME,
        NUMBER => ARGUMENT,
        "java/lang/ArrayIndexOutOfBoundsException"
        | "java/lang/StringIndexOutOfBoundsException" => INDEX,
        _ => return None,
    })
}
pub(super) fn derives(mut owner: &str, target: &str) -> bool {
    while let Some(p) = parent(owner) {
        if p == target {
            return true;
        }
        owner = p;
    }
    false
}
pub(super) fn is_throwable(owner: &str) -> bool {
    owner == THROWABLE || parent(owner).is_some()
}

enum Numeric {
    Invalid,
    Unsupported,
}
fn parse_float(raw: &str, want_float: bool) -> std::result::Result<Value, Numeric> {
    let s = raw.trim_matches(|c: char| c <= '\u{20}');
    let payload = s.strip_prefix(['+', '-']).unwrap_or(s);
    if payload == "NaN" {
        return Ok(if want_float { F(f32::NAN) } else { D(f64::NAN) });
    }
    if payload == "Infinity" {
        let n = if s.starts_with('-') {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        };
        return Ok(if want_float { F(n as f32) } else { D(n) });
    }
    if payload.starts_with("0x") || payload.starts_with("0X") {
        return Err(Numeric::Unsupported);
    }
    let s = s.strip_suffix(['f', 'F', 'd', 'D']).unwrap_or(s);
    if !s
        .bytes()
        .all(|c| matches!(c, b'+' | b'-' | b'.' | b'e' | b'E' | b'0'..=b'9'))
    {
        return Err(Numeric::Invalid);
    }
    if want_float {
        s.parse().map(F).map_err(|_| Numeric::Invalid)
    } else {
        s.parse().map(D).map_err(|_| Numeric::Invalid)
    }
}
impl Session<'_> {
    /// If a top-level call ended with an uncaught guest exception, expose
    /// its reference for diagnostics only. The session remains poisoned.
    pub fn uncaught(&self) -> Option<Value> {
        self.pending
    }
    pub(super) fn raise<T>(&mut self, owner: &'static str) -> Res<T> {
        if !is_throwable(owner) {
            return Err("unknown generated exception type".into());
        }
        let v = self.heap.allocate(owner, true)?;
        self.exception_data.insert(v.reference()?, (Null, Null));
        self.pending = Some(v);
        Err(format!("guest exception {owner}"))
    }
    pub(super) fn throw_guest<T>(&mut self, v: Value) -> Res<T> {
        if v == Null {
            return self.raise(NPE);
        }
        if !self.heap.ready(v)? || !self.vm.derives(self.class_of(v)?, THROWABLE)? {
            return Err("athrow requires a constructed Throwable".into());
        }
        self.pending = Some(v);
        Err(format!("guest throw {}", self.class_of(v)?))
    }
    fn parse_number(&mut self, owner: &str, input: Value) -> Res<Value> {
        let float = matches!(owner, "java/lang/Float" | "java/lang/Double");
        if input == Null {
            return self.raise(if float { NPE } else { NUMBER });
        }
        let raw = self.text(input)?;
        let result = if float {
            parse_float(raw, owner == "java/lang/Float")
        } else {
            if !raw.is_ascii() {
                return Err("unsupported non-ASCII integer input".into());
            }
            match owner {
                "java/lang/Integer" => raw.parse().map(I).map_err(|_| Numeric::Invalid),
                "java/lang/Long" => raw.parse().map(J).map_err(|_| Numeric::Invalid),
                "java/lang/Short" => raw
                    .parse::<i16>()
                    .map(|n| I(n.into()))
                    .map_err(|_| Numeric::Invalid),
                "java/lang/Byte" => raw
                    .parse::<i8>()
                    .map(|n| I(n.into()))
                    .map_err(|_| Numeric::Invalid),
                _ => return Err("unknown numeric wrapper".into()),
            }
        };
        match result {
            Ok(x) => Ok(x),
            Err(Numeric::Unsupported) => {
                Err("unsupported hexadecimal floating-point syntax".into())
            }
            Err(Numeric::Invalid) => self.raise(NUMBER),
        }
    }
    pub(super) fn exception_intrinsic(
        &mut self,
        m: Member<'_>,
        recv: Option<Value>,
        args: &[Value],
    ) -> Res<Option<Option<Value>>> {
        if let Some(v) = recv {
            if self.heap.id(v).is_ok() {
                return Ok(None);
            }
            if m.name == "<init>" && is_throwable(m.owner) {
                let data = match (m.desc, args) {
                    ("()V", []) => (Null, Null),
                    ("(Ljava/lang/String;)V", [message]) => (*message, Null),
                    ("(Ljava/lang/String;Ljava/lang/Throwable;)V", [message, cause]) => {
                        (*message, *cause)
                    }
                    _ => return Err("unsupported throwable constructor".into()),
                };
                self.exception_data.insert(v.reference()?, data);
                return Ok(Some(None));
            }
            if let Some(&(message, cause)) = self.exception_data.get(&v.reference()?) {
                return match (m.name, m.desc) {
                    ("getMessage" | "getLocalizedMessage", "()Ljava/lang/String;") => {
                        Ok(Some(Some(message)))
                    }
                    ("getCause", "()Ljava/lang/Throwable;") => Ok(Some(Some(cause))),
                    _ => Ok(None),
                };
            }
            return Ok(None);
        }
        let result = match (m.owner, m.name, m.desc, args) {
            ("java/lang/Double", "parseDouble", "(Ljava/lang/String;)D", [s])
            | ("java/lang/Float", "parseFloat", "(Ljava/lang/String;)F", [s])
            | ("java/lang/Integer", "parseInt", "(Ljava/lang/String;)I", [s])
            | ("java/lang/Long", "parseLong", "(Ljava/lang/String;)J", [s])
            | ("java/lang/Short", "parseShort", "(Ljava/lang/String;)S", [s])
            | ("java/lang/Byte", "parseByte", "(Ljava/lang/String;)B", [s]) => {
                self.parse_number(m.owner, *s)?
            }
            ("java/lang/Math", name, desc, args) => {
                let value = match (name, desc, args) {
                    ("addExact", "(II)I", [I(x), I(y)]) => x.checked_add(*y).map(I),
                    ("addExact", "(JJ)J", [J(x), J(y)]) => x.checked_add(*y).map(J),
                    ("subtractExact", "(II)I", [I(x), I(y)]) => x.checked_sub(*y).map(I),
                    ("subtractExact", "(JJ)J", [J(x), J(y)]) => x.checked_sub(*y).map(J),
                    ("multiplyExact", "(II)I", [I(x), I(y)]) => x.checked_mul(*y).map(I),
                    ("multiplyExact", "(JJ)J", [J(x), J(y)]) => x.checked_mul(*y).map(J),
                    ("multiplyExact", "(JI)J", [J(x), I(y)]) => x.checked_mul((*y).into()).map(J),
                    ("toIntExact", "(J)I", [J(x)]) => i32::try_from(*x).ok().map(I),
                    ("incrementExact", "(I)I", [I(x)]) => x.checked_add(1).map(I),
                    ("incrementExact", "(J)J", [J(x)]) => x.checked_add(1).map(J),
                    ("decrementExact", "(I)I", [I(x)]) => x.checked_sub(1).map(I),
                    ("decrementExact", "(J)J", [J(x)]) => x.checked_sub(1).map(J),
                    ("negateExact", "(I)I", [I(x)]) => x.checked_neg().map(I),
                    ("negateExact", "(J)J", [J(x)]) => x.checked_neg().map(J),
                    ("absExact", "(I)I", [I(x)]) => x.checked_abs().map(I),
                    ("absExact", "(J)J", [J(x)]) => x.checked_abs().map(J),
                    ("divideExact", "(II)I", [I(x), I(y)]) => x.checked_div(*y).map(I),
                    ("divideExact", "(JJ)J", [J(x), J(y)]) => x.checked_div(*y).map(J),
                    ("floorMod" | "floorDiv", "(II)I", [I(_), I(0)])
                    | ("floorMod" | "floorDiv", "(JJ)J", [J(_), J(0)]) => None,
                    _ => return Ok(None),
                };
                if let Some(v) = value {
                    v
                } else {
                    return self.raise(FAULT);
                }
            }
            (
                "java/util/Objects",
                "requireNonNull",
                "(Ljava/lang/Object;)Ljava/lang/Object;",
                [Null],
            )
            | (
                "java/util/Objects",
                "requireNonNull",
                "(Ljava/lang/Object;Ljava/lang/String;)Ljava/lang/Object;",
                [Null, _],
            ) => return self.raise(NPE),
            _ => return Ok(None),
        };
        Ok(Some(Some(result)))
    }
}
