//! Small, deterministic subset of Formatter. Reject unrecognized flags,
//! argument kinds and widths. Format strings cannot trigger reflection or
//! arbitrary guest toString implementations.
use super::*;

fn fixed(x: f64, precision: usize) -> Res<String> {
    if !x.is_finite() {
        return Ok(float_repr(x, false));
    }
    // Round half up on the shortest decimal representation. Decimal carry
    // matters at .5 and when a run of 9s crosses the decimal point.
    let decimal = x.abs().to_string();
    let (whole, frac) = decimal.split_once('.').unwrap_or((&decimal, ""));
    if !whole.bytes().all(|n| n.is_ascii_digit()) || !frac.bytes().all(|n| n.is_ascii_digit()) {
        return Err("unsupported exponent spelling".into());
    }
    let mut digits = whole.as_bytes().to_vec();
    digits.extend(frac.bytes().take(precision));
    digits.resize(whole.len() + precision, b'0');
    if frac.as_bytes().get(precision).is_some_and(|&n| n >= b'5') {
        let mut carry = true;
        for d in digits.iter_mut().rev() {
            if *d == b'9' {
                *d = b'0'
            } else {
                *d += 1;
                carry = false;
                break;
            }
        }
        if carry {
            digits.insert(0, b'1')
        }
    }
    if precision > 0 {
        digits.insert(digits.len() - precision, b'.')
    }
    if x.is_sign_negative() {
        digits.insert(0, b'-')
    }
    String::from_utf8(digits).map_err(|_| "invalid decimal digits".into())
}

fn decimal_arg(
    chars: &mut std::iter::Peekable<std::str::Chars<'_>>,
    limit: usize,
) -> Res<Option<usize>> {
    let mut number = None;
    while let Some(&next) = chars.peek() {
        let Some(n) = next.to_digit(10) else { break };
        chars.next();
        let value = number.unwrap_or(0) * 10 + n as usize;
        if value > limit {
            return Err("format width or precision limit".into());
        }
        number = Some(value);
    }
    Ok(number)
}
impl Session<'_> {
    fn format_one(&self, kind: char, v: Value, precision: Option<usize>) -> Res<String> {
        if precision.is_some() && kind != 'f' {
            return Err("only numeric fixed-point precision".into());
        }
        if kind == 's' || v == Null {
            return self.repr(v, Ty::R(OBJECT));
        }
        let value = self.unbox(v)?;
        let owner = self.class_of(v)?;
        match (kind, value) {
            ('f', F(n)) => fixed(n as f64, precision.unwrap_or(6)),
            ('f', D(n)) => fixed(n, precision.unwrap_or(6)),
            ('d', I(n)) if inherits(owner, NUMBER) => Ok(n.to_string()),
            ('d', J(n)) => Ok(n.to_string()),
            ('x' | 'X', I(_) | J(_)) => {
                let raw = match (owner, value) {
                    ("java/lang/Byte", I(n)) => format!("{:x}", n as u8),
                    ("java/lang/Short", I(n)) => format!("{:x}", n as u16),
                    ("java/lang/Integer", I(n)) => format!("{n:x}"),
                    ("java/lang/Long", J(n)) => format!("{n:x}"),
                    _ => return Err("unsupported hex wrapper".into()),
                };
                Ok(if kind == 'X' {
                    raw.to_ascii_uppercase()
                } else {
                    raw
                })
            }
            _ => Err("unsupported format argument".into()),
        }
    }
    pub(super) fn format_string(&mut self, template: Value, values: Value) -> Res<Value> {
        let mut chars = self.heap.text(template)?.chars().peekable();
        let mut items = self.heap.elements(values)?.iter().copied();
        let mut out = String::new();
        while let Some(ch) = chars.next() {
            if ch != '%' {
                out.push(ch)
            } else if chars.peek() == Some(&'%') {
                chars.next();
                out.push('%')
            } else {
                let zero = chars.peek() == Some(&'0');
                if zero {
                    chars.next();
                }
                let width = decimal_arg(&mut chars, 1024)?.unwrap_or(0);
                let precision = if chars.peek() == Some(&'.') {
                    chars.next();
                    Some(decimal_arg(&mut chars, 24)?.ok_or("missing precision")?)
                } else {
                    None
                };
                let kind = chars.next().ok_or("incomplete format")?;
                if !matches!(kind, 's' | 'd' | 'x' | 'X' | 'f')
                    || (zero && (kind == 's' || width == 0))
                {
                    return Err("unsupported formatter conversion".into());
                }
                let arg = items.next().ok_or("missing format argument")?;
                let piece = self.format_one(kind, arg, precision)?;
                let padding = width.saturating_sub(piece.encode_utf16().count());
                let zeros =
                    zero && !matches!(piece.as_str(), "NaN" | "Infinity" | "-Infinity" | "null");
                if out.len() + piece.len() + padding > 4096 {
                    return Err("format result limit".into());
                }
                let body = if zeros && piece.starts_with('-') {
                    out.push('-');
                    &piece[1..]
                } else {
                    piece.as_str()
                };
                out.extend(std::iter::repeat_n(if zeros { '0' } else { ' ' }, padding));
                out.push_str(body);
            }
            if out.len() > 4096 {
                return Err("format result limit".into());
            }
        }
        self.heap.string(&out)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn decimal_ties_and_carry() {
        for (x, p, expected) in [
            (0.005, 2, "0.01"),
            (-2.5, 0, "-3"),
            (9.999, 2, "10.00"),
            (-0., 3, "-0.000"),
            (1.25, 1, "1.3"),
            (2.675, 2, "2.68"),
        ] {
            assert_eq!(fixed(x, p).unwrap(), expected)
        }
    }
    #[test]
    fn formatting_bounds() -> Res<()> {
        let vm = Vm::new();
        let mut s = vm.session(1024)?;
        let x = s.box_value("java/lang/Long", J(-4))?;
        let arr = s.array("[Ljava/lang/Object;", &[x])?;
        for format in ["%99999999d", "%.99f", "%d%d", "%w", "%0s", "%s%"] {
            let template = s.string(format)?;
            assert!(s.format_string(template, arr).is_err());
        }
        let template = s.string("%05d%%")?;
        let out = s.format_string(template, arr)?;
        assert_eq!(s.text(out)?, "-0004%");
        Ok(())
    }
}
