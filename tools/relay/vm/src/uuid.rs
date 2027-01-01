//! UUID values only. Randomness and OS identifiers remain outside the VM.
use super::*;
pub(super) const UUID: &str = "java/util/UUID";
fn halves(id: u128) -> (i64, i64) {
    ((id >> 64) as i64, id as i64)
}
pub(super) fn show(id: u128) -> String {
    format!(
        "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
        id >> 96,
        (id >> 80) & 0xffff,
        (id >> 64) & 0xffff,
        (id >> 48) & 0xffff,
        id & 0xffff_ffff_ffff
    )
}
fn parse(s: &str) -> Option<u128> {
    if s.len() > 36 {
        return None;
    }
    let mut parts = s.split('-');
    let mut id = 0u128;
    for width in [32, 16, 16, 16, 48] {
        let n = i64::from_str_radix(parts.next()?, 16).ok()?;
        id = (id << width) | (n as u128 & ((1u128 << width) - 1));
    }
    parts.next().is_none().then_some(id)
}
impl Session<'_> {
    pub fn uuid(&mut self, id: u128) -> Res<Value> {
        self.heap.uuid(id)
    }
    pub fn uuid_value(&self, v: Value) -> Res<u128> {
        self.heap.uuid_value(v)
    }
    pub(super) fn uuid_call(
        &mut self,
        m: Member<'_>,
        recv: Option<Value>,
        args: &[Value],
    ) -> Res<Option<Option<Value>>> {
        let Some(v) = recv else {
            if let ("fromString", "(Ljava/lang/String;)Ljava/util/UUID;", [text]) =
                (m.name, m.desc, args)
            {
                if *text == Null {
                    return self.raise(optional::NPE);
                }
                let text = self.text(*text)?;
                if !text.is_ascii() {
                    return Err("non-ASCII UUID parser input".into());
                }
                let Some(id) = parse(text) else {
                    return self.raise("java/lang/IllegalArgumentException");
                };
                return Ok(Some(Some(self.uuid(id)?)));
            }
            return Ok(None);
        };
        if let ("<init>", "(JJ)V", [J(hi), J(lo)]) = (m.name, m.desc, args) {
            self.heap.uuid_init(v, *hi, *lo)?;
            return Ok(Some(None));
        }
        let id = self.uuid_value(v)?;
        let (hi, lo) = halves(id);
        let version = ((hi >> 12) & 15) as i32;
        let result = match (m.name, m.desc, args) {
            ("getMostSignificantBits", "()J", []) => J(hi),
            ("getLeastSignificantBits", "()J", []) => J(lo),
            ("hashCode", "()I", []) => {
                let x = (hi ^ lo) as u64;
                I((x ^ (x >> 32)) as i32)
            }
            ("version", "()I", []) => I(version),
            ("variant", "()I", []) => {
                let prefix = (lo as u64 >> 61) as i32;
                I(if prefix < 4 {
                    0
                } else if prefix < 6 {
                    2
                } else {
                    prefix
                })
            }
            ("equals", "(Ljava/lang/Object;)Z", [x]) => I(equal(&self.heap, v, *x)? as i32),
            ("compareTo", "(Ljava/util/UUID;)I" | "(Ljava/lang/Object;)I", [x]) => {
                if *x == Null {
                    return self.raise(optional::NPE);
                }
                if self.class_of(*x)? != UUID {
                    return self.raise("java/lang/ClassCastException");
                }
                let other = halves(self.uuid_value(*x)?);
                I(match (hi, lo).cmp(&other) {
                    std::cmp::Ordering::Less => -1,
                    std::cmp::Ordering::Equal => 0,
                    std::cmp::Ordering::Greater => 1,
                })
            }
            ("toString", "()Ljava/lang/String;", []) => self.string(&show(id))?,
            ("timestamp", "()J", []) | ("clockSequence", "()I", []) | ("node", "()J", []) => {
                if version != 1 {
                    return self.raise("java/lang/UnsupportedOperationException");
                }
                match m.name {
                    "timestamp" => J(((hi & 0xfff) << 48)
                        | (((hi >> 16) & 0xffff) << 32)
                        | ((hi as u64 >> 32) as i64)),
                    "clockSequence" => I(((lo >> 48) & 0x3fff) as i32),
                    _ => J(lo & 0xffff_ffff_ffff),
                }
            }
            _ => return Ok(None),
        };
        Ok(Some(Some(result)))
    }
}
