//! Exact, prelinked Mixin hooks. No new instructions are emitted and no
//! dynamic class loading is allowed while an event session is running.
use super::{Member, Res, Vm};
use crate::Instruction;

#[derive(Clone, Copy, PartialEq, Eq)]
enum At {
    Call,
    Body,
    Return,
}

#[derive(Clone)]
struct Name(String, String, String);
impl Name {
    fn new(m: Member<'_>) -> Self {
        Self(m.owner.into(), m.name.into(), m.desc.into())
    }
    fn get(&self) -> Member<'_> {
        Member {
            owner: &self.0,
            name: &self.1,
            desc: &self.2,
        }
    }
}

pub(super) struct Hook {
    from: Name,
    call: Option<Name>,
    handler: Name,
    at: At,
    capture_args: bool,
}

impl Vm {
    fn add_hook(
        &mut self,
        from: Member<'_>,
        call: Option<Member<'_>>,
        handler: Member<'_>,
        at: At,
    ) -> Res<()> {
        if self.hooks.len() >= 128
            || from == handler
            || from.name.starts_with('<')
            || handler.name.starts_with('<')
            || call.is_some_and(|m| m.name.starts_with('<'))
        {
            return Err("unsupported transformation".into());
        }
        let source = self.class(from.owner).ok_or("missing mixin target")?;
        let guest = self.class(handler.owner).ok_or("missing handler")?;
        let valid = |c: &crate::Class, m: Member<'_>| {
            c.methods().any(|d| {
                d.name == m.name
                    && d.descriptor == m.desc
                    && d.is_static
                    && d.flags & (0x20 | 0x100 | 0x400) == 0
                    && d.supported_body
            })
        };
        if !valid(source, from) || !valid(guest, handler) {
            return Err("expected concrete static methods".into());
        }
        let result = from.desc.split_once(')').ok_or("missing descriptor")?.1;
        let mut capture_args = false;
        match (at, call) {
            (At::Call, Some(m)) if handler.desc == m.desc => {
                let hits = source
                    .instructions(from.name, from.desc)?
                    .into_iter()
                    .filter(|op| matches!(op,Instruction::Member(184,k) if *k==m))
                    .count();
                if hits != 1 {
                    return Err("ambiguous static redirect".into());
                }
            }
            (At::Body, None) if from.desc == handler.desc => {}
            (At::Return, None)
                if result != "V" && handler.desc == format!("({result}){result}") => {}
            (At::Return, None)
                if result != "V"
                    && from
                        .desc
                        .strip_prefix('(')
                        .is_some_and(|tail| handler.desc == format!("({result}{tail}")) =>
            {
                capture_args = true;
            }
            _ => return Err("incompatible mixin descriptors".into()),
        }
        // A callback may be another mixin target. Only adding an edge whose
        // destination already reaches its source would make this graph cyclic.
        let mut next = vec![handler];
        let mut seen = Vec::new();
        while let Some(node) = next.pop() {
            if node == from {
                return Err("nested transformation cycle".into());
            }
            if seen.contains(&node) {
                continue;
            }
            seen.push(node);
            next.extend(
                self.hooks
                    .iter()
                    .filter(|h| h.from.get() == node)
                    .map(|h| h.handler.get()),
            );
        }
        for h in self.hooks.iter().filter(|h| h.from.get() == from) {
            let conflict = match (h.at, at) {
                (At::Call, At::Call) => h.call.as_ref().map(Name::get) == call,
                (At::Return, _) | (_, At::Return) => h.handler.get() == handler,
                // Overwriting cannot silently discard a redirect or another body.
                _ => true,
            };
            if conflict {
                return Err("conflicting mixin".into());
            }
        }
        self.hooks.push(Hook {
            from: Name::new(from),
            call: call.map(Name::new),
            handler: Name::new(handler),
            at,
            capture_args,
        });
        Ok(())
    }
    /// One INVOKESTATIC with no captured enclosing arguments.
    pub fn redirect_static(
        &mut self,
        from: Member<'_>,
        call: Member<'_>,
        to: Member<'_>,
    ) -> Res<()> {
        self.add_hook(from, Some(call), to, At::Call)
    }
    pub fn overwrite_static(&mut self, from: Member<'_>, to: Member<'_>) -> Res<()> {
        self.add_hook(from, None, to, At::Body)
    }
    pub fn modify_static_return(&mut self, from: Member<'_>, to: Member<'_>) -> Res<()> {
        self.add_hook(from, None, to, At::Return)
    }
    pub(super) fn redirect(&self, from: Member<'_>, call: Member<'_>) -> Option<Member<'_>> {
        self.hooks
            .iter()
            .find(|h| {
                h.at == At::Call
                    && h.from.get() == from
                    && h.call.as_ref().is_some_and(|k| k.get() == call)
            })
            .map(|h| h.handler.get())
    }
    pub(super) fn replacement(&self, from: Member<'_>) -> Option<Member<'_>> {
        self.hooks
            .iter()
            .find(|h| h.at == At::Body && h.from.get() == from)
            .map(|h| h.handler.get())
    }
    // Link order is the evaluation order. No allocation on the dispatch path.
    pub(super) fn modifiers<'v, 'm>(
        &'v self,
        from: Member<'m>,
    ) -> impl Iterator<Item = (Member<'v>, bool)> {
        self.hooks
            .iter()
            .filter(move |h| h.at == At::Return && h.from.get() == from)
            .map(|h| (h.handler.get(), h.capture_args))
    }
}
