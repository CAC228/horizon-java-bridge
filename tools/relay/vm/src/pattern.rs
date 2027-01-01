//! Small, bounded regular-expression evaluator. Parsing and lowering reject
//! unsupported constructs. Matching never recurses on guest input.
use crate::{Res, Value};

pub(crate) const PATTERN: &str = "java/util/regex/Pattern";
pub(crate) const MATCHER: &str = "java/util/regex/Matcher";
const GROUPS: usize = 8;
const INVALID: u16 = u16::MAX;
const MAX_PENDING: usize = 4096;
const MAX_PROGRAM: usize = 512;

#[derive(Clone)]
struct Ranges {
    values: Vec<(char, char)>,
    inverted: bool,
}
impl Ranges {
    fn literal(c: char) -> Self {
        Self {
            values: vec![(c, c)],
            inverted: false,
        }
    }
    fn named(name: &str, inverted: bool) -> Res<Self> {
        let values = match name {
            "d" | "Digit" => vec![('0', '9')],
            "w" => vec![('a', 'z'), ('A', 'Z'), ('0', '9'), ('_', '_')],
            "s" | "Space" => vec![('\t', '\r'), (' ', ' ')],
            "Alnum" => vec![('a', 'z'), ('A', 'Z'), ('0', '9')],
            "ASCII" => vec![('\0', '\x7f')],
            "Alpha" => vec![('a', 'z'), ('A', 'Z')],
            "Lower" => vec![('a', 'z')],
            "Upper" => vec![('A', 'Z')],
            "XDigit" => vec![('a', 'f'), ('A', 'F'), ('0', '9')],
            "Cntrl" => vec![('\0', '\x1f'), ('\x7f', '\x7f')],
            "InCombiningDiacriticalMarks" => vec![('\u{300}', '\u{36f}')],
            _ => return Err("unsupported regex class".into()),
        };
        Ok(Self { values, inverted })
    }
    fn matches(&self, c: char, case: bool) -> bool {
        let in_set = |x: char| self.values.iter().any(|&(a, b)| a <= x && x <= b);
        self.inverted
            ^ (in_set(c)
                || case
                    && c.is_ascii_alphabetic()
                    && (in_set(c.to_ascii_uppercase()) || in_set(c.to_ascii_lowercase())))
    }
    fn single(&self) -> Res<char> {
        match self.values.as_slice() {
            [(a, b)] if !self.inverted && a == b => Ok(*a),
            _ => Err("multiple range endpoints".into()),
        }
    }
}

#[derive(Clone, Copy)]
enum Guard {
    Start,
    End,
    Final,
    Word(bool),
}
enum Node {
    Choice(Vec<Vec<Piece>>),
    Capture(usize, Box<Node>),
    Test(Ranges),
    Assert(Guard),
}
struct Piece {
    atom: Node,
    min: usize,
    max: Option<usize>,
}
struct Reader<'a> {
    input: &'a str,
    groups: usize,
}
impl Reader<'_> {
    fn take(&mut self, c: char) -> bool {
        if let Some(after) = self.input.strip_prefix(c) {
            self.input = after;
            true
        } else {
            false
        }
    }
    fn consume(&mut self) -> Res<char> {
        let c = self.input.chars().next().ok_or("truncated regex")?;
        self.input = &self.input[c.len_utf8()..];
        Ok(c)
    }
    fn uint(&mut self) -> Res<usize> {
        let mut n = 0usize;
        let mut digits = 0;
        while let Some(c) = self.input.chars().next()
            && c.is_ascii_digit()
        {
            n = n * 10 + (self.consume()? as usize - '0' as usize);
            digits += 1;
            if n > 64 {
                return Err("regex repetition limit".into());
            }
        }
        if digits == 0 {
            return Err("expected repetition count".into());
        }
        Ok(n)
    }
    fn escape(&mut self) -> Res<Ranges> {
        let c = self.consume()?;
        Ok(match c {
            't' => Ranges::literal('\t'),
            'r' => Ranges::literal('\r'),
            'n' => Ranges::literal('\n'),
            'f' => Ranges::literal('\u{c}'),
            'a' => Ranges::literal('\x07'),
            'e' => Ranges::literal('\x1b'),
            's' | 'w' | 'd' | 'S' | 'W' | 'D' => {
                Ranges::named(&c.to_ascii_lowercase().to_string(), c.is_ascii_uppercase())?
            }
            'p' | 'P' if self.take('{') => {
                let (name, after) = self
                    .input
                    .split_once('}')
                    .ok_or("unclosed regex property")?;
                self.input = after;
                Ranges::named(name, c == 'P')?
            }
            c if !c.is_ascii_alphanumeric() => Ranges::literal(c),
            _ => return Err("unsupported regex escape".into()),
        })
    }
    fn item(&mut self) -> Res<Ranges> {
        match self.consume()? {
            '\\' => self.escape(),
            '[' | ']' => Err("unsupported nested regex class".into()),
            '&' if self.input.starts_with('&') => Err("unsupported class intersection".into()),
            c => Ok(Ranges::literal(c)),
        }
    }
    fn class(&mut self) -> Res<Ranges> {
        let inverted = self.take('^');
        let mut values = Vec::new();
        // A right bracket in the very first slot (including after ^)
        // denotes itself. The next one must still close the class.
        while values.is_empty() || !self.take(']') {
            let start = if values.is_empty() && self.take(']') {
                Ranges::literal(']')
            } else {
                self.item()?
            };
            if self.input.starts_with('-') && !self.input.starts_with("-]") {
                self.consume()?;
                let lo = start.single()?;
                let hi = self.item()?.single()?;
                if lo > hi {
                    return Err("inverted regex range".into());
                }
                values.push((lo, hi));
            } else {
                if start.inverted {
                    return Err("nested inverted regex class".into());
                }
                values.extend(start.values);
            }
            if values.len() > 32 {
                return Err("regex class range limit".into());
            }
        }
        if values.is_empty() {
            return Err("empty regex class".into());
        }
        Ok(Ranges { values, inverted })
    }
    fn atom(&mut self, depth: usize) -> Res<Node> {
        match self.consume()? {
            '(' => {
                let number = if self.take('?') {
                    if !self.take(':') {
                        return Err("unsupported regex group type".into());
                    }
                    None
                } else {
                    self.groups += 1;
                    if self.groups > GROUPS {
                        return Err("regex group limit".into());
                    }
                    Some(self.groups)
                };
                let group = self.expr(depth + 1)?;
                if !self.take(')') {
                    return Err("unclosed regex group".into());
                }
                Ok(if let Some(k) = number {
                    Node::Capture(k, Box::new(group))
                } else {
                    group
                })
            }
            '[' => Ok(Node::Test(self.class()?)),
            '.' => Ok(Node::Test(Ranges {
                inverted: true,
                values: vec![
                    ('\r', '\r'),
                    ('\n', '\n'),
                    ('\u{85}', '\u{85}'),
                    ('\u{2028}', '\u{2029}'),
                ],
            })),
            '^' => Ok(Node::Assert(Guard::Start)),
            '$' => Ok(Node::Assert(Guard::End)),
            '\\' => match self.input.chars().next() {
                Some(c @ ('A' | 'Z' | 'z' | 'b' | 'B')) => {
                    self.consume()?;
                    Ok(Node::Assert(match c {
                        'A' => Guard::Start,
                        'Z' => Guard::End,
                        'z' => Guard::Final,
                        _ => Guard::Word(c == 'b'),
                    }))
                }
                _ => Ok(Node::Test(self.escape()?)),
            },
            '?' | '*' | '+' | '{' | '}' | ')' | '|' => Err("misplaced regex token".into()),
            c => Ok(Node::Test(Ranges::literal(c))),
        }
    }
    fn expr(&mut self, depth: usize) -> Res<Node> {
        if depth > 8 {
            return Err("regex nesting limit".into());
        }
        let mut options = Vec::new();
        loop {
            let mut pieces = Vec::new();
            while !self.input.is_empty() && !self.input.starts_with([')', '|']) {
                let atom = self.atom(depth)?;
                let (min, max) = if self.take('*') {
                    (0, None)
                } else if self.take('+') {
                    (1, None)
                } else if self.take('?') {
                    (0, Some(1))
                } else if self.take('{') {
                    let min = self.uint()?;
                    let max = if self.take(',') {
                        if self.input.starts_with('}') {
                            None
                        } else {
                            Some(self.uint()?)
                        }
                    } else {
                        Some(min)
                    };
                    if !self.take('}') || max.is_some_and(|n| n < min) {
                        return Err("invalid regex bound".into());
                    }
                    (min, max)
                } else {
                    (1, Some(1))
                };
                if !matches!(atom, Node::Test(_))
                    && (max != Some(1) || min == 0 && matches!(atom, Node::Assert(_)))
                {
                    return Err("unsupported repeated regex group".into());
                }
                pieces.push(Piece { atom, min, max });
            }
            options.push(pieces);
            if !self.take('|') {
                break;
            }
        }
        Ok(Node::Choice(options))
    }
}

enum Op {
    Accept,
    Guard(Guard, usize),
    Enter(usize, usize),
    Leave(usize, usize),
    Read(Ranges, usize),
    Fork(usize, usize),
}
#[derive(Clone, Copy, Debug)]
pub(crate) struct Groups {
    spans: [(u16, u16); GROUPS + 1],
}
impl Groups {
    fn new(pos: usize) -> Self {
        let mut spans = [(INVALID, INVALID); GROUPS + 1];
        spans[0].0 = pos as u16;
        Self { spans }
    }
    pub(crate) fn at(&self, index: usize) -> Option<(usize, usize)> {
        let &(lo, hi) = self.spans.get(index)?;
        (lo != INVALID && hi != INVALID).then_some((lo as usize, hi as usize))
    }
}
#[derive(Clone, Copy)]
pub(crate) struct Matcher {
    pub(crate) pattern: Value,
    pub(crate) input: Value,
    pub(crate) last: Option<Groups>,
    pub(crate) next: Option<usize>,
}
impl Matcher {
    pub(crate) fn fresh(pattern: Value, input: Value) -> Self {
        Self {
            pattern,
            input,
            last: None,
            next: Some(0),
        }
    }
    pub(crate) fn advance(&mut self, text: &str, found: Option<Groups>) -> Res<()> {
        self.last = found;
        self.next = match found.and_then(|m| m.at(0)) {
            Some((lo, hi)) if lo < hi => Some(hi),
            Some((_, hi)) if hi < text.len() => {
                let c = text
                    .get(hi..)
                    .and_then(|s| s.chars().next())
                    .ok_or("regex boundary")?;
                if c.len_utf16() != 1 {
                    return Err("zero-width match splits surrogate".into());
                }
                Some(hi + c.len_utf8())
            }
            _ => None,
        };
        Ok(())
    }
}
pub(crate) struct Program {
    pub(crate) source: Value,
    pub(crate) count: usize,
    pub(crate) flags: i32,
    pub(crate) size: usize,
    ops: Vec<Op>,
    start: usize,
}
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Mode {
    Matches,
    LookingAt,
    Find,
}

fn check(g: Guard, text: &str, at: usize) -> bool {
    match g {
        Guard::Start => at == 0,
        Guard::Final => at == text.len(),
        Guard::End => match &text[at..] {
            "" | "\r" | "\r\n" | "\u{85}" | "\u{2028}" | "\u{2029}" => true,
            "\n" => !text[..at].ends_with('\r'),
            _ => false,
        },
        Guard::Word(positive) => {
            let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
            let left = text[..at].chars().next_back().is_some_and(word);
            let right = text[at..].chars().next().is_some_and(word);
            (left != right) == positive
        }
    }
}

impl Program {
    pub(crate) fn compile(source: Value, raw: &str, mut flags: i32) -> Res<Self> {
        if flags & !2 != 0 || raw.len() > 256 {
            return Err("regex flags or source limit".into());
        }
        let input = if let Some(stripped) = raw.strip_prefix("(?i)") {
            flags |= 2;
            stripped
        } else {
            raw
        };
        let mut reader = Reader { input, groups: 0 };
        let expr = reader.expr(0)?;
        if !reader.input.is_empty() {
            return Err("unexpected regex suffix".into());
        }
        let mut program = Self {
            source,
            flags,
            count: reader.groups,
            size: 1,
            ops: vec![Op::Accept],
            start: 0,
        };
        program.start = program.emit(&expr, 0)?;
        Ok(program)
    }
    fn add(&mut self, op: Op) -> Res<usize> {
        self.size += 1 + if let Op::Read(set, _) = &op {
            set.values.len()
        } else {
            0
        };
        if self.size > MAX_PROGRAM {
            return Err("regex program limit".into());
        }
        let pc = self.ops.len();
        self.ops.push(op);
        Ok(pc)
    }
    fn emit(&mut self, node: &Node, next: usize) -> Res<usize> {
        match node {
            Node::Test(set) => self.add(Op::Read(set.clone(), next)),
            Node::Assert(guard) => self.add(Op::Guard(*guard, next)),
            Node::Capture(group, expr) => {
                let end = self.add(Op::Leave(*group, next))?;
                let start = self.emit(expr, end)?;
                self.add(Op::Enter(*group, start))
            }
            Node::Choice(options) => {
                let mut tail = None;
                for pieces in options.iter().rev() {
                    let mut pc = next;
                    for piece in pieces.iter().rev() {
                        if let Some(max) = piece.max {
                            for _ in piece.min..max {
                                let accepted = self.emit(&piece.atom, pc)?;
                                pc = self.add(Op::Fork(accepted, pc))?;
                            }
                        } else {
                            let fork = self.add(Op::Accept)?;
                            let accepted = self.emit(&piece.atom, fork)?;
                            self.ops[fork] = Op::Fork(accepted, pc);
                            pc = fork;
                        }
                        for _ in 0..piece.min {
                            pc = self.emit(&piece.atom, pc)?
                        }
                    }
                    tail = Some(match tail {
                        Some(other) => self.add(Op::Fork(pc, other))?,
                        None => pc,
                    });
                }
                Ok(tail.unwrap_or(next))
            }
        }
    }
    pub(crate) fn search(
        &self,
        text: &str,
        from: usize,
        mode: Mode,
        steps: &mut u32,
        fuel: u32,
    ) -> Res<Option<Groups>> {
        if text.len() >= INVALID as usize || !text.is_char_boundary(from) {
            return Err("invalid regex offset".into());
        }
        let mut pending = Vec::new();
        let mut start = from;
        loop {
            pending.push((self.start, start, Groups::new(start)));
            while let Some((mut pc, mut pos, mut groups)) = pending.pop() {
                loop {
                    let op = &self.ops[pc];
                    let cost = match op {
                        Op::Read(r, _) => 1 + (r.values.len() / 8) as u32,
                        _ => 1,
                    };
                    if *steps + cost > fuel {
                        return Err("regex instruction fuel exhausted".into());
                    }
                    *steps += cost;
                    match op {
                        Op::Accept => {
                            if mode != Mode::Matches || pos == text.len() {
                                groups.spans[0].1 = pos as u16;
                                return Ok(Some(groups));
                            }
                            break;
                        }
                        Op::Enter(group, n) => {
                            groups.spans[*group] = (pos as u16, INVALID);
                            pc = *n
                        }
                        Op::Leave(group, n) => {
                            groups.spans[*group].1 = pos as u16;
                            pc = *n
                        }
                        Op::Guard(guard, n) => {
                            if !check(*guard, text, pos) {
                                break;
                            }
                            pc = *n
                        }
                        Op::Read(set, n) => {
                            let Some(c) = text[pos..].chars().next() else {
                                break;
                            };
                            if !set.matches(c, self.flags & 2 != 0) {
                                break;
                            }
                            pos += c.len_utf8();
                            pc = *n;
                        }
                        Op::Fork(first, second) => {
                            if pending.len() >= MAX_PENDING {
                                return Err("regex branch limit".into());
                            }
                            pending.push((*second, pos, groups));
                            pc = *first;
                        }
                    }
                }
            }
            if mode != Mode::Find || start == text.len() {
                return Ok(None);
            }
            let c = text[start..].chars().next().ok_or("regex search offset")?;
            start += c.len_utf8()
        }
    }
}
