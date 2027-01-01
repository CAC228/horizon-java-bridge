//! Sequential, single-use pipelines over session-local collection sources.
//! Stage callbacks are evaluated element by element at a terminal operation.
//! The stage count is capped independently of ordinary dispatch depth.
use super::{optional::*, *};
use crate::heap::{ComparatorKey, Pipeline, StreamOp};

pub(super) const STREAM: &str = "java/util/stream/Stream";
pub(super) const INT_STREAM: &str = "java/util/stream/IntStream";
pub(super) const INT_OPTION: &str = "java/util/OptionalInt";
const TO_INT: Member<'static> = Member {
    owner: "java/util/function/ToIntFunction",
    name: "applyAsInt",
    desc: "(Ljava/lang/Object;)I",
};
#[derive(Clone, Copy)]
enum Fold {
    Min,
    Max,
    Sum,
    Count,
}
const TOKEN: &str = "()Ljava/util/stream/Stream;";
const ARRAY: &str = "([Ljava/lang/Object;)Ljava/util/stream/Stream;";
const COMPARE: Member<'static> = Member {
    owner: "java/util/Comparator",
    name: "compare",
    desc: "(Ljava/lang/Object;Ljava/lang/Object;)I",
};
const MAKE_ARRAY: Member<'static> = Member {
    owner: "java/util/function/IntFunction",
    name: "apply",
    desc: "(I)Ljava/lang/Object;",
};

enum Terminal {
    Collect,
    MutableList,
    Sorted(Value),
    Array(Option<Value>),
    First,
    Match(Value, bool, bool), // callback, stop on true, default result
    Each(Value),
    Count,
    Extreme(Value, bool), // comparator, max
    Integers(Value, Fold),
}
impl Session<'_> {
    pub(super) fn new_pipeline(&mut self, source: Value) -> Res<Value> {
        self.heap.pipeline(Pipeline {
            source,
            stages: vec![],
        })
    }
    fn take_pipeline(&mut self, v: Value) -> Res<Pipeline> {
        match self.heap.consume(v)? {
            Some(data) => Ok(data),
            None => self.raise(STATE),
        }
    }
    pub(super) fn stream_call(
        &mut self,
        host: &mut dyn Host,
        m: Member<'_>,
        recv: Option<Value>,
        args: &[Value],
    ) -> Res<Option<Option<Value>>> {
        if recv.is_none()
            && m.owner == "java/util/stream/Collectors"
            && m.name == "toList"
            && m.desc == "()Ljava/util/stream/Collector;"
            && args.is_empty()
        {
            return Ok(Some(Some(
                self.heap.allocate("java/util/stream/Collector", true)?,
            )));
        }
        let Some(v) = recv else {
            let source = match (m.owner, m.name, m.desc, args) {
                (STREAM, "of", ARRAY, [a]) | ("java/util/Arrays", "stream", ARRAY, [a]) => {
                    if *a == Null {
                        return self.raise(NPE);
                    }
                    self.heap.array_view(*a)?
                }
                (
                    STREAM,
                    "of" | "ofNullable",
                    "(Ljava/lang/Object;)Ljava/util/stream/Stream;",
                    [x],
                ) => {
                    let items = if m.name == "ofNullable" && *x == Null {
                        vec![]
                    } else {
                        vec![*x]
                    };
                    self.heap.make_list(items, false, true)?
                }
                (STREAM, "empty", TOKEN, []) => self.heap.make_list(vec![], false, true)?,
                _ => return Ok(None),
            };
            return Ok(Some(Some(self.new_pipeline(source)?)));
        };
        if m.name == "stream"
            && m.desc == TOKEN
            && matches!(
                m.owner,
                LIST | SET
                    | COLLECTION
                    | ARRAYLIST
                    | COW_LIST
                    | OBJECT_LIST
                    | HASHSET
                    | LINKEDSET
                    | KEY_SET
                    | deque::ARRAY_DEQUE
                    | deque::DEQUE
                    | deque::QUEUE
            )
            && self.heap.iteration_version(v).is_ok()
        {
            return Ok(Some(Some(self.new_pipeline(v)?)));
        }
        if m.owner != STREAM {
            return Ok(None);
        }
        if let (
            "mapToInt",
            "(Ljava/util/function/ToIntFunction;)Ljava/util/stream/IntStream;",
            [f],
        ) = (m.name, m.desc, args)
        {
            if *f == Null {
                return self.raise(NPE);
            }
            let pipe = self.take_pipeline(v)?;
            return Ok(Some(Some(self.heap.int_pipeline(pipe, *f)?)));
        }
        let stage = match (m.name, m.desc, args) {
            ("sorted", "(Ljava/util/Comparator;)Ljava/util/stream/Stream;", [f]) => {
                Some(StreamOp::Sorted(*f))
            }
            ("map", "(Ljava/util/function/Function;)Ljava/util/stream/Stream;", [f]) => {
                Some(StreamOp::Map(*f))
            }
            ("filter", "(Ljava/util/function/Predicate;)Ljava/util/stream/Stream;", [f]) => {
                Some(StreamOp::Filter(*f))
            }
            ("peek", "(Ljava/util/function/Consumer;)Ljava/util/stream/Stream;", [f]) => {
                Some(StreamOp::Peek(*f))
            }
            ("limit", "(J)Ljava/util/stream/Stream;", [J(n)]) => Some(StreamOp::Limit(*n)),
            ("skip", "(J)Ljava/util/stream/Stream;", [J(n)]) => Some(StreamOp::Skip(*n)),
            _ => None,
        };
        if let Some(stage) = stage {
            if args[0] == Null {
                return self.raise(NPE);
            }
            if matches!(args[0],J(n) if n<0) {
                return self.raise("java/lang/IllegalArgumentException");
            }
            if matches!(stage, StreamOp::Skip(0)) {
                return Ok(Some(Some(v)));
            }
            let mut pipe = self.take_pipeline(v)?;
            pipe.stages.push(stage);
            return Ok(Some(Some(self.heap.pipeline(pipe)?)));
        }
        let terminal = match (m.name, m.desc, args) {
            ("toList", "()Ljava/util/List;", []) => Terminal::Collect,
            ("collect", "(Ljava/util/stream/Collector;)Ljava/lang/Object;", [collector])
                if *collector != Null
                    && self.heap.own(*collector)?
                    && self.heap.class_of(*collector)? == "java/util/stream/Collector" =>
            {
                Terminal::MutableList
            }
            ("toArray", "()[Ljava/lang/Object;", []) => Terminal::Array(None),
            ("toArray", "(Ljava/util/function/IntFunction;)[Ljava/lang/Object;", [f]) => {
                Terminal::Array(Some(*f))
            }
            ("findFirst" | "findAny", "()Ljava/util/Optional;", []) => Terminal::First,
            ("min" | "max", "(Ljava/util/Comparator;)Ljava/util/Optional;", [f]) => {
                Terminal::Extreme(*f, m.name == "max")
            }
            ("anyMatch" | "allMatch" | "noneMatch", "(Ljava/util/function/Predicate;)Z", [f]) => {
                Terminal::Match(*f, m.name != "allMatch", m.name != "anyMatch")
            }
            ("forEach" | "forEachOrdered", "(Ljava/util/function/Consumer;)V", [f]) => {
                Terminal::Each(*f)
            }
            ("count", "()J", []) => Terminal::Count,
            _ => return Ok(None),
        };
        if args.first() == Some(&Null) {
            return self.raise(NPE);
        }
        let pipe = self.take_pipeline(v)?;
        self.traverse(host, pipe, terminal).map(Some)
    }
    fn traverse(
        &mut self,
        host: &mut dyn Host,
        mut pipe: Pipeline,
        terminal: Terminal,
    ) -> Res<Option<Value>> {
        let source = pipe.source;
        let mut size = self.collection_len(source)?;
        // A sized pipeline can answer count without running map or peek,
        // as in modern Java's counting terminal.
        if matches!(
            terminal,
            Terminal::Count | Terminal::Integers(_, Fold::Count)
        ) && !pipe
            .stages
            .iter()
            .any(|op| matches!(op, StreamOp::Filter(_)))
        {
            for stage in pipe.stages {
                match stage {
                    StreamOp::Limit(n) => size = size.min(n as usize),
                    StreamOp::Skip(n) => size = size.saturating_sub(n as usize),
                    _ => {}
                }
            }
            return Ok(Some(J(size as i64)));
        }
        // A sorted stage is a barrier: consume and order only its prefix,
        // then process the remaining stages in encounter order. Avoid
        // recursion even for many consecutive barriers.
        while let Some(index) = pipe
            .stages
            .iter()
            .position(|op| matches!(op, StreamOp::Sorted(_)))
        {
            let tail = pipe.stages.split_off(index + 1);
            let Some(StreamOp::Sorted(comparator)) = pipe.stages.pop() else {
                return Err("missing stream comparator".into());
            };
            let result = self
                .segment(host, pipe, Terminal::Sorted(comparator))?
                .ok_or("missing sorted prefix")?;
            pipe = Pipeline {
                source: result,
                stages: tail,
            };
        }
        self.segment(host, pipe, terminal)
    }
    fn segment(
        &mut self,
        host: &mut dyn Host,
        mut pipe: Pipeline,
        terminal: Terminal,
    ) -> Res<Option<Value>> {
        let source = pipe.source;
        let version = self.heap.iteration_version(source)?;
        self.charge(self.collection_len(source)?)?;
        let iter = self.heap.iterator(source)?;
        let mut items = Vec::new();
        let mut count = 0_i64;
        let mut folded: Option<i32> = None;
        let mut best = None;
        let mut early = None;
        'more: loop {
            if self.heap.iteration_version(source)? != version {
                return Err("stream source changed by callback".into());
            }
            if pipe
                .stages
                .iter()
                .any(|op| matches!(op, StreamOp::Limit(0)))
            {
                break;
            }
            let Some(mut item) = self.heap.advance(iter, true)? else {
                break;
            };
            self.charge(pipe.stages.len().saturating_mul(16))?;
            for stage in &mut pipe.stages {
                match stage {
                    StreamOp::Filter(f) => {
                        if self.callback(host, PREDICATE, *f, &[item])? != I(1) {
                            continue 'more;
                        }
                    }
                    StreamOp::Map(f) => item = self.callback(host, FUNCTION, *f, &[item])?,
                    StreamOp::Peek(f) => self.action(host, CONSUMER, *f, &[item])?,
                    StreamOp::Skip(n) if *n > 0 => {
                        *n -= 1;
                        continue 'more;
                    }
                    StreamOp::Skip(_) => {}
                    StreamOp::Limit(n) => *n -= 1,
                    StreamOp::Sorted(_) => return Err("unexpected stream barrier".into()),
                }
            }
            match terminal {
                Terminal::Collect
                | Terminal::MutableList
                | Terminal::Array(_)
                | Terminal::Sorted(_) => items.push(item),
                Terminal::Count => count += 1,
                Terminal::Integers(f, op) => {
                    let x = self.callback(host, TO_INT, f, &[item])?.int()?;
                    count += 1;
                    folded = Some(match op {
                        Fold::Min => folded.unwrap_or(x).min(x),
                        Fold::Max => folded.unwrap_or(x).max(x),
                        Fold::Sum => folded.unwrap_or(0).wrapping_add(x),
                        Fold::Count => 0,
                    });
                }
                Terminal::Each(f) => self.action(host, CONSUMER, f, &[item])?,
                Terminal::First => {
                    best = Some(item);
                    break;
                }
                Terminal::Extreme(f, max) => {
                    if let Some(current) = best {
                        let cmp = self.callback(host, COMPARE, f, &[current, item])?.int()?;
                        if (max && cmp < 0) || (!max && cmp > 0) {
                            best = Some(item);
                        }
                    } else {
                        best = Some(item);
                    }
                }
                Terminal::Match(f, stop, default) => {
                    if (self.callback(host, PREDICATE, f, &[item])? == I(1)) == stop {
                        early = Some(!default);
                        break;
                    }
                }
            }
        }
        if self.heap.iteration_version(source)? != version {
            return Err("stream source changed by callback".into());
        }
        Ok(Some(match terminal {
            Terminal::Count => J(count),
            Terminal::Integers(_, op) => match op {
                Fold::Count => J(count),
                Fold::Sum => I(folded.unwrap_or(0)),
                Fold::Min | Fold::Max => self.heap.int_option(folded)?,
            },
            Terminal::Collect => self.heap.make_list(items, false, true)?,
            Terminal::MutableList => self.heap.make_list(items, true, true)?,
            Terminal::Sorted(comparator) => {
                self.stable_sort(host, &mut items, comparator)?;
                if self.heap.iteration_version(source)? != version {
                    return Err("sort callback changed source".into());
                }
                self.heap.make_list(items, false, true)?
            }
            Terminal::Array(None) => self.heap.array("[Ljava/lang/Object;", &items)?,
            Terminal::Array(Some(f)) => {
                let array = self.callback(host, MAKE_ARRAY, f, &[I(items.len() as i32)])?;
                let name = self.class_of(array)?.to_owned();
                let ty = Ty::parse(name.strip_prefix('[').ok_or("array generator result")?)?;
                if !matches!(ty, Ty::R(_)) || self.heap.elements(array)?.len() != items.len() {
                    return Err("stream array generator length or type".into());
                }
                for (i, &item) in items.iter().enumerate() {
                    self.check(host, item, ty)?;
                    self.heap.write_array(array, i, item)?;
                }
                array
            }
            Terminal::Each(_) => return Ok(None),
            Terminal::First | Terminal::Extreme(_, _) => {
                if best == Some(Null) {
                    return self.raise(NPE);
                }
                self.heap.optional(best.unwrap_or(Null))?
            }
            Terminal::Match(_, _, default) => I(early.unwrap_or(default) as i32),
        }))
    }
}

impl Session<'_> {
    pub(super) fn comparator_call(
        &mut self,
        host: &mut dyn Host,
        m: Member<'_>,
        recv: Option<Value>,
        args: &[Value],
    ) -> Res<Option<Option<Value>>> {
        let out = match (m.name, m.desc, recv, args) {
            (
                "comparingInt",
                "(Ljava/util/function/ToIntFunction;)Ljava/util/Comparator;",
                None,
                [f],
            ) => {
                if *f == Null {
                    return self.raise(NPE);
                }
                self.heap.comparator(vec![ComparatorKey::Int(*f)])?
            }
            (
                "comparingLong",
                "(Ljava/util/function/ToLongFunction;)Ljava/util/Comparator;",
                None,
                [f],
            ) => {
                if *f == Null {
                    return self.raise(NPE);
                }
                self.heap.comparator(vec![ComparatorKey::Long(*f)])?
            }
            (
                "comparingDouble",
                "(Ljava/util/function/ToDoubleFunction;)Ljava/util/Comparator;",
                None,
                [f],
            ) => {
                if *f == Null {
                    return self.raise(NPE);
                }
                self.heap.comparator(vec![ComparatorKey::Double(*f)])?
            }
            (
                "thenComparingInt",
                "(Ljava/util/function/ToIntFunction;)Ljava/util/Comparator;",
                Some(v),
                [f],
            )
            | (
                "thenComparingLong",
                "(Ljava/util/function/ToLongFunction;)Ljava/util/Comparator;",
                Some(v),
                [f],
            )
            | (
                "thenComparingDouble",
                "(Ljava/util/function/ToDoubleFunction;)Ljava/util/Comparator;",
                Some(v),
                [f],
            ) => {
                let Some(keys) = self.heap.comparator_keys(v) else {
                    return Ok(None);
                };
                if *f == Null {
                    return self.raise(NPE);
                }
                let mut keys = keys.to_vec();
                keys.push(match m.name {
                    "thenComparingInt" => ComparatorKey::Int(*f),
                    "thenComparingLong" => ComparatorKey::Long(*f),
                    _ => ComparatorKey::Double(*f),
                });
                self.heap.comparator(keys)?
            }
            ("compare", "(Ljava/lang/Object;Ljava/lang/Object;)I", Some(v), [a, b]) => {
                let Some(keys) = self.heap.comparator_keys(v) else {
                    return Ok(None);
                };
                let mut result = I(0);
                // Callback dispatch may mutate the heap. Drop the borrow before the loop.
                let snapshot = keys.to_vec();
                for key in snapshot {
                    let (apply, f) = match key {
                        ComparatorKey::Int(f) => (TO_INT, f),
                        ComparatorKey::Long(f) => (
                            Member {
                                owner: "java/util/function/ToLongFunction",
                                name: "applyAsLong",
                                desc: "(Ljava/lang/Object;)J",
                            },
                            f,
                        ),
                        ComparatorKey::Double(f) => (
                            Member {
                                owner: "java/util/function/ToDoubleFunction",
                                name: "applyAsDouble",
                                desc: "(Ljava/lang/Object;)D",
                            },
                            f,
                        ),
                    };
                    let x = self.callback(host, apply, f, &[*a])?;
                    let y = self.callback(host, apply, f, &[*b])?;
                    let cmp = match (x, y) {
                        (I(x), I(y)) => x.cmp(&y),
                        (J(x), J(y)) => x.cmp(&y),
                        (D(x), D(y)) => {
                            if x.is_nan() || y.is_nan() {
                                x.is_nan().cmp(&y.is_nan())
                            } else {
                                x.total_cmp(&y)
                            }
                        }
                        _ => return Err("numeric comparator result mismatch".into()),
                    };
                    if !cmp.is_eq() {
                        result = I(if cmp.is_gt() { 1 } else { -1 });
                        break;
                    }
                }
                result
            }
            _ => return Ok(None),
        };
        Ok(Some(Some(out)))
    }
}

impl Session<'_> {
    pub(super) fn int_stream_call(
        &mut self,
        host: &mut dyn Host,
        m: Member<'_>,
        recv: Option<Value>,
        args: &[Value],
    ) -> Res<Option<Option<Value>>> {
        if m.owner == INT_OPTION {
            let out = if let Some(v) = recv {
                let item = self.heap.int_value(v)?;
                match (m.name, m.desc, args) {
                    ("isPresent", "()Z", []) => I(item.is_some() as i32),
                    ("isEmpty", "()Z", []) => I(item.is_none() as i32),
                    ("orElse", "(I)I", [I(n)]) => I(item.unwrap_or(*n)),
                    ("getAsInt" | "orElseThrow", "()I", []) => {
                        if let Some(x) = item {
                            I(x)
                        } else {
                            return self.raise(ABSENT);
                        }
                    }
                    _ => return Ok(None),
                }
            } else {
                match (m.name, m.desc, args) {
                    ("empty", "()Ljava/util/OptionalInt;", []) => self.heap.int_option(None)?,
                    ("of", "(I)Ljava/util/OptionalInt;", [I(n)]) => {
                        self.heap.int_option(Some(*n))?
                    }
                    _ => return Ok(None),
                }
            };
            return Ok(Some(Some(out)));
        }
        let Some(v) = recv else { return Ok(None) };
        let op = match (m.name, m.desc, args) {
            ("min", "()Ljava/util/OptionalInt;", []) => Fold::Min,
            ("max", "()Ljava/util/OptionalInt;", []) => Fold::Max,
            ("sum", "()I", []) => Fold::Sum,
            ("count", "()J", []) => Fold::Count,
            _ => return Ok(None),
        };
        let Some((pipe, f)) = self.heap.consume_int(v)? else {
            return self.raise(STATE);
        };
        self.traverse(host, pipe, Terminal::Integers(f, op))
            .map(Some)
    }
}

// Sorting a guest Comparator cannot use Rust's slice::sort_by: callback
// failures must abort immediately and a bad comparator must not panic.
// This stable bottom-up merge has bounded scratch and a fixed loop bound.
impl Session<'_> {
    fn stable_sort(
        &mut self,
        host: &mut dyn Host,
        items: &mut Vec<Value>,
        comparator: Value,
    ) -> Res<()> {
        let n = items.len();
        if n < 2 {
            return Ok(());
        }
        let mut scratch = vec![Null; n];
        let mut span = 1usize;
        while span < n {
            self.charge(n)?;
            for first in (0..n).step_by(span * 2) {
                let mid = (first + span).min(n);
                let end = (mid + span).min(n);
                let (mut left, mut right) = (first, mid);
                for slot in &mut scratch[first..end] {
                    let take_left = right == end
                        || (left < mid
                            && self
                                .callback(host, COMPARE, comparator, &[items[left], items[right]])?
                                .int()?
                                <= 0);
                    if take_left {
                        *slot = items[left];
                        left += 1;
                    } else {
                        *slot = items[right];
                        right += 1;
                    }
                }
            }
            std::mem::swap(items, &mut scratch);
            span *= 2;
        }
        Ok(())
    }
}
