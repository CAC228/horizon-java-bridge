//! Array operations preserve reference identity, primitive component types,
//! range checks, and Java's overlap semantics. No backing slices escape.
use super::*;

fn index(n: i32) -> Res<usize> {
    usize::try_from(n).map_err(|_| "negative array offset or count".into())
}
fn component(name: &str) -> Res<Ty<'_>> {
    Ty::parse(name.strip_prefix('[').ok_or("expected an array")?)
}

impl Session<'_> {
    fn array_copy(
        &mut self,
        host: &dyn Host,
        src: Value,
        begin: usize,
        dest: Value,
        offset: usize,
        count: usize,
    ) -> Res<()> {
        let source = self.heap.elements(src)?;
        let finish = begin.checked_add(count).ok_or("array range overflow")?;
        let copied = source.get(begin..finish).ok_or("array source bounds")?;
        let end = offset.checked_add(count).ok_or("array range overflow")?;
        if end > self.heap.elements(dest)?.len() {
            return Err("array destination bounds".into());
        }
        let from = component(self.class_of(src)?)?;
        let to = component(self.class_of(dest)?)?;
        if from != to {
            if !matches!((from, to), (Ty::R(_), Ty::R(_))) {
                return Err("primitive array type mismatch".into());
            }
            for &v in copied {
                self.check(host, v, to)?;
            }
        }
        let copied = copied.to_vec();
        self.charge(count)?;
        for (i, item) in copied.into_iter().enumerate() {
            self.heap.write_array(dest, offset + i, item)?
        }
        Ok(())
    }
    fn copy_range(&mut self, host: &dyn Host, src: Value, from: usize, to: usize) -> Res<Value> {
        let len = self.heap.elements(src)?.len();
        let size = to.checked_sub(from).ok_or("reversed range")?;
        let take = len
            .checked_sub(from)
            .ok_or("range start outside array")?
            .min(size);
        let desc = self.class_of(src)?.to_owned();
        let out = self.heap.blank_array(&desc, size)?;
        self.array_copy(host, src, from, out, 0, take)?;
        Ok(out)
    }
    pub(super) fn array_library(
        &mut self,
        host: &dyn Host,
        m: Member<'_>,
        recv: Option<Value>,
        args: &[Value],
    ) -> Res<Option<Option<Value>>> {
        if let Some(v) = recv {
            if m.name == "clone"
                && m.desc == "()Ljava/lang/Object;"
                && m.owner.starts_with('[')
                && self.heap.elements(v).is_ok()
            {
                let n = self.heap.elements(v)?.len();
                return Ok(Some(Some(self.copy_range(host, v, 0, n)?)));
            }
            return Ok(None);
        }
        if let (
            "java/lang/System",
            "arraycopy",
            "(Ljava/lang/Object;ILjava/lang/Object;II)V",
            [src, I(from), dst, I(offset), I(len)],
        ) = (m.owner, m.name, m.desc, args)
        {
            self.array_copy(
                host,
                *src,
                index(*from)?,
                *dst,
                index(*offset)?,
                index(*len)?,
            )?;
            return Ok(Some(None));
        }
        if let ("java/lang/reflect/Array", "getLength", "(Ljava/lang/Object;)I", [v]) =
            (m.owner, m.name, m.desc, args)
        {
            if *v == Null {
                return self.raise("java/lang/NullPointerException");
            }
            if self.heap.id(*v).is_ok() {
                return Ok(None);
            }
            if !self.class_of(*v)?.starts_with('[') {
                return self.raise("java/lang/IllegalArgumentException");
            }
            return Ok(Some(Some(I(self.heap.elements(*v)?.len() as i32))));
        }
        if m.owner != "java/util/Arrays" || args.is_empty() {
            return Ok(None);
        }
        let sig = Sig::parse(m.desc)?;
        let Ty::R(array) = sig.args[0] else {
            return Ok(None);
        };
        if !matches!(
            array,
            "[Z" | "[B" | "[C" | "[S" | "[I" | "[J" | "[F" | "[D" | "[Ljava/lang/Object;"
        ) {
            return Ok(None);
        }
        let int = Ty::I(b'I');
        if m.name == "sort"
            && sig.result.is_none()
            && !matches!(array, "[Z" | "[Ljava/lang/Object;")
        {
            let input = args[0];
            if input == Null {
                return self.raise("java/lang/NullPointerException");
            }
            let items = self.heap.elements(input)?;
            let (start, end) = match args {
                [_] => (0, items.len()),
                [_, I(a), I(b)] if sig.args[1..] == [int, int] => {
                    if a > b {
                        return self.raise("java/lang/IllegalArgumentException");
                    }
                    if *a < 0 || (*b as usize) > items.len() {
                        return self.raise("java/lang/ArrayIndexOutOfBoundsException");
                    }
                    (*a as usize, *b as usize)
                }
                _ => return Ok(None),
            };
            let mut sorted = items[start..end].to_vec();
            self.charge(sorted.len() * (1 + sorted.len().max(1).ilog2() as usize))?;
            sorted.sort_by(|a, b| match (a, b) {
                (I(a), I(b)) => a.cmp(b),
                (J(a), J(b)) => a.cmp(b),
                (F(a), F(b)) => {
                    if a.is_nan() || b.is_nan() {
                        a.is_nan().cmp(&b.is_nan())
                    } else {
                        a.total_cmp(b)
                    }
                }
                (D(a), D(b)) => {
                    if a.is_nan() || b.is_nan() {
                        a.is_nan().cmp(&b.is_nan())
                    } else {
                        a.total_cmp(b)
                    }
                }
                _ => std::cmp::Ordering::Equal,
            });
            for (i, &item) in sorted.iter().enumerate() {
                self.heap.write_array(input, start + i, item)?;
            }
            return Ok(Some(None));
        }
        let out = match (m.name, args) {
            ("copyOf", [src, I(n)]) if sig.args[1] == int && sig.result == Some(Ty::R(array)) => {
                Some(self.copy_range(host, *src, 0, index(*n)?)?)
            }
            ("copyOfRange", [src, I(a), I(b)])
                if sig.args[1..] == [int, int] && sig.result == Some(Ty::R(array)) =>
            {
                Some(self.copy_range(host, *src, index(*a)?, index(*b)?)?)
            }
            ("fill", [dest, value]) | ("fill", [dest, I(_), I(_), value])
                if sig.result.is_none() && sig.args.last() == Some(&component(array)?) =>
            {
                let n = self.heap.elements(*dest)?.len();
                let (from, to) = if let [_, I(a), I(b), _] = args {
                    if sig.args[1..3] != [int, int] {
                        return Err("array fill signature".into());
                    }
                    (index(*a)?, index(*b)?)
                } else {
                    (0, n)
                };
                if from > to || to > n {
                    return Err("array fill bounds".into());
                }
                let actual = component(self.class_of(*dest)?)?;
                if from < to {
                    self.check(host, *value, actual)?
                }
                let value = actual.narrow(*value);
                self.charge(to - from)?;
                for i in from..to {
                    self.heap.write_array(*dest, i, value)?;
                }
                None
            }
            _ => return Ok(None),
        };
        Ok(Some(out))
    }
}
