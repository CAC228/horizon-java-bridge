//! Optional values and typed higher-order calls. All guest callbacks use
//! the normal dispatcher, depth limit, fuel counter, and exception channel.
use super::*;

pub(super) const OPTIONAL: &str = "java/util/Optional";
pub(super) const NPE: &str = "java/lang/NullPointerException";
pub(super) const STATE: &str = "java/lang/IllegalStateException";
pub(super) const ABSENT: &str = "java/util/NoSuchElementException";
pub(super) const FUNCTION: Member<'static> = Member {
    owner: "java/util/function/Function",
    name: "apply",
    desc: "(Ljava/lang/Object;)Ljava/lang/Object;",
};
pub(super) const PREDICATE: Member<'static> = Member {
    owner: "java/util/function/Predicate",
    name: "test",
    desc: "(Ljava/lang/Object;)Z",
};
pub(super) const CONSUMER: Member<'static> = Member {
    owner: "java/util/function/Consumer",
    name: "accept",
    desc: "(Ljava/lang/Object;)V",
};
pub(super) const SUPPLIER: Member<'static> = Member {
    owner: "java/util/function/Supplier",
    name: "get",
    desc: "()Ljava/lang/Object;",
};
pub(super) const RUNNABLE: Member<'static> = Member {
    owner: "java/lang/Runnable",
    name: "run",
    desc: "()V",
};

impl Session<'_> {
    /// Convenience for application bindings. Value::Null means Optional.empty().
    pub fn optional(&mut self, item: Value) -> Res<Value> {
        self.heap.optional(item)
    }
    pub fn optional_value(&self, v: Value) -> Res<Value> {
        self.heap.optional_value(v)
    }

    pub(super) fn callback(
        &mut self,
        host: &mut dyn Host,
        f: Member<'_>,
        receiver: Value,
        args: &[Value],
    ) -> Res<Value> {
        self.dispatch(host, f, Some(receiver), args, Kind::Interface)?
            .ok_or("callback returned void".into())
    }
    pub(super) fn action(
        &mut self,
        host: &mut dyn Host,
        f: Member<'_>,
        receiver: Value,
        args: &[Value],
    ) -> Res<()> {
        self.dispatch(host, f, Some(receiver), args, Kind::Interface)?;
        Ok(())
    }
    pub(super) fn optional_call(
        &mut self,
        host: &mut dyn Host,
        m: Member<'_>,
        recv: Option<Value>,
        args: &[Value],
    ) -> Res<Option<Option<Value>>> {
        let Some(v) = recv else {
            let item = match (m.name, m.desc, args) {
                ("empty", "()Ljava/util/Optional;", []) => Null,
                ("of", "(Ljava/lang/Object;)Ljava/util/Optional;", [Null]) => {
                    return self.raise(NPE);
                }
                ("of" | "ofNullable", "(Ljava/lang/Object;)Ljava/util/Optional;", [x]) => *x,
                _ => return Ok(None),
            };
            return Ok(Some(Some(self.heap.optional(item)?)));
        };
        let item = self.heap.optional_value(v)?;
        let present = item != Null;
        let result = match (m.name, m.desc, args) {
            ("isPresent", "()Z", []) => I(present as i32),
            ("isEmpty", "()Z", []) => I(!present as i32),
            ("orElse", "(Ljava/lang/Object;)Ljava/lang/Object;", [other]) => {
                if present {
                    item
                } else {
                    *other
                }
            }
            ("get" | "orElseThrow", "()Ljava/lang/Object;", []) => {
                if present {
                    item
                } else {
                    return self.raise(ABSENT);
                }
            }
            (
                "orElseGet" | "orElseThrow",
                "(Ljava/util/function/Supplier;)Ljava/lang/Object;",
                [f],
            ) => {
                if present {
                    item
                } else {
                    let out = self.callback(host, SUPPLIER, *f, &[])?;
                    if m.name == "orElseThrow" {
                        return self.throw_guest(out);
                    }
                    out
                }
            }
            ("or", "(Ljava/util/function/Supplier;)Ljava/util/Optional;", [f]) => {
                if *f == Null {
                    return self.raise(NPE);
                }
                if present {
                    v
                } else {
                    let out = self.callback(host, SUPPLIER, *f, &[])?;
                    if out == Null {
                        return self.raise(NPE);
                    }
                    out
                }
            }
            ("map" | "flatMap", "(Ljava/util/function/Function;)Ljava/util/Optional;", [f]) => {
                if *f == Null {
                    return self.raise(NPE);
                }
                if !present {
                    v
                } else {
                    let out = self.callback(host, FUNCTION, *f, &[item])?;
                    if m.name == "map" {
                        self.heap.optional(out)?
                    } else if out == Null {
                        return self.raise(NPE);
                    } else {
                        out
                    }
                }
            }
            ("filter", "(Ljava/util/function/Predicate;)Ljava/util/Optional;", [f]) => {
                if *f == Null {
                    return self.raise(NPE);
                }
                if !present || self.callback(host, PREDICATE, *f, &[item])? == I(1) {
                    v
                } else {
                    self.heap.optional(Null)?
                }
            }
            ("ifPresent", "(Ljava/util/function/Consumer;)V", [f]) => {
                if present {
                    self.action(host, CONSUMER, *f, &[item])?;
                }
                return Ok(Some(None));
            }
            (
                "ifPresentOrElse",
                "(Ljava/util/function/Consumer;Ljava/lang/Runnable;)V",
                [yes, no],
            ) => {
                if present {
                    self.action(host, CONSUMER, *yes, &[item])?;
                } else {
                    self.action(host, RUNNABLE, *no, &[])?;
                }
                return Ok(Some(None));
            }
            ("equals", "(Ljava/lang/Object;)Z", [x]) => {
                if *x == v {
                    I(1)
                } else if *x == Null || self.class_of(*x)? != OPTIONAL {
                    I(0)
                } else {
                    I(equal(&self.heap, item, self.heap.optional_value(*x)?)? as i32)
                }
            }
            ("stream", "()Ljava/util/stream/Stream;", []) => {
                let list =
                    self.heap
                        .make_list(if present { vec![item] } else { vec![] }, false, true)?;
                self.new_pipeline(list)?
            }
            _ => return Ok(None),
        };
        Ok(Some(Some(result)))
    }
}
