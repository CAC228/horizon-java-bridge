//! String-related intrinsics with deterministic ROOT-style casing and a
//! UTF-8 default charset. No file handles, encoding providers or locale lookup.
use super::*;

const CHARSET: &str = "java/nio/charset/Charset";
// Accept only a nonempty delimiter whose Java Pattern interpretation is
// exactly one literal string. No regex backtracking, groups or flags.
fn literal_pattern(raw: &str) -> Option<String> {
    let mut out = String::new();
    let mut quoted = false;
    let mut rest = raw.chars().peekable();
    while let Some(c) = rest.next() {
        if quoted {
            if c == '\\' && rest.peek() == Some(&'E') {
                rest.next();
                quoted = false;
            } else {
                out.push(c);
            }
        } else if c == '\\' {
            match rest.next()? {
                'Q' => quoted = true,
                't' => out.push('\t'),
                'r' => out.push('\r'),
                'n' => out.push('\n'),
                c if c.is_ascii_punctuation() => out.push(c),
                _ => return None,
            }
        } else if "^$.*+?()[]{}|".contains(c) {
            return None;
        } else {
            out.push(c);
        }
    }
    (!out.is_empty() && !quoted).then_some(out)
}

fn locate(text: &str, code: i32, from: i32, reverse: bool) -> Value {
    let mut units = [0; 2];
    let needle = if (0..=65535).contains(&code) {
        units[0] = code as u16;
        &units[..1]
    } else if let Some(ch) = char::from_u32(code as u32) {
        &*ch.encode_utf16(&mut units)
    } else {
        return I(-1);
    };
    let source = text.encode_utf16().collect::<Vec<_>>();
    let mut windows = source.windows(needle.len()).enumerate();
    let pos = if reverse {
        windows.rfind(|(i, part)| (*i as i32) <= from && *part == needle)
    } else {
        windows.find(|(i, part)| (*i as i32) >= from && *part == needle)
    };
    I(pos.map_or(-1, |(i, _)| i as i32))
}

impl Session<'_> {
    fn split_literal(&mut self, v: Value, pattern: Value, limit: i32) -> Res<Value> {
        if pattern == Null {
            return self.raise("java/lang/NullPointerException");
        }
        let text = self.heap.text(v)?.to_owned();
        let Some(separator) = literal_pattern(self.heap.text(pattern)?) else {
            return self.regex_split(v, pattern, limit);
        };
        self.charge(text.len() + separator.len())?;
        let cap = if limit <= 0 {
            usize::MAX
        } else {
            limit as usize
        };
        let mut parts = text.splitn(cap, separator.as_str()).collect::<Vec<_>>();
        if parts.len() == 1 {
            return self.heap.array("[Ljava/lang/String;", &[v]);
        }
        if limit == 0 {
            while parts.last() == Some(&"") {
                parts.pop();
            }
        }
        let values = parts
            .into_iter()
            .map(|s| self.heap.string(s))
            .collect::<Res<Vec<_>>>()?;
        self.heap.array("[Ljava/lang/String;", &values)
    }
    fn string_init(&mut self, v: Value, desc: &str, args: &[Value]) -> Res<()> {
        let text = match (desc, args) {
            ("()V", []) => String::new(),
            ("(Ljava/lang/String;)V", [source]) => self.heap.text(*source)?.to_owned(),
            ("(Ljava/lang/StringBuilder;)V", [source]) => {
                String::from_utf16(self.heap.built(*source)?).map_err(|_| "unpaired surrogate")?
            }
            ("([C)V", [array]) | ("([CII)V", [array, _, _]) => {
                let items = self.heap.elements(*array)?;
                let range = checked_range(args, items.len())?;
                let units = items
                    .get(range)
                    .ok_or("char constructor subrange")?
                    .iter()
                    .map(|x| Ok(x.int()? as u16))
                    .collect::<Res<Vec<_>>>()?;
                String::from_utf16(&units).map_err(|_| "unpaired surrogate")?
            }
            ("([B)V", [array])
            | ("([BII)V", [array, _, _])
            | ("([BLjava/nio/charset/Charset;)V", [array, _])
            | ("([BIILjava/nio/charset/Charset;)V", [array, _, _, _]) => {
                let items = self.heap.elements(*array)?;
                let range = checked_range(args, items.len())?;
                let raw = items
                    .get(range)
                    .ok_or("byte constructor subrange")?
                    .iter()
                    .map(|x| Ok(x.int()? as u8))
                    .collect::<Res<Vec<_>>>()?;
                let charset = if let [_, encoding] | [_, _, _, encoding] = args {
                    self.heap.charset_name(*encoding)?
                } else {
                    "UTF-8"
                };
                match charset {
                    "UTF-8" => String::from_utf8(raw).map_err(|_| "invalid UTF-8 input")?,
                    "US-ASCII" if raw.is_ascii() => {
                        String::from_utf8(raw).map_err(|_| "invalid ASCII input")?
                    }
                    "ISO-8859-1" => raw.into_iter().map(char::from).collect(),
                    _ => return Err("unsupported charset or non-ASCII input".into()),
                }
            }
            _ => return Err("unsupported String constructor".into()),
        };
        self.heap.init_string(v, text)
    }
    pub(super) fn string_extension(
        &mut self,
        m: Member<'_>,
        recv: Option<Value>,
        args: &[Value],
    ) -> Res<Option<Option<Value>>> {
        if let Some(v) = recv {
            if m.owner == CHARSET && m.name == "name" && m.desc == "()Ljava/lang/String;" {
                return Ok(Some(Some(self.heap.string(self.heap.charset_name(v)?)?)));
            }
            if (m.owner == SEQUENCE || m.owner == OBJECT)
                && self.heap.text(v).is_ok()
                && m.name == "toString"
                && m.desc == "()Ljava/lang/String;"
            {
                return Ok(Some(Some(v)));
            }
            if (m.owner == SEQUENCE || m.owner == STRING)
                && self.heap.text(v).is_ok()
                && m.name == "subSequence"
                && m.desc == "(II)Ljava/lang/CharSequence;"
            {
                let target = Member {
                    owner: STRING,
                    name: "substring",
                    desc: "(II)Ljava/lang/String;",
                };
                return Ok(Some(self.string_call(target, v, args)?));
            }
            if m.owner != STRING {
                return Ok(None);
            }
            let out = match (m.name, m.desc, args) {
                ("split", "(Ljava/lang/String;)[Ljava/lang/String;", [p]) => {
                    Some(self.split_literal(v, *p, 0)?)
                }
                ("split", "(Ljava/lang/String;I)[Ljava/lang/String;", [p, I(limit)]) => {
                    Some(self.split_literal(v, *p, *limit)?)
                }
                ("equalsIgnoreCase", "(Ljava/lang/String;)Z", [x]) => {
                    if *x == Null {
                        Some(I(0))
                    } else {
                        let (a, b) = (self.heap.text(v)?, self.heap.text(*x)?);
                        if a != b && (!a.is_ascii() || !b.is_ascii()) {
                            return Ok(None);
                        }
                        Some(I(a.eq_ignore_ascii_case(b) as i32))
                    }
                }
                ("indexOf" | "lastIndexOf", "(II)I", [I(code), I(from)]) => Some(locate(
                    self.heap.text(v)?,
                    *code,
                    *from,
                    m.name == "lastIndexOf",
                )),
                ("<init>", desc, _) => {
                    self.string_init(v, desc, args)?;
                    None
                }
                ("getBytes", "()[B", []) | ("getBytes", "(Ljava/nio/charset/Charset;)[B", [_]) => {
                    let charset = if let [encoding] = args {
                        self.heap.charset_name(*encoding)?
                    } else {
                        "UTF-8"
                    };
                    let text = self.heap.text(v)?;
                    let bytes = match charset {
                        "UTF-8" => text.as_bytes().to_vec(),
                        "US-ASCII" if text.is_ascii() => text.as_bytes().to_vec(),
                        "ISO-8859-1" => text
                            .chars()
                            .map(|x| {
                                u8::try_from(x as u32)
                                    .map_err(|_| "unrepresentable Latin-1 character")
                            })
                            .collect::<Result<Vec<_>, _>>()?,
                        _ => return Err("unsupported output charset".into()),
                    };
                    let values = bytes
                        .into_iter()
                        .map(|b| I(b as i8 as i32))
                        .collect::<Vec<_>>();
                    Some(self.heap.array("[B", &values)?)
                }
                ("toCharArray", "()[C", []) => {
                    let values = self
                        .heap
                        .text(v)?
                        .encode_utf16()
                        .map(|u| I(u.into()))
                        .collect::<Vec<_>>();
                    Some(self.heap.array("[C", &values)?)
                }
                _ => return Ok(None),
            };
            return Ok(Some(out));
        }
        let out = match (m.owner, m.name, m.desc, args) {
            (
                STRING,
                "format",
                "(Ljava/lang/String;[Ljava/lang/Object;)Ljava/lang/String;",
                [template, values],
            ) => self.format_string(*template, *values)?,
            (
                STRING,
                "format",
                "(Ljava/util/Locale;Ljava/lang/String;[Ljava/lang/Object;)Ljava/lang/String;",
                [locale, template, values],
            ) => {
                if *locale != Null && self.heap.root_locale()? != *locale {
                    return Err("unsupported format locale".into());
                }
                self.format_string(*template, *values)?
            }
            ("java/lang/Character", name, "(C)Z" | "(I)Z", [I(c)]) => {
                let Some(ch) = char::from_u32(*c as u32) else {
                    return Ok(None);
                };
                let yes = match name {
                    "isWhitespace" => java_whitespace(ch),
                    "isDigit" if ch.is_ascii() => ch.is_ascii_digit(),
                    "isLetter" if ch.is_ascii() => ch.is_ascii_alphabetic(),
                    "isLetterOrDigit" if ch.is_ascii() => ch.is_ascii_alphanumeric(),
                    "isUpperCase" if ch.is_ascii() => ch.is_ascii_uppercase(),
                    "isLowerCase" if ch.is_ascii() => ch.is_ascii_lowercase(),
                    _ => return Ok(None),
                };
                I(yes as i32)
            }
            ("java/lang/Character", name, "(C)C" | "(I)I", [I(n)]) if (0..=127).contains(n) => {
                I(match name {
                    "toLowerCase" => (*n as u8).to_ascii_lowercase().into(),
                    "toUpperCase" => (*n as u8).to_ascii_uppercase().into(),
                    _ => return Ok(None),
                })
            }
            ("java/lang/Integer", "toHexString", "(I)Ljava/lang/String;", [I(n)]) => {
                self.heap.string(&format!("{n:x}"))?
            }
            ("java/lang/Long", "toHexString", "(J)Ljava/lang/String;", [J(n)]) => {
                self.heap.string(&format!("{n:x}"))?
            }
            _ => return Ok(None),
        };
        Ok(Some(Some(out)))
    }
}
fn checked_range(args: &[Value], size: usize) -> Res<std::ops::Range<usize>> {
    if let [_, I(start), I(count), ..] = args {
        let begin = usize::try_from(*start).map_err(|_| "negative offset")?;
        let n = usize::try_from(*count).map_err(|_| "negative length")?;
        let end = begin.checked_add(n).ok_or("subrange overflow")?;
        Ok(begin..end)
    } else {
        Ok(0..size)
    }
}
