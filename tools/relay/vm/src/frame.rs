//! Instruction boundaries and checked operand/local storage.
use super::{Res, Value, class::Body};

/// Reject unsupported opcodes even in currently unreachable blocks. Verify all
/// jump destinations, including switch alternatives, before running a method.
pub(super) fn boundaries(code: &[u8]) -> Option<Box<[bool]>> {
    fn word(bytes: &[u8], p: usize) -> Option<i32> {
        Some(i32::from_be_bytes(bytes.get(p..p + 4)?.try_into().ok()?))
    }
    let mut starts = vec![false; code.len()];
    let mut jumps = Vec::new();
    let mut i = 0;
    while i < code.len() {
        starts[i] = true;
        let size = match code[i] {
            0..=15 | 26..=53 | 59..=131 | 133..=152 | 172..=177 | 190 | 191 | 194 | 195 => 1,
            16 | 18 | 21..=25 | 54..=58 | 188 => 2,
            17 | 19 | 20 | 132 | 178..=184 | 187 | 189 | 192 | 193 => 3,
            153..=167 | 198 | 199 => {
                let d = i16::from_be_bytes(code.get(i + 1..i + 3)?.try_into().ok()?);
                jumps.push(i as i64 + i64::from(d));
                3
            }
            186 => {
                if *code.get(i + 4)? != 0 || code[i + 3] != 0 {
                    return None;
                }
                5
            }
            185 => {
                if *code.get(i + 4)? != 0 || code[i + 3] == 0 {
                    return None;
                }
                5
            }
            196 => match *code.get(i + 1)? {
                21..=25 | 54..=58 => 4,
                132 => 6,
                _ => return None,
            },
            197 => 4,
            200 => {
                jumps.push(i as i64 + i64::from(word(code, i + 1)?));
                5
            }
            170 | 171 => {
                let mut p = i + 4 - i % 4;
                if code.get(i + 1..p)?.iter().any(|b| *b != 0) {
                    return None;
                }
                jumps.push(i as i64 + i64::from(word(code, p)?));
                p += 4;
                if code[i] == 170 {
                    let lo = word(code, p)?;
                    let hi = word(code, p + 4)?;
                    p += 8;
                    let count = i64::from(hi) - i64::from(lo) + 1;
                    if !(1..=1024).contains(&count) {
                        return None;
                    }
                    for _ in 0..count {
                        jumps.push(i as i64 + i64::from(word(code, p)?));
                        p += 4;
                    }
                } else {
                    let count = word(code, p)?;
                    p += 4;
                    if !(0..=1024).contains(&count) {
                        return None;
                    }
                    let mut last = None;
                    for _ in 0..count {
                        let key = word(code, p)?;
                        if last.is_some_and(|k| k >= key) {
                            return None;
                        }
                        last = Some(key);
                        jumps.push(i as i64 + i64::from(word(code, p + 4)?));
                        p += 8;
                    }
                }
                p - i
            }
            _ => return None,
        };
        i += size;
    }
    if i != code.len()
        || jumps
            .iter()
            .any(|d| *d < 0 || starts.get(*d as usize) != Some(&true))
    {
        return None;
    }
    Some(starts.into_boxed_slice())
}

pub(super) struct Frame<'a> {
    body: &'a Body,
    starts: &'a [bool],
    pub pc: usize,
    pub site: usize,
    stack: Vec<Value>,
    locals: Vec<Option<Value>>,
    monitors: Vec<Value>,
    slots: usize,
}

impl<'a> Frame<'a> {
    pub fn new(body: &'a Body, receiver: Option<Value>, args: &[Value]) -> Res<Self> {
        if body.locals > 512 || body.stack > 512 {
            return Err("frame limit".into());
        }
        let mut f = Self {
            body,
            starts: body
                .starts
                .as_deref()
                .ok_or("unsupported instruction or malformed jump")?,
            pc: 0,
            site: 0,
            stack: Vec::with_capacity(body.stack as usize),
            locals: vec![None; body.locals as usize],
            monitors: Vec::new(),
            slots: 0,
        };
        let mut i = 0;
        for v in receiver.into_iter().chain(args.iter().copied()) {
            f.store(i, v)?;
            i += v.width();
        }
        Ok(f)
    }
    pub fn handlers(&self) -> &[super::class::Handler] {
        &self.body.handlers
    }
    // This VM has one exclusive thread per heap. A frame's explicit
    // monitors must be balanced even on abrupt return. Other frames and
    // implicit ACC_SYNCHRONIZED monitors may not be unlocked here.
    pub fn monitor(&mut self, v: Value, enter: bool) -> Res<()> {
        if enter {
            if self.monitors.len() >= 128 {
                return Err("monitor limit".into());
            }
            self.monitors.push(v);
        } else if self.monitors.pop() != Some(v) {
            return Err("non-structured monitor exit".into());
        }
        Ok(())
    }
    pub fn release(&self) -> Res<()> {
        if self.monitors.is_empty() {
            Ok(())
        } else {
            Err("unreleased monitor".into())
        }
    }
    pub fn catch(&mut self, handler: u16, exception: Value) -> Res<()> {
        self.jump(0, i32::from(handler))?;
        self.stack.clear();
        self.slots = 0;
        self.push(exception)
    }
    pub fn u8(&mut self) -> Res<u8> {
        let b = *self
            .body
            .code
            .get(self.pc)
            .ok_or("unexpected end of code")?;
        self.pc += 1;
        Ok(b)
    }
    pub fn u16(&mut self) -> Res<u16> {
        Ok(u16::from_be_bytes([self.u8()?, self.u8()?]))
    }
    pub fn i32(&mut self) -> Res<i32> {
        Ok(i32::from_be_bytes([
            self.u8()?,
            self.u8()?,
            self.u8()?,
            self.u8()?,
        ]))
    }
    pub fn jump(&mut self, site: usize, delta: i32) -> Res<()> {
        let d = site as i64 + i64::from(delta);
        if d < 0 || self.starts.get(d as usize) != Some(&true) {
            return Err("invalid branch target".into());
        }
        self.pc = d as usize;
        Ok(())
    }
    pub fn push(&mut self, v: Value) -> Res<()> {
        self.slots += v.width();
        if self.slots > usize::from(self.body.stack) {
            return Err("operand stack overflow".into());
        }
        self.stack.push(v);
        Ok(())
    }
    pub fn pop(&mut self) -> Res<Value> {
        let v = self.stack.pop().ok_or("operand stack underflow")?;
        self.slots -= v.width();
        Ok(v)
    }
    pub fn args(&mut self, n: usize) -> Res<Vec<Value>> {
        let i = self
            .stack
            .len()
            .checked_sub(n)
            .ok_or("argument underflow")?;
        let values = self.stack.split_off(i);
        for v in &values {
            self.slots -= v.width();
        }
        Ok(values)
    }
    fn store(&mut self, i: usize, v: Value) -> Res<()> {
        if i + v.width() > self.locals.len() {
            return Err("invalid local index".into());
        }
        if i > 0 && self.locals[i - 1].is_some_and(|v| v.width() == 2) {
            self.locals[i - 1] = None
        }
        self.locals[i] = Some(v);
        if v.width() == 2 {
            self.locals[i + 1] = None
        }
        Ok(())
    }
    fn load(&self, i: usize, k: u8) -> Res<Value> {
        self.locals
            .get(i)
            .copied()
            .flatten()
            .ok_or("empty local")?
            .checked(k)
    }
    pub fn local(&mut self, op: u8) -> Res<()> {
        let wide = op == 196;
        let op = if wide { self.u8()? } else { op };
        let (k, i) = match op {
            26..=45 if !wide => ((op - 26) / 4, (op - 26) as usize % 4),
            59..=78 if !wide => ((op - 59) / 4, (op - 59) as usize % 4),
            21..=25 | 54..=58 | 132 => {
                let i = if wide {
                    self.u16()? as usize
                } else {
                    self.u8()? as usize
                };
                if op == 132 {
                    let delta = if wide {
                        self.u16()? as i16 as i32
                    } else {
                        self.u8()? as i8 as i32
                    };
                    let value = self.load(i, 0)?.int()?.wrapping_add(delta);
                    return self.store(i, Value::I(value));
                }
                (if op <= 25 { op - 21 } else { op - 54 }, i)
            }
            _ => return Err("bad wide operation".into()),
        };
        if op < 54 {
            self.push(self.load(i, k)?)
        } else {
            let v = self.pop()?.checked(k)?;
            self.store(i, v)
        }
    }
    fn group(&mut self, width: usize) -> Res<([Value; 2], usize)> {
        if width == 0 {
            return Ok(([Value::Null; 2], 0));
        }
        let v = self.pop()?;
        if v.width() == width {
            return Ok(([v, Value::Null], 1));
        }
        if width == 2 {
            let w = self.pop()?;
            if w.width() == 1 {
                return Ok(([w, v], 2));
            }
        }
        Err("invalid category for stack operation".into())
    }
    pub fn shuffle(&mut self, op: u8) -> Res<()> {
        let (top, under, repeat) = match op {
            87 | 88 => {
                self.group((op - 86) as usize)?;
                return Ok(());
            }
            89..=91 => (1, op - 89, true),
            92..=94 => (2, op - 92, true),
            95 => (1, 1, false),
            _ => return Err("bad stack operation".into()),
        };
        let (a, n) = self.group(top)?;
        let (b, m) = self.group(under as usize)?;
        for &v in &a[..n] {
            self.push(v)?;
        }
        for &v in &b[..m] {
            self.push(v)?;
        }
        if repeat {
            for &v in &a[..n] {
                self.push(v)?;
            }
        }
        Ok(())
    }
    pub fn condition(&mut self, op: u8) -> Res<bool> {
        let (a, b, cond) = match op {
            153..=158 => (self.pop()?.int()?, 0, op - 153),
            159..=164 => {
                let b = self.pop()?.int()?;
                (self.pop()?.int()?, b, op - 159)
            }
            165 | 166 => {
                let b = self.pop()?.checked(4)?;
                return Ok((self.pop()?.checked(4)? == b) == (op == 165));
            }
            198 | 199 => return Ok((self.pop()?.checked(4)? == Value::Null) == (op == 198)),
            _ => return Err("bad conditional".into()),
        };
        Ok(match cond {
            0 => a == b,
            1 => a != b,
            2 => a < b,
            3 => a >= b,
            4 => a > b,
            _ => a <= b,
        })
    }
    pub fn switch(&mut self, site: usize, table: bool) -> Res<()> {
        let k = self.pop()?.int()?;
        self.pc = site + 4 - site % 4;
        let mut delta = self.i32()?;
        if table {
            let lo = self.i32()?;
            let hi = self.i32()?;
            if (lo..=hi).contains(&k) {
                self.pc += (i64::from(k) - i64::from(lo)) as usize * 4;
                delta = self.i32()?;
            }
        } else {
            // The boundary pass already checked the ordering of all keys.
            let (mut lo, mut hi) = (0, self.i32()? as usize);
            let start = self.pc;
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                self.pc = start + 8 * mid;
                match self.i32()?.cmp(&k) {
                    std::cmp::Ordering::Equal => {
                        delta = self.i32()?;
                        break;
                    }
                    std::cmp::Ordering::Less => lo = mid + 1,
                    std::cmp::Ordering::Greater => hi = mid,
                }
            }
        }
        self.jump(site, delta)
    }
}
