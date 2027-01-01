//! Explicit bootstrap contracts. No bootstrap class is loaded or invoked.
//! Each closure stores a source class, a constant-pool site and captured values.
//! Invocation resolves the handle in that class and re-enters regular dispatch.
use super::super::class::Dynamic;
use super::library::{boxed_name, boxed_type};
use super::*;

impl Vm {
    /// Allow a trusted host to inspect a validated bootstrap target. Captures
    /// stay in the session and no guest method is executed.
    pub fn closure_target(&self, h: &Heap, v: Value) -> Option<(u8, Member<'_>)> {
        let (origin, index, _) = h.closure(v)?;
        let c = self.class(&origin)?;
        let d = c.dynamic(index).ok()?;
        let t = target(c, &d, &Sig::parse(d.desc).ok()?).ok()?;
        Some((t.reference_kind, t.target))
    }
}
const METAFACTORY: &str = "(Ljava/lang/invoke/MethodHandles$Lookup;Ljava/lang/String;Ljava/lang/invoke/MethodType;Ljava/lang/invoke/MethodType;Ljava/lang/invoke/MethodHandle;Ljava/lang/invoke/MethodType;)Ljava/lang/invoke/CallSite;";
const CONCAT: &str = "(Ljava/lang/invoke/MethodHandles$Lookup;Ljava/lang/String;Ljava/lang/invoke/MethodType;)Ljava/lang/invoke/CallSite;";
const CONCAT_RECIPE: &str = "(Ljava/lang/invoke/MethodHandles$Lookup;Ljava/lang/String;Ljava/lang/invoke/MethodType;Ljava/lang/String;[Ljava/lang/Object;)Ljava/lang/invoke/CallSite;";
const STRING: &str = "java/lang/String";
const ALT: &str = "(Ljava/lang/invoke/MethodHandles$Lookup;Ljava/lang/String;Ljava/lang/invoke/MethodType;[Ljava/lang/Object;)Ljava/lang/invoke/CallSite;";
const LAMBDA: &str = "java/lang/invoke/LambdaMetafactory";
const SWITCH: &str = "java/lang/runtime/SwitchBootstraps";

struct Target<'a> {
    erased: &'a str,
    bridges: Vec<&'a str>,
    concrete: Sig<'a>,
    target: Member<'a>,
    reference_kind: u8,
}
fn target<'a>(c: &'a Class, d: &Dynamic<'a>, factory: &Sig<'a>) -> Res<Target<'a>> {
    let [sam, impl_handle, typed, rest @ ..] = d.args else {
        return Err("bad lambda bootstrap arity".into());
    };
    let erased = c.method_type(*sam)?;
    let method = Sig::parse(erased)?;
    let mut bridges = vec![];
    match (d.bootstrap.owner, d.bootstrap.name, d.bootstrap.desc, rest) {
        (LAMBDA, "metafactory", METAFACTORY, []) => {}
        (LAMBDA, "altMetafactory", ALT, [flags, count, extra @ ..]) => {
            // Only FLAG_BRIDGES. No serialization or marker interfaces.
            if !matches!(c.constant(*flags)?, Constant::Number(Value::I(4)))
                || extra.len() > 16
                || !matches!(c.constant(*count)?,Constant::Number(Value::I(n)) if n as usize==extra.len())
            {
                return Err("unsupported alternate lambda flags".into());
            }
            for &index in extra {
                let desc = c.method_type(index)?;
                let alternate = Sig::parse(desc)?;
                if alternate.args.len() != method.args.len()
                    || alternate.result.is_some() != method.result.is_some()
                    || alternate
                        .args
                        .iter()
                        .zip(&method.args)
                        .chain(alternate.result.iter().zip(&method.result))
                        .any(|(a, b)| a != b && !matches!((a, b), (Ty::R(_), Ty::R(_))))
                {
                    return Err("alternate bridge type mismatch".into());
                }
                bridges.push(desc);
            }
        }
        _ => return Err("unavailable lambda bootstrap".into()),
    }
    let concrete = Sig::parse(c.method_type(*typed)?)?;
    let (reference_kind, target) = c.handle(*impl_handle)?;
    let impl_sig = Sig::parse(target.desc)?;
    let count = impl_sig.args.len() + usize::from(matches!(reference_kind, 5 | 7 | 9));
    if method.args.len() != concrete.args.len()
        || factory.args.len() + method.args.len() != count
        || method.result.is_some() != concrete.result.is_some()
        || method.result.is_some() && reference_kind != 8 && impl_sig.result.is_none()
        || reference_kind == 8 && impl_sig.result.is_some()
    {
        return Err("incompatible lambda signature".into());
    }
    for (a, b) in method
        .args
        .iter()
        .zip(&concrete.args)
        .chain(method.result.iter().zip(&concrete.result))
    {
        if a != b && !matches!((a, b), (Ty::R(_), Ty::R(_))) {
            return Err("lambda erasure mismatch".into());
        }
    }
    Ok(Target {
        erased,
        bridges,
        concrete,
        target,
        reference_kind,
    })
}
pub(crate) fn accepts_site(c: &Class, index: u16) -> bool {
    let Ok(d) = c.dynamic(index) else {
        return false;
    };
    let Ok(sig) = Sig::parse(d.desc) else {
        return false;
    };
    if d.bootstrap.owner == super::records::OWNER {
        return super::records::validate(c, &d).is_ok();
    }
    if d.bootstrap.owner == SWITCH {
        return switch_site(c, &d, &sig);
    }
    let Some(Ty::R(result)) = sig.result else {
        return false;
    };
    let b = d.bootstrap;
    match (b.owner, b.name, b.desc) {
        (LAMBDA, "metafactory", METAFACTORY) | (LAMBDA, "altMetafactory", ALT) => {
            !result.starts_with('[') && target(c, &d, &sig).is_ok()
        }
        ("java/lang/invoke/StringConcatFactory", "makeConcat", CONCAT) => {
            result == STRING && d.args.is_empty()
        }
        ("java/lang/invoke/StringConcatFactory", "makeConcatWithConstants", CONCAT_RECIPE) => {
            let Some((&ix, extra)) = d.args.split_first() else {
                return false;
            };
            let Ok(Constant::Text(recipe)) = c.constant(ix) else {
                return false;
            };
            result == STRING
                && recipe.bytes().filter(|&b| b == 1).count() == sig.args.len()
                && recipe.bytes().filter(|&b| b == 2).count() == extra.len()
                && extra.iter().all(|&i| c.constant(i).is_ok())
        }
        _ => false,
    }
}
fn append(out: &mut String, part: &str) -> Res<()> {
    if out.len() + part.len() > 4096 {
        return Err("concatenated string too long".into());
    }
    out.push_str(part);
    Ok(())
}
impl Session<'_> {
    pub(super) fn dynamic_call(
        &mut self,
        host: &mut dyn Host,
        c: &Class,
        f: &mut Frame<'_>,
    ) -> Res<()> {
        let site = f.u16()?;
        if f.u16()? != 0 {
            return Err("nonzero invokedynamic padding".into());
        }
        let d = c.dynamic(site)?;
        let sig = Sig::parse(d.desc)?;
        let values = f.args(sig.args.len())?;
        for (v, t) in values.iter().zip(&sig.args) {
            self.check(host, *v, *t)?;
        }
        if d.bootstrap.owner == super::records::OWNER {
            return f.push(self.record_call(host, c, &d, &values)?);
        }
        if d.bootstrap.owner == SWITCH {
            return f.push(self.switch_dynamic(host, c, &d, &sig, &values)?);
        }
        let Some(Ty::R(result)) = sig.result else {
            return Err("unsupported invokedynamic return".into());
        };
        let b = d.bootstrap;
        let v = match (b.owner, b.name, b.desc) {
            (LAMBDA, "metafactory", METAFACTORY) | (LAMBDA, "altMetafactory", ALT) => {
                if result.starts_with('[')
                    || self.vm.class(result).is_some_and(|c| c.flags & 0x0200 == 0)
                {
                    return Err("lambda factory type is not an interface".into());
                }
                let t = target(c, &d, &sig)?;
                if let Some(iface) = self.vm.class(result)
                    && let Some(sam) = iface.lookup(d.name, t.erased)
                    && (sam.flags & 0x0400 == 0 || sam.flags & 8 != 0)
                {
                    return Err("expected abstract SAM".into());
                }
                self.heap.lambda(result, c.name(), site, values)?
            }
            ("java/lang/invoke/StringConcatFactory", "makeConcat", CONCAT)
                if result == STRING && d.args.is_empty() =>
            {
                let mut out = String::new();
                for (v, t) in values.into_iter().zip(sig.args) {
                    append(&mut out, &self.repr(v, t)?)?;
                }
                self.heap.string(&out)?
            }
            ("java/lang/invoke/StringConcatFactory", "makeConcatWithConstants", CONCAT_RECIPE)
                if result == STRING =>
            {
                let (&index, constants) = d.args.split_first().ok_or("missing concat recipe")?;
                let Constant::Text(recipe) = c.constant(index)? else {
                    return Err("non-text concat recipe".into());
                };
                let mut out = String::new();
                let mut args = values.into_iter().zip(sig.args);
                let mut constants = constants.iter();
                for ch in recipe.chars() {
                    match ch {
                        '\u{1}' => {
                            let (v, t) = args.next().ok_or("concat argument count")?;
                            append(&mut out, &self.repr(v, t)?)?;
                        }
                        '\u{2}' => {
                            let ix = constants.next().ok_or("concat constant count")?;
                            let v = self.constant(c, *ix)?;
                            let t = match v {
                                Value::I(_) => Ty::I(b'I'),
                                Value::J(_) => Ty::J,
                                Value::F(_) => Ty::F,
                                Value::D(_) => Ty::D,
                                _ => Ty::R(STRING),
                            };
                            append(&mut out, &self.repr(v, t)?)?;
                        }
                        other => append(&mut out, other.encode_utf8(&mut [0; 4]))?,
                    }
                }
                if args.next().is_some() || constants.next().is_some() {
                    return Err("unused concat input".into());
                }
                self.heap.string(&out)?
            }
            _ => return Err(format!("unverified bootstrap {}.{}", b.owner, b.name)),
        };
        f.push(v)
    }
    fn adapt(&mut self, host: &dyn Host, v: Value, src: Ty<'_>, dest: Ty<'_>) -> Res<Value> {
        use Value::{D, F, J};
        self.check(host, v, src)?;
        let v = match (src, dest) {
            (Ty::R(_), Ty::R(_)) => v,
            (Ty::R(_), _) => {
                let from = boxed_type(self.heap.class_of(v)?).ok_or("unsupported unboxing")?;
                let value = self.heap.unbox(v)?;
                return self.adapt(host, value, from, dest);
            }
            (_, Ty::R(_)) => self.box_value(boxed_name(src)?, v)?,
            (a, b) if a == b => v,
            (Ty::I(b'B'), Ty::I(b'S')) | (Ty::I(b'B' | b'C' | b'S'), Ty::I(b'I')) => v,
            (Ty::I(b'I' | b'B' | b'C' | b'S'), Ty::J) => J(v.int()? as i64),
            (Ty::I(b'I' | b'B' | b'C' | b'S'), Ty::F) => F(v.int()? as f32),
            (Ty::I(b'I' | b'B' | b'C' | b'S'), Ty::D) => D(v.int()? as f64),
            (Ty::J, Ty::F) => F(v.long()? as f32),
            (Ty::J, Ty::D) => D(v.long()? as f64),
            (Ty::F, Ty::D) => D(v.float()? as f64),
            _ => return Err("unsupported lambda adaptation".into()),
        };
        self.check(host, v, dest)?;
        Ok(v)
    }
    pub(super) fn apply_lambda(
        &mut self,
        host: &mut dyn Host,
        origin: &str,
        index: u16,
        mut captured: Vec<Value>,
        m: Member<'_>,
        args: &[Value],
    ) -> Res<Option<Value>> {
        let c = self.vm.class(origin).ok_or("lambda origin missing")?;
        let d = c.dynamic(index)?;
        let sig = Sig::parse(d.desc)?;
        let t = target(c, &d, &sig)?;
        if d.name != m.name
            || (t.erased != m.desc && !t.bridges.contains(&m.desc))
            || sig.args.len() != captured.len()
            || args.len() != t.concrete.args.len()
        {
            return Err("lambda call does not match SAM".into());
        }
        let desc = Sig::parse(t.target.desc)?;
        let mut source = sig.args;
        source.extend_from_slice(&t.concrete.args);
        captured.extend_from_slice(args);
        let mut inputs = captured.into_iter().zip(source);
        let kind = match t.reference_kind {
            5 => Kind::Virtual,
            6 => Kind::Static,
            7 | 8 => Kind::Special,
            9 => Kind::Interface,
            _ => return Err("invalid method handle".into()),
        };
        let recv = if kind == Kind::Static {
            None
        } else if t.reference_kind == 8 {
            Some(self.allocate(host, t.target.owner)?)
        } else {
            let (v, ty) = inputs.next().ok_or("missing captured receiver")?;
            Some(self.adapt(host, v, ty, Ty::R(t.target.owner))?)
        };
        let mut params = Vec::with_capacity(desc.args.len());
        for ((value, from), to) in inputs.zip(desc.args) {
            params.push(self.adapt(host, value, from, to)?);
        }
        let mut result = self.dispatch(host, t.target, recv, &params, kind)?;
        let mut source = desc.result;
        if t.reference_kind == 8 {
            result = recv;
            source = Some(Ty::R(t.target.owner));
        }
        let Some(to) = t.concrete.result else {
            return Ok(None);
        };
        let x = self.adapt(
            host,
            result.ok_or("missing lambda return")?,
            source.ok_or("missing lambda type")?,
            to,
        )?;
        Ok(Some(x))
    }
}

fn switch_site(c: &Class, d: &Dynamic<'_>, sig: &Sig<'_>) -> bool {
    let b = d.bootstrap;
    if b.owner != SWITCH
        || b.name != d.name
        || b.desc != ALT
        || !matches!(b.name, "typeSwitch" | "enumSwitch")
        || !matches!(sig.args.as_slice(), [Ty::R(_), Ty::I(b'I')])
        || sig.result != Some(Ty::I(b'I'))
    {
        return false;
    }
    d.args.iter().all(|&index| match c.constant(index) {
        Ok(Constant::Type(_) | Constant::Text(_)) => true,
        Ok(Constant::Number(Value::I(_))) => b.name == "typeSwitch",
        _ => false,
    })
}
impl Session<'_> {
    fn switch_dynamic(
        &mut self,
        host: &mut dyn Host,
        c: &Class,
        d: &Dynamic<'_>,
        sig: &Sig<'_>,
        values: &[Value],
    ) -> Res<Value> {
        use Value::{D, F, I, J, Null};
        let [v, I(start)] = values else {
            return Err("pattern switch arguments".into());
        };
        if !switch_site(c, d, sig) {
            return Err("unsupported pattern switch".into());
        }
        if *start < 0 || *start as usize > d.args.len() {
            return self.raise("java/lang/IndexOutOfBoundsException");
        }
        if *v == Null {
            return Ok(I(-1));
        }
        let is_enum = d.name == "enumSwitch";
        let enum_name = if is_enum {
            if !self.instance(host, *v, "java/lang/Enum")? {
                return Err("enum switch needs an Enum receiver".into());
            }
            let owner = self.class_of(*v)?.to_owned();
            let method = Member {
                owner: &owner,
                name: "name",
                desc: "()Ljava/lang/String;",
            };
            let text = self
                .dispatch(host, method, Some(*v), &[], Kind::Virtual)?
                .ok_or("missing enum name")?;
            Some(self.text(text)?.to_owned())
        } else {
            None
        };
        let remaining = d.args.len() - *start as usize;
        if self.fuel - self.steps < remaining as u32 {
            return Err("pattern switch fuel limit".into());
        }
        self.steps += remaining as u32;
        for (i, &label) in d.args.iter().enumerate().skip(*start as usize) {
            let hit = match c.constant(label)? {
                Constant::Type(name) => self.instance(host, *v, name)?,
                Constant::Text(s) => {
                    if let Some(name) = &enum_name {
                        name == s
                    } else {
                        self.heap.text(*v).ok() == Some(s)
                    }
                }
                Constant::Number(I(n)) if !is_enum => {
                    let value = match self.heap.unbox(*v) {
                        Ok(I(k)) if self.class_of(*v)? != "java/lang/Boolean" => Some(k),
                        Ok(J(k)) => Some(k as i32),
                        Ok(F(k)) => Some(k as i32),
                        Ok(D(k)) => Some(k as i32),
                        _ => None,
                    };
                    value == Some(n)
                }
                _ => return Err("unsupported switch label".into()),
            };
            if hit {
                return Ok(I(i as i32));
            }
        }
        Ok(I(d.args.len() as i32))
    }
}
