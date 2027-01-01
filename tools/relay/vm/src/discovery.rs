//! Structural information for local pack linkers. This API never runs a bootstrap,
//! follows a path or initializes a class. Unknown annotation values are not defaults.
use super::*;
#[derive(Clone, Debug)]
pub struct BusRegistration {
    pub mod_id: Option<String>,
    pub mod_bus: bool,
    pub client: bool,
    pub dedicated: bool,
}
#[derive(Clone, Copy, Debug, Default)]
pub struct EventOrder {
    pub priority: i8,
    pub receive_canceled: bool,
}
#[derive(Debug, Clone, Copy)]
pub enum Instruction<'a> {
    Member(u8, Member<'a>),
    Type(u8, &'a str),
    Text(&'a str),
    Lambda(u8, Member<'a>),
    Other(u8),
}
impl Class {
    pub fn is_interface(&self) -> bool {
        self.flags & 0x0200 != 0
    }
    fn enumeration<'a>(&'a self, r: &mut Reader<'_>, kind: &str) -> Res<&'a str> {
        if r.u1()? != b'e' || self.text(r.u2()?)? != kind {
            return Err("annotation enum".into());
        }
        self.text(r.u2()?)
    }
    pub(super) fn registration(&self, r: &mut Reader<'_>) -> Res<BusRegistration> {
        r.u2()?;
        let mut a = BusRegistration {
            mod_id: None,
            mod_bus: false,
            client: true,
            dedicated: true,
        };
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..r.u2()? {
            let k = self.text(r.u2()?)?;
            if !seen.insert(k) {
                return Err("duplicate subscriber property".into());
            }
            match k {
                "bus" => {
                    a.mod_bus = match self
                        .enumeration(r, "Lnet/neoforged/fml/common/EventBusSubscriber$Bus;")?
                    {
                        "MOD" => true,
                        "GAME" => false,
                        _ => return Err("unknown event bus".into()),
                    }
                }
                "modid" if r.u1()? == b's' => {
                    let id = self.text(r.u2()?)?;
                    if id.len() > 128 {
                        return Err("invalid subscriber mod id".into());
                    }
                    if !id.is_empty() {
                        a.mod_id = Some(id.into())
                    }
                }
                "value" if r.u1()? == b'[' => {
                    a.client = false;
                    a.dedicated = false;
                    for _ in 0..r.u2()? {
                        match self.enumeration(r, "Lnet/neoforged/api/distmarker/Dist;")? {
                            "CLIENT" => a.client = true,
                            "DEDICATED_SERVER" => a.dedicated = true,
                            _ => return Err("unknown physical side".into()),
                        }
                    }
                }
                _ => return Err("unsupported subscriber property".into()),
            }
        }
        Ok(a)
    }
    pub(super) fn event_order(&self, r: &mut Reader<'_>) -> Res<EventOrder> {
        r.u2()?;
        let mut a = EventOrder::default();
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..r.u2()? {
            let k = self.text(r.u2()?)?;
            if !seen.insert(k) {
                return Err("duplicate event property".into());
            }
            match k {
                "priority" => {
                    a.priority =
                        match self.enumeration(r, "Lnet/neoforged/bus/api/EventPriority;")? {
                            "HIGHEST" => 2,
                            "HIGH" => 1,
                            "NORMAL" => 0,
                            "LOW" => -1,
                            "LOWEST" => -2,
                            _ => return Err("unknown priority".into()),
                        }
                }
                "receiveCanceled" if r.u1()? == b'Z' => {
                    a.receive_canceled = match self.item(r.u2()?)? {
                        Item::Number(Value::I(i @ (0 | 1))) => *i != 0,
                        _ => return Err("invalid boolean".into()),
                    }
                }
                _ => return Err("unsupported event property".into()),
            }
        }
        Ok(a)
    }

    /// Aligned with instructions(), including non-literal slots. In particular
    /// sign extend the immediate of bipush/sipush before exposing a default.
    pub fn integer_literals(&self, name: &str, desc: &str) -> Res<Vec<Option<i32>>> {
        let body = self
            .lookup(name, desc)
            .and_then(|m| m.body.as_ref())
            .ok_or("missing code")?;
        let starts = body.starts.as_ref().ok_or("unsupported code")?;
        let b = &body.code;
        let mut out = Vec::new();
        for (i, &start) in starts.iter().enumerate().take(b.len()) {
            if !start {
                continue;
            }
            let byte = |off| b.get(i + off).copied().ok_or("short integer literal");
            out.push(match b[i] {
                v @ 2..=8 => Some(v as i32 - 3),
                16 => Some(byte(1usize)? as i8 as i32),
                17 => Some(i16::from_be_bytes([byte(1usize)?, byte(2usize)?]) as i32),
                v @ (18 | 19) => match self.constant(if v == 18 {
                    byte(1usize)? as u16
                } else {
                    u16::from_be_bytes([byte(1usize)?, byte(2usize)?])
                })? {
                    Constant::Number(Value::I(n)) => Some(n),
                    _ => None,
                },
                _ => None,
            });
        }
        Ok(out)
    }
    /// All instructions in execution order in the file, including branch targets.
    /// Only call sites validated by the same decoder as the interpreter are exposed.
    pub fn instructions(&self, name: &str, desc: &str) -> Res<Vec<Instruction<'_>>> {
        let body = self
            .lookup(name, desc)
            .and_then(|m| m.body.as_ref())
            .ok_or("missing code")?;
        let starts = body.starts.as_ref().ok_or("unsupported code")?;
        let mut out = Vec::new();
        let bytes = &body.code;
        for (i, &start) in starts.iter().enumerate().take(bytes.len()) {
            if !start {
                continue;
            }
            let op = bytes[i];
            let idx = || -> Res<u16> {
                let raw = bytes
                    .get(i + 1..i + 3)
                    .ok_or("truncated constant reference")?;
                Ok(u16::from_be_bytes([raw[0], raw[1]]))
            };
            out.push(match op {
                18 | 19 => match self.constant(if op == 18 {
                    *bytes.get(i + 1).ok_or("ldc")? as u16
                } else {
                    idx()?
                })? {
                    Constant::Text(t) => Instruction::Text(t),
                    Constant::Type(t) => Instruction::Type(op, t),
                    _ => Instruction::Other(op),
                },
                178..=185 => Instruction::Member(op, self.member(idx()?, op <= 181)?),
                186 => {
                    let site = self.dynamic(idx()?)?;
                    if site.bootstrap.owner == "java/lang/invoke/LambdaMetafactory" {
                        let (kind, target) =
                            self.handle(*site.args.get(1).ok_or("lambda handle")?)?;
                        Instruction::Lambda(kind, target)
                    } else {
                        Instruction::Other(op)
                    }
                }
                187 | 189 | 192 | 193 | 197 => Instruction::Type(op, self.class(idx()?)?),
                _ => Instruction::Other(op),
            });
        }
        Ok(out)
    }
}
