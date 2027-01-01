//! Session-local FIFO and stack operations. Null elements are not permitted.
use super::{optional::*, *};

pub(super) const ARRAY_DEQUE: &str = "java/util/ArrayDeque";
pub(super) const DEQUE: &str = "java/util/Deque";
pub(super) const QUEUE: &str = "java/util/Queue";
impl Session<'_> {
    pub(super) fn deque_call(
        &mut self,
        m: Member<'_>,
        v: Value,
        args: &[Value],
    ) -> Res<Option<Option<Value>>> {
        if !matches!(
            m.owner,
            ARRAY_DEQUE | DEQUE | QUEUE | ITERABLE | COLLECTION | "java/util/SequencedCollection"
        ) {
            return Ok(None);
        }
        let n = self.heap.deque_items(v).ok_or("queue type")?.len();
        let result = match (m.name, m.desc, args) {
            ("<init>", "()V", []) if m.owner == ARRAY_DEQUE => None,
            ("<init>", "(I)V", [I(size)])
                if m.owner == ARRAY_DEQUE && *size <= crate::MAX_ARRAY_LEN as i32 =>
            {
                None
            }
            ("<init>", "(Ljava/util/Collection;)V", [source]) if m.owner == ARRAY_DEQUE => {
                if *source == Null {
                    return self.raise(NPE);
                }
                let it = self.heap.iterator(*source)?;
                while let Some(value) = self.heap.advance(it, true)? {
                    if value == Null {
                        return self.raise(NPE);
                    }
                    self.heap.add_deque(v, value, false)?;
                }
                None
            }
            ("size", "()I", []) => Some(I(n as i32)),
            ("isEmpty", "()Z", []) => Some(I((n == 0) as i32)),
            ("clear", "()V", []) => {
                self.charge(n)?;
                self.heap.clear_deque(v)?;
                None
            }
            ("iterator", "()Ljava/util/Iterator;", []) => Some(self.heap.iterator(v)?),
            ("add" | "offer" | "offerLast" | "offerFirst", "(Ljava/lang/Object;)Z", [x])
            | ("push" | "addFirst" | "addLast", "(Ljava/lang/Object;)V", [x]) => {
                if *x == Null {
                    return self.raise(NPE);
                }
                self.heap
                    .add_deque(v, *x, matches!(m.name, "offerFirst" | "addFirst" | "push"))?;
                if m.desc.ends_with('V') {
                    None
                } else {
                    Some(I(1))
                }
            }
            (
                "poll" | "pollFirst" | "pollLast" | "remove" | "removeFirst" | "removeLast" | "pop"
                | "peek" | "peekFirst" | "peekLast" | "getFirst" | "getLast" | "element",
                "()Ljava/lang/Object;",
                [],
            ) => {
                if n == 0 {
                    if !m.name.starts_with("peek") && !m.name.starts_with("poll") {
                        return self.raise(ABSENT);
                    }
                    Some(Null)
                } else {
                    let at = if m.name.ends_with("Last") { n - 1 } else { 0 };
                    if m.name.starts_with("peek")
                        || m.name.starts_with("get")
                        || m.name == "element"
                    {
                        Some(self.heap.deque_items(v).ok_or("queue type")?[at])
                    } else {
                        Some(self.heap.remove_deque(v, at)?)
                    }
                }
            }
            (
                "contains" | "remove" | "removeFirstOccurrence" | "removeLastOccurrence",
                "(Ljava/lang/Object;)Z",
                [x],
            ) => {
                self.charge(n)?;
                let mut found = None;
                for (i, &item) in self
                    .heap
                    .deque_items(v)
                    .ok_or("queue type")?
                    .iter()
                    .enumerate()
                {
                    if equal(&self.heap, *x, item)? {
                        found = Some(i);
                        if m.name != "removeLastOccurrence" {
                            break;
                        }
                    }
                }
                if let Some(at) = found
                    && m.name != "contains"
                {
                    self.heap.remove_deque(v, at)?;
                }
                Some(I(found.is_some() as i32))
            }
            _ => return Ok(None),
        };
        Ok(Some(result))
    }
}
