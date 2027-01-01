//! Explicit hand-off from registration to bounded guest ticks.
use super::super::Instruction as Op;
use super::*;
impl Vm {
    pub fn bind_tick(&mut self, owner: &str, name: &str, desc: &str) {
        self.tick = Some((owner.to_owned(), name.to_owned(), desc.to_owned()));
    }
    pub fn link_service(&mut self, base: &str, provider: &str) {
        self.services.insert(base.to_owned(), provider.to_owned());
    }
    pub fn tick_services(&mut self) -> Res<()> {
        // Project independent singleton initializers only on registration
        // holders. Never project a branching, duplicated or read-back field.
        for c in self.classes.values() {
            if !c.has_static_initializer() {
                continue;
            }
            let Ok(ops) = c.instructions("<clinit>", "()V") else {
                continue;
            };
            if !ops.iter().any(|o|matches!(o,Op::Member(184,m) if m.name=="create" && m.owner.ends_with("Registrate"))) {continue}
            if ops
                .iter()
                .any(|o| matches!(o, Op::Other(153..=171 | 191 | 198..=201)))
            {
                continue;
            }
            for w in ops.windows(4) {
                let [
                    Op::Type(187, t),
                    Op::Other(89),
                    Op::Member(183, new),
                    Op::Member(179, dst),
                ] = w
                else {
                    continue;
                };
                if dst.owner != c.name()
                    || new.owner != *t
                    || new.name != "<init>"
                    || new.desc != "()V"
                    || dst.desc != format!("L{t};")
                {
                    continue;
                }
                let Some(f) = c.field(dst.name, dst.desc) else {
                    continue;
                };
                if f.flags&24!=24 || ops.iter().filter(|o|matches!(o,Op::Member(178|179,a) if a.owner==dst.owner && a.name==dst.name)).count()!=1 {continue}
                self.singletons.insert(f.slot, t.to_string());
            }
        }
        Ok(())
    }
}
impl Session<'_> {
    pub(super) fn registered_value(
        &mut self,
        host: &mut dyn Host,
        m: Member<'_>,
        slot: u32,
        ty: Ty<'_>,
    ) -> Res<Option<Value>> {
        if self.vm.tick.is_none() || self.statics.local.contains(m.owner) {
            return Ok(None);
        }
        if let Some(v) = host.registered_field(&mut self.heap, m)? {
            self.check(host, v, ty)?;
            return Ok(Some(v));
        }
        let Some(t) = self.vm.singletons.get(&slot) else {
            return Ok(None);
        };
        if let Some(value) = self.scoped.services.get(&slot) {
            return value.map(Some).ok_or("circular service constructor".into());
        }
        self.scoped.services.insert(slot, None);
        let v = self.allocate(host, t)?;
        self.dispatch(
            host,
            Member {
                owner: t,
                name: "<init>",
                desc: "()V",
            },
            Some(v),
            &[],
            Kind::Special,
        )?;
        self.check(host, v, ty)?;
        self.scoped.services.insert(slot, Some(v));
        Ok(Some(v))
    }
    pub(super) fn service_method(
        &mut self,
        host: &mut dyn Host,
        m: Member<'_>,
        r: Option<Value>,
        a: &[Value],
    ) -> Res<Option<Option<Value>>> {
        if self.vm.tick.is_none() {
            return Ok(None);
        }
        let v = match (m.owner, m.name, m.desc, r, a) {
            ("java/lang/Thread", "currentThread", "()Ljava/lang/Thread;", None, []) => {
                self.heap.external("java/lang/Thread", 0)?
            }
            ("java/lang/Class", "getClassLoader", "()Ljava/lang/ClassLoader;", Some(_), [])
            | (
                "java/lang/Thread",
                "getContextClassLoader",
                "()Ljava/lang/ClassLoader;",
                Some(_),
                [],
            ) => self.heap.external("java/lang/ClassLoader", 0)?,
            (
                "java/util/ServiceLoader",
                "load",
                "(Ljava/lang/Class;Ljava/lang/ClassLoader;)Ljava/util/ServiceLoader;",
                None,
                [token, loader],
            ) if self.heap.class_of(*loader)? == "java/lang/ClassLoader" => {
                let name = self.heap.represented_type(*token)?;
                let provider = self
                    .vm
                    .services
                    .get(name)
                    .ok_or_else(|| format!("no selected provider for {name}"))?;
                if self.scoped.providers.len() >= 32 {
                    return Err("service request budget".into());
                }
                let i = self.scoped.providers.len();
                self.scoped
                    .providers
                    .push((name.into(), provider.clone(), None));
                self.heap.external("java/util/ServiceLoader", i as u32)?
            }
            ("java/util/ServiceLoader", "findFirst", "()Ljava/util/Optional;", Some(o), []) => {
                let idx = self.heap.id(o)? as usize;
                let (base, t, item) = self
                    .scoped
                    .providers
                    .get(idx)
                    .ok_or("service loader")?
                    .clone();
                let v = if let Some(value) = item {
                    value
                } else {
                    let v = self.allocate(host, &t)?;
                    self.dispatch(
                        host,
                        Member {
                            owner: &t,
                            name: "<init>",
                            desc: "()V",
                        },
                        Some(v),
                        &[],
                        Kind::Special,
                    )?;
                    if !self.instance(host, v, &base)? {
                        return Err("invalid service type".into());
                    }
                    self.scoped.providers[idx].2 = Some(v);
                    v
                };
                self.heap.optional(v)?
            }
            (_, "forEach", "(Lit/unimi/dsi/fastutil/longs/LongConsumer;)V", Some(obj), [fun])
                if self.vm.class(self.class_of(obj)?).is_some_and(|c| {
                    c.lookup("iterator", "()Lit/unimi/dsi/fastutil/longs/LongIterator;")
                        .is_some()
                        && c.lookup(m.name, m.desc).is_none()
                }) =>
            {
                if *fun == Value::Null {
                    return self.raise("java/lang/NullPointerException");
                }
                let iter = self
                    .dispatch(
                        host,
                        Member {
                            owner: m.owner,
                            name: "iterator",
                            desc: "()Lit/unimi/dsi/fastutil/longs/LongIterator;",
                        },
                        Some(obj),
                        &[],
                        Kind::Virtual,
                    )?
                    .ok_or("long iterator")?;
                let it = "it/unimi/dsi/fastutil/longs/LongIterator";
                loop {
                    self.charge(1)?;
                    if self.dispatch(
                        host,
                        Member {
                            owner: it,
                            name: "hasNext",
                            desc: "()Z",
                        },
                        Some(iter),
                        &[],
                        Kind::Interface,
                    )? == Some(Value::I(0))
                    {
                        break;
                    }
                    let k = self
                        .dispatch(
                            host,
                            Member {
                                owner: it,
                                name: "nextLong",
                                desc: "()J",
                            },
                            Some(iter),
                            &[],
                            Kind::Interface,
                        )?
                        .ok_or("missing long")?;
                    self.dispatch(
                        host,
                        Member {
                            owner: "it/unimi/dsi/fastutil/longs/LongConsumer",
                            name: "accept",
                            desc: "(J)V",
                        },
                        Some(*fun),
                        &[k],
                        Kind::Interface,
                    )?;
                }
                return Ok(Some(None));
            }
            _ => return Ok(None),
        };
        Ok(Some(Some(v)))
    }
}
impl Session<'_> {
    pub fn call_sam(
        &mut self,
        host: &mut dyn Host,
        v: Value,
        owner: &str,
        name: &str,
        desc: &str,
        args: &[Value],
    ) -> Res<Option<Value>> {
        self.guard(|s| {
            if s.vm.tick.is_none() || s.heap.closure(v).is_none() {
                return Err("expected linked codec lambda".into());
            }
            s.dispatch(
                host,
                Member { owner, name, desc },
                Some(v),
                args,
                Kind::Interface,
            )
        })
    }
    pub fn box_primitive(&mut self, ty: &str, v: Value) -> Res<Value> {
        self.heap.box_value(ty, v)
    }
}
