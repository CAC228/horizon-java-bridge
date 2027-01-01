use super::{Res, Value};

pub(crate) fn owner(s: &str) -> Res<()> {
    if s.len() > 512
        || s.chars().any(char::is_control)
        || s.split('/').any(|p| {
            p.is_empty()
                || p.bytes().any(|c| {
                    c <= 32 || matches!(c, b'.' | b';' | b'[' | b'\\' | b':' | b'(' | b')')
                })
        })
    {
        return Err("invalid binary class name".into());
    }
    Ok(())
}
pub(crate) fn member(s: &str) -> Res<()> {
    if s.len() > 256
        || s.is_empty()
        || s.chars().any(char::is_control)
        || s.bytes()
            .any(|c| c <= 32 || matches!(c, b'.' | b';' | b'[' | b'\\' | b':' | b'(' | b')' | b'/'))
        || ((s.contains('<') || s.contains('>')) && !matches!(s, "<init>" | "<clinit>"))
    {
        return Err("invalid member name".into());
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ty<'a> {
    I(u8),
    J,
    F,
    D,
    R(&'a str),
}
impl<'a> Ty<'a> {
    pub(crate) fn parse(text: &'a str) -> Res<Self> {
        if text.len() > 1024 {
            return Err("field descriptor size".into());
        }
        let mut s = text;
        let ty = Self::next(&mut s)?;
        if !s.is_empty() {
            return Err("trailing descriptor".into());
        }
        Ok(ty)
    }
    fn next(s: &mut &'a str) -> Res<Self> {
        let orig = *s;
        let rank = orig.bytes().take_while(|c| *c == b'[').count();
        if rank > 16 {
            return Err("array rank limit".into());
        }
        *s = &s[rank..];
        let first = *s.as_bytes().first().ok_or("missing type")?;
        if !first.is_ascii() {
            return Err("invalid type tag".into());
        }
        *s = &s[1..];
        let ty = match first {
            b'Z' | b'I' | b'B' | b'S' | b'C' => Self::I(first),
            b'J' => Self::J,
            b'F' => Self::F,
            b'D' => Self::D,
            b'L' => {
                let (name, rest) = s.split_once(';').ok_or("bad class descriptor")?;
                owner(name)?;
                *s = rest;
                Self::R(name)
            }
            _ => return Err("unsupported descriptor".into()),
        };
        Ok(if rank == 0 {
            ty
        } else {
            Self::R(&orig[..orig.len() - s.len()])
        })
    }
    pub(crate) fn width(self) -> usize {
        if matches!(self, Self::D | Self::J) {
            2
        } else {
            1
        }
    }
    pub(crate) fn default_value(self) -> Value {
        match self {
            Self::I(_) => Value::I(0),
            Self::J => Value::J(0),
            Self::F => Value::F(0.),
            Self::D => Value::D(0.),
            Self::R(_) => Value::Null,
        }
    }
    pub(crate) fn narrow(self, v: Value) -> Value {
        match (self, v) {
            (Self::I(b'Z'), Value::I(i)) => Value::I(i & 1),
            (Self::I(b'B'), Value::I(i)) => Value::I(i as i8 as i32),
            (Self::I(b'C'), Value::I(i)) => Value::I(i as u16 as i32),
            (Self::I(b'S'), Value::I(i)) => Value::I(i as i16 as i32),
            _ => v,
        }
    }
    pub(crate) fn kind(self) -> u8 {
        match self {
            Self::I(_) => 0,
            Self::J => 1,
            Self::F => 2,
            Self::D => 3,
            Self::R(_) => 4,
        }
    }
}
pub(crate) struct Sig<'a> {
    pub(crate) args: Vec<Ty<'a>>,
    pub(crate) result: Option<Ty<'a>>,
    pub(crate) slots: usize,
}
impl<'a> Sig<'a> {
    pub(crate) fn parse(desc: &'a str) -> Res<Self> {
        if desc.len() > super::MAX_METHOD_DESCRIPTOR_BYTES {
            return Err("method descriptor size".into());
        }
        let mut s = desc.strip_prefix('(').ok_or("missing argument list")?;
        let mut args = Vec::new();
        let mut slots = 0;
        while !s.starts_with(')') {
            let ty = Ty::next(&mut s)?;
            slots += ty.width();
            if slots > 255 {
                return Err("method arity".into());
            }
            args.push(ty);
        }
        let result = if &s[1..] == "V" {
            None
        } else {
            Some(Ty::parse(&s[1..])?)
        };
        Ok(Self {
            args,
            result,
            slots,
        })
    }
}
