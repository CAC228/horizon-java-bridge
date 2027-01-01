//! Pattern and Matcher intrinsics. No host regex engine or dynamic code.
use super::*;
use crate::pattern::{Groups, Matcher, Mode, PATTERN, Program};

fn append(dst: &mut String, s: &str) -> Res<()> {
    if dst.len() + s.len() > 4096 {
        return Err("regex output limit".into());
    }
    dst.push_str(s);
    Ok(())
}
fn replacement(out: &mut String, value: &str, src: &str, groups: Groups, count: usize) -> Res<()> {
    let mut chars = value.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '$' => {
                let mut index = chars
                    .next()
                    .and_then(|c| c.to_digit(10))
                    .ok_or("unsupported regex replacement")?
                    as usize;
                if index > count {
                    return Err("unknown capture group".into());
                }
                while let Some(d) = chars.peek().and_then(|c| c.to_digit(10)) {
                    let n = index * 10 + d as usize;
                    if n > count {
                        break;
                    }
                    index = n;
                    chars.next();
                }
                if let Some((lo, hi)) = groups.at(index) {
                    append(out, &src[lo..hi])?
                }
            }
            c => {
                let c = if c == '\\' {
                    chars.next().ok_or("trailing replacement escape")?
                } else {
                    c
                };
                if out.len() + c.len_utf8() > 4096 {
                    return Err("regex output limit".into());
                }
                out.push(c)
            }
        }
    }
    Ok(())
}
impl Session<'_> {
    /// Create an inert pattern for an independently attested static field.
    /// Apply identical parser and fuel limits as to guest compilation.
    pub fn compile_pattern(&mut self, raw: &str) -> Res<Value> {
        self.guard(|s| {
            if raw.len() > 256 {
                return Err("regex source limit".into());
            }
            let value = s.string(raw)?;
            let compiled = s.regex_program(value, 0)?;
            s.heap.make_pattern(compiled)
        })
    }
    fn regex_program(&mut self, pattern: Value, flags: i32) -> Res<Program> {
        if pattern == Null {
            return self.raise(optional::NPE);
        }
        let source = self.text(pattern)?.to_owned();
        self.charge(16 + source.len() * 8)?;
        let program = Program::compile(pattern, &source, flags)?;
        self.charge(program.size * 16)?;
        Ok(program)
    }
    fn regex_text(&mut self, v: Value) -> Res<String> {
        if v == Null {
            return self.raise(optional::NPE);
        }
        let text = self.text(v)?.to_owned();
        self.charge(16 + text.len())?;
        Ok(text)
    }
    pub(super) fn regex_split(&mut self, v: Value, pattern: Value, limit: i32) -> Res<Value> {
        let prog = self.regex_program(pattern, 0)?;
        self.regex_split_compiled(v, &prog, limit)
    }
    fn regex_split_compiled(&mut self, v: Value, prog: &Program, limit: i32) -> Res<Value> {
        let src = self.regex_text(v)?;
        let cap = if limit > 0 {
            limit as usize
        } else {
            usize::MAX
        };
        let mut state = Matcher::fresh(Null, v);
        let mut cursor = 0;
        let mut parts = Vec::new();
        while let Some(at) = state.next {
            if parts.len() + 1 >= cap {
                break;
            }
            let Some(found) = prog.search(&src, at, Mode::Find, &mut self.steps, self.fuel)? else {
                break;
            };
            let (lo, hi) = found.at(0).ok_or("invalid match")?;
            state.advance(&src, Some(found))?;
            if lo == 0 && hi == 0 {
                continue;
            }
            parts.push(&src[cursor..lo]);
            cursor = hi;
        }
        let desc = "[Ljava/lang/String;";
        if parts.is_empty() {
            return self.array(desc, &[v]);
        }
        parts.push(&src[cursor..]);
        if limit == 0 {
            while parts.last() == Some(&"") {
                parts.pop();
            }
        }
        let mut fields = Vec::with_capacity(parts.len());
        for text in parts {
            fields.push(self.string(text)?)
        }
        self.array(desc, &fields)
    }
    fn regex_replace(
        &mut self,
        prog: &Program,
        state: &mut Matcher,
        value: Value,
        first: bool,
    ) -> Res<Value> {
        let src = self.regex_text(state.input)?;
        let sub = self.regex_text(value)?;
        let mut cursor = 0;
        let mut out = String::new();
        let mut changed = false;
        *state = Matcher::fresh(state.pattern, state.input);
        while let Some(at) = state.next {
            let result = prog.search(&src, at, Mode::Find, &mut self.steps, self.fuel)?;
            state.advance(&src, result)?;
            let Some(found) = result else { break };
            let (lo, hi) = found.at(0).ok_or("invalid match")?;
            changed = true;
            append(&mut out, &src[cursor..lo])?;
            self.charge(16 + sub.len())?;
            replacement(&mut out, &sub, &src, found, prog.count)?;
            cursor = hi;
            if first {
                break;
            }
        }
        if !first {
            state.last = None
        }
        if !changed {
            return Ok(state.input);
        }
        append(&mut out, &src[cursor..])?;
        self.string(&out)
    }
    fn regex_method(&mut self, v: Value, m: Member<'_>, args: &[Value]) -> Res<Option<Value>> {
        let mut state = self.heap.matcher(v)?;
        let prog = self.heap.pattern(state.pattern)?;
        let out = match (m.name, m.desc, args) {
            ("pattern", "()Ljava/util/regex/Pattern;", []) => state.pattern,
            ("groupCount", "()I", []) => I(prog.count as i32),
            ("reset", "()Ljava/util/regex/Matcher;", []) => {
                state = Matcher::fresh(state.pattern, state.input);
                v
            }
            ("reset", "(Ljava/lang/CharSequence;)Ljava/util/regex/Matcher;", [input]) => {
                self.regex_text(*input)?;
                state = Matcher::fresh(state.pattern, *input);
                v
            }
            ("matches" | "lookingAt" | "find", "()Z", []) => {
                let mode = match m.name {
                    "matches" => Mode::Matches,
                    "lookingAt" => Mode::LookingAt,
                    _ => Mode::Find,
                };
                let start = if mode == Mode::Find {
                    state.next
                } else {
                    Some(0)
                };
                let src = self.regex_text(state.input)?;
                let result = if let Some(at) = start {
                    prog.search(&src, at, mode, &mut self.steps, self.fuel)?
                } else {
                    None
                };
                state.advance(&src, result)?;
                if result.is_none() && mode != Mode::Find {
                    state.next = Some(0)
                }
                I(result.is_some() as i32)
            }
            ("start" | "end", "()I", [])
            | ("start" | "end", "(I)I", [I(_)])
            | ("group", "()Ljava/lang/String;", [])
            | ("group", "(I)Ljava/lang/String;", [I(_)]) => {
                let Some(groups) = state.last else {
                    return self.raise("java/lang/IllegalStateException");
                };
                let index = match args {
                    [I(i)] => *i as usize,
                    _ => 0,
                };
                if index > prog.count {
                    return self.raise("java/lang/IndexOutOfBoundsException");
                }
                let src = self.regex_text(state.input)?;
                if let Some((lo, hi)) = groups.at(index) {
                    if m.name == "group" {
                        self.string(&src[lo..hi])?
                    } else {
                        I(src[..if m.name == "start" { lo } else { hi }]
                            .encode_utf16()
                            .count() as i32)
                    }
                } else if m.name == "group" {
                    Null
                } else {
                    I(-1)
                }
            }
            (
                "replaceAll" | "replaceFirst",
                "(Ljava/lang/String;)Ljava/lang/String;",
                [replacement],
            ) => self.regex_replace(&prog, &mut state, *replacement, m.name == "replaceFirst")?,
            _ => return Ok(None),
        };
        self.heap.update_matcher(v, state)?;
        Ok(Some(out))
    }
    pub(super) fn regex_call(
        &mut self,
        m: Member<'_>,
        recv: Option<Value>,
        args: &[Value],
    ) -> Res<Option<Option<Value>>> {
        let value = match (m.owner, recv, m.name, m.desc, args) {
            (PATTERN, None, "compile", "(Ljava/lang/String;)Ljava/util/regex/Pattern;", [p])
            | (
                PATTERN,
                None,
                "compile",
                "(Ljava/lang/String;I)Ljava/util/regex/Pattern;",
                [p, I(_)],
            ) => {
                let flags = match args {
                    [_, I(n)] => *n,
                    _ => 0,
                };
                let prog = self.regex_program(*p, flags)?;
                self.heap.make_pattern(prog)?
            }
            (STRING, Some(v), "matches", "(Ljava/lang/String;)Z", [p]) => {
                let prog = self.regex_program(*p, 0)?;
                let text = self.regex_text(v)?;
                I(prog
                    .search(&text, 0, Mode::Matches, &mut self.steps, self.fuel)?
                    .is_some() as i32)
            }
            (PATTERN, None, "matches", "(Ljava/lang/String;Ljava/lang/CharSequence;)Z", [p, v]) => {
                let prog = self.regex_program(*p, 0)?;
                let text = self.regex_text(*v)?;
                I(prog
                    .search(&text, 0, Mode::Matches, &mut self.steps, self.fuel)?
                    .is_some() as i32)
            }
            (
                STRING,
                Some(v),
                "replaceAll" | "replaceFirst",
                "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
                [p, replacement],
            ) => {
                let prog = self.regex_program(*p, 0)?;
                let mut state = Matcher::fresh(Null, v);
                self.regex_replace(&prog, &mut state, *replacement, m.name == "replaceFirst")?
            }
            (PATTERN, Some(v), "pattern" | "toString", "()Ljava/lang/String;", []) => {
                self.heap.pattern(v)?.source
            }
            (PATTERN, Some(v), "flags", "()I", []) => I(self.heap.pattern(v)?.flags),
            (
                PATTERN,
                Some(v),
                "matcher",
                "(Ljava/lang/CharSequence;)Ljava/util/regex/Matcher;",
                [input],
            ) => {
                self.heap.pattern(v)?;
                self.regex_text(*input)?;
                self.heap.make_matcher(Matcher::fresh(v, *input))?
            }
            (
                PATTERN,
                Some(v),
                "split",
                "(Ljava/lang/CharSequence;)[Ljava/lang/String;",
                [input],
            )
            | (
                PATTERN,
                Some(v),
                "split",
                "(Ljava/lang/CharSequence;I)[Ljava/lang/String;",
                [input, I(_)],
            ) => {
                let limit = match args {
                    [_, I(n)] => *n,
                    _ => 0,
                };
                self.regex_split_compiled(*input, self.heap.pattern(v)?.as_ref(), limit)?
            }
            (crate::pattern::MATCHER | "java/util/regex/MatchResult", Some(v), _, _, _) => {
                return Ok(self.regex_method(v, m, args)?.map(Some));
            }
            _ => return Ok(None),
        };
        Ok(Some(Some(value)))
    }
}
