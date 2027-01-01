//! Both the List and Deque interfaces operate on the very same backing list.
//! This differs from ArrayDeque: null is an admissible LinkedList element.
use super::{optional::*, *};
impl Session<'_> {
    pub(super) fn linked_call(
        &mut self,
        m: Member<'_>,
        v: Value,
        args: &[Value],
    ) -> Res<Option<Option<Value>>> {
        let n = self.heap.list(v)?.len();
        let result = match (m.name, m.desc, args) {
            ("<init>", "()V", []) if m.owner == LINKED_LIST => None,
            ("<init>", "(Ljava/util/Collection;)V", [source]) if m.owner == LINKED_LIST => {
                if *source == Null {
                    return self.raise(NPE);
                }
                let items = self.collect_values(*source)?;
                for (i, x) in items.into_iter().enumerate() {
                    self.heap.list_add(v, i, x)?;
                }
                None
            }
            ("addFirst" | "addLast" | "push", "(Ljava/lang/Object;)V", [x])
            | ("offer" | "offerFirst" | "offerLast", "(Ljava/lang/Object;)Z", [x]) => {
                let front = matches!(m.name, "offerFirst" | "push" | "addFirst");
                if front {
                    self.charge(n)?;
                }
                self.heap.list_add(v, if front { 0 } else { n }, *x)?;
                m.desc.ends_with('Z').then_some(I(1))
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
                        Some(self.heap.list(v)?[at])
                    } else {
                        self.charge(n - at)?;
                        Some(self.heap.list_remove(v, at)?)
                    }
                }
            }
            ("removeFirstOccurrence" | "removeLastOccurrence", "(Ljava/lang/Object;)Z", [x]) => {
                self.charge(n)?;
                let mut found = false;
                for i in 0..n {
                    let at = if m.name == "removeLastOccurrence" {
                        n - 1 - i
                    } else {
                        i
                    };
                    if equal(&self.heap, *x, self.heap.list(v)?[at])? {
                        self.heap.list_remove(v, at)?;
                        found = true;
                        break;
                    }
                }
                Some(I(i32::from(found)))
            }
            _ => return Ok(None),
        };
        Ok(Some(result))
    }
}
