//! Common collection operations, preserving backed views and argument order.
use super::{optional::*, *};

impl Session<'_> {
    pub(super) fn collection_len(&self, v: Value) -> Res<usize> {
        if let Ok(items) = self.heap.list(v) {
            return Ok(items.len());
        }
        if let Some(items) = self.heap.deque_items(v) {
            return Ok(items.len());
        }
        let backing = self.heap.view_source(v).map(|p| p.0).unwrap_or(v);
        Ok(self.heap.rows(backing)?.len())
    }
    pub(super) fn collect_values(&mut self, source: Value) -> Res<Vec<Value>> {
        let n = self.collection_len(source)?;
        self.charge(n)?;
        if let Ok(items) = self.heap.list(source) {
            return Ok(items.to_vec());
        }
        let iterator = self.heap.iterator(source)?;
        let mut out = Vec::with_capacity(n);
        while let Some(item) = self.heap.advance(iterator, true)? {
            out.push(item);
        }
        Ok(out)
    }
    pub(super) fn collection_ext(
        &mut self,
        host: &mut dyn Host,
        m: Member<'_>,
        recv: Option<Value>,
        args: &[Value],
    ) -> Res<Option<Option<Value>>> {
        let Some(v) = recv else {
            let out = match (m.owner, m.name, m.desc, args) {
                (
                    MAP,
                    "entry",
                    "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/util/Map$Entry;",
                    [k, x],
                ) => {
                    if *k == Null || *x == Null {
                        return self.raise(NPE);
                    }
                    let map = self.heap.make_map(MAP, true, true)?;
                    self.heap.map_edit(map, 0, Some((*k, *x)))?;
                    self.heap.freeze_map(map)?;
                    let view = self.heap.view(map, 0)?;
                    let iter = self.heap.iterator(view)?;
                    self.heap.advance(iter, true)?.ok_or("missing map entry")?
                }
                ("java/util/Arrays", "asList", "([Ljava/lang/Object;)Ljava/util/List;", [a]) => {
                    if *a == Null {
                        return self.raise(NPE);
                    }
                    self.heap.array_view(*a)?
                }
                (
                    "java/util/Collections",
                    "unmodifiableCollection",
                    "(Ljava/util/Collection;)Ljava/util/Collection;",
                    [v],
                ) => {
                    if *v == Null {
                        return self.raise(NPE);
                    }
                    // Keep the map view live while denying modifications.
                    let Some((owner, kind)) = self.heap.view_source(*v) else {
                        return Ok(None);
                    };
                    if kind != 1 {
                        return Ok(None);
                    }
                    self.heap.view(owner, 4)?
                }
                (LIST, "copyOf", "(Ljava/util/Collection;)Ljava/util/List;", [source]) => {
                    if *source == Null {
                        return self.raise(NPE);
                    }
                    if self.heap.id(*source).is_ok() {
                        return Ok(None);
                    }
                    let items = self.collect_values(*source)?;
                    if items.contains(&Null) {
                        return self.raise(NPE);
                    }
                    self.heap.make_list(items, false, true)?
                }
                (
                    "java/util/Collections",
                    "singleton",
                    "(Ljava/lang/Object;)Ljava/util/Set;",
                    [x],
                ) => {
                    let set = self.heap.make_map(SET, true, true)?;
                    self.heap.map_edit(set, 0, Some((*x, *x)))?;
                    self.heap.freeze_map(set)?;
                    set
                }
                _ => return Ok(None),
            };
            return Ok(Some(Some(out)));
        };
        if !matches!(
            m.owner,
            LIST | SET
                | COLLECTION
                | ITERABLE
                | ARRAYLIST
                | OBJECT_LIST
                | COW_LIST
                | LINKED_LIST
                | HASHSET
                | LINKEDSET
                | KEY_SET
        ) {
            return Ok(None);
        }
        if self.heap.view_source(v).is_some_and(|(_, mode)| mode == 4)
            && matches!(
                m.name,
                "removeIf" | "remove" | "clear" | "removeAll" | "retainAll" | "add" | "addAll"
            )
        {
            return self.raise("java/lang/UnsupportedOperationException");
        }
        let list = self.heap.list(v).is_ok();
        let view = self.heap.view_source(v).is_some();
        let set = matches!(self.class_of(v)?, SET | HASHSET | LINKEDSET | KEY_SET)
            && self.heap.rows(v).is_ok();
        if !(list || set || view) {
            return Ok(None);
        }
        let out = match (m.name, m.desc, args) {
            ("containsAll", "(Ljava/util/Collection;)Z", [x]) => {
                if *x == Null {
                    return self.raise(NPE);
                }
                let contains = Member {
                    owner: COLLECTION,
                    name: "contains",
                    desc: "(Ljava/lang/Object;)Z",
                };
                let mut all = true;
                for item in self.collect_values(*x)? {
                    if self.callback(host, contains, v, &[item])? != I(1) {
                        all = false;
                        break;
                    }
                }
                Some(I(all as i32))
            }
            ("retainAll" | "removeAll", "(Ljava/util/Collection;)Z", [x]) => {
                if *x == Null {
                    return self.raise(NPE);
                }
                let keep = m.name == "retainAll";
                let iter = self.heap.iterator(v)?;
                let mut changed = false;
                let contains = Member {
                    owner: COLLECTION,
                    name: "contains",
                    desc: "(Ljava/lang/Object;)Z",
                };
                while let Some(item) = self.heap.advance(iter, true)? {
                    let present = self.callback(host, contains, *x, &[item])? == I(1);
                    if present != keep {
                        let moved = self
                            .heap
                            .iterator_remove(iter)?
                            .ok_or("lost iterator position")?;
                        self.charge(moved)?;
                        changed = true;
                    }
                }
                Some(I(changed as i32))
            }
            ("toArray", "()[Ljava/lang/Object;", []) => {
                let items = self.collect_values(v)?;
                Some(self.heap.array("[Ljava/lang/Object;", &items)?)
            }
            ("addAll", "(Ljava/util/Collection;)Z", [x])
            | ("<init>", "(Ljava/util/Collection;)V", [x])
                if !view =>
            {
                if *x == Null {
                    return self.raise(NPE);
                }
                if self.heap.id(*x).is_ok() {
                    return Ok(None);
                }
                let items = self.collect_values(*x)?;
                let mut changed = false;
                if list {
                    let n = self.heap.list(v)?.len();
                    for (i, item) in items.into_iter().enumerate() {
                        self.heap.list_add(v, n + i, item)?;
                        changed = true;
                    }
                } else {
                    self.heap.map_version(v, true)?;
                    for item in items {
                        let (pos, old) = self.map_position(v, item)?;
                        if old.is_none() {
                            self.heap.map_edit(v, pos, Some((item, item)))?;
                            changed = true;
                        }
                    }
                }
                if m.name == "<init>" {
                    None
                } else {
                    Some(I(changed as i32))
                }
            }
            ("indexOf" | "lastIndexOf", "(Ljava/lang/Object;)I", [x]) if list => {
                let n = self.collection_len(v)?;
                self.charge(n)?;
                let mut result = -1;
                for (i, &item) in self.heap.list(v)?.iter().enumerate() {
                    if equal(&self.heap, *x, item)? {
                        result = i as i32;
                        if m.name == "indexOf" {
                            break;
                        }
                    }
                }
                Some(I(result))
            }
            ("forEach", "(Ljava/util/function/Consumer;)V", [f])
            | ("removeIf", "(Ljava/util/function/Predicate;)Z", [f])
                if !list =>
            {
                if *f == Null {
                    return self.raise(NPE);
                }
                let remove = m.name == "removeIf";
                let iter = self.heap.iterator(v)?;
                let mut changed = false;
                while let Some(item) = self.heap.advance(iter, true)? {
                    if !remove {
                        self.action(host, CONSUMER, *f, &[item])?;
                    } else if self.callback(host, PREDICATE, *f, &[item])? == I(1) {
                        let cost = self
                            .heap
                            .iterator_remove(iter)?
                            .ok_or("iterator removal state")?;
                        self.charge(cost)?;
                        changed = true;
                    }
                }
                if remove {
                    Some(I(changed as i32))
                } else {
                    None
                }
            }
            _ => return Ok(None),
        };
        Ok(Some(out))
    }
}
