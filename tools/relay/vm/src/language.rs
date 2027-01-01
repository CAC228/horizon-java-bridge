//! Client text data belongs to the explicit, read-only snapshot on a VM.
//! No default locale, file paths or environment access from a guest.
use super::*;
use std::sync::Arc;
const I18N: &str = "net/minecraft/client/resources/language/I18n";
const COMPONENT: &str = "net/minecraft/network/chat/Component";
const MUTABLE: &str = "net/minecraft/network/chat/MutableComponent";
const MESSAGE: &str = "com/mojang/brigadier/Message";
const MAX_TEXT: usize = 32768;
const MAX_ARGS: usize = 64;

#[derive(Clone, Debug)]
pub struct Translations(Arc<BTreeMap<String, String>>);
impl Translations {
    /// Length-prefixed UTF-8 generated from local resource layers, not a class path.
    pub fn from_bytes(data: &[u8]) -> Res<Self> {
        if data.len() > 32 * 1024 * 1024 || !data.starts_with(b"RL13") {
            return Err("locale header or size".into());
        }
        fn take<'a>(input: &mut &'a [u8], limit: usize) -> Res<&'a str> {
            let (len, bytes) = input.split_at_checked(4).ok_or("short locale length")?;
            let n = u32::from_le_bytes(len.try_into().map_err(|_| "length")?) as usize;
            if n > limit {
                return Err("locale entry size".into());
            }
            let (text, next) = bytes.split_at_checked(n).ok_or("short locale entry")?;
            *input = next;
            std::str::from_utf8(text).map_err(|_| "locale encoding".into())
        }
        let mut input = &data[4..];
        let mut table = BTreeMap::new();
        while !input.is_empty() {
            if table.len() >= 300_000 {
                return Err("locale key limit".into());
            }
            let key = take(&mut input, 1024)?;
            let val = take(&mut input, MAX_TEXT)?;
            if key.contains('\0') || table.insert(key.to_owned(), val.to_owned()).is_some() {
                return Err("bad or repeated locale key".into());
            }
        }
        Ok(Self(Arc::new(table)))
    }
    pub fn contains(&self, key: &str) -> bool {
        self.0.contains_key(key)
    }
    pub fn translate(&self, key: &str, args: &[&str]) -> Res<String> {
        self.lookup(key, None, args)
    }
    fn lookup(&self, key: &str, backup: Option<&str>, args: &[&str]) -> Res<String> {
        if key.len() > 1024 || args.len() > MAX_ARGS {
            return Err("translation arguments".into());
        }
        format_language(
            self.0
                .get(key)
                .map(String::as_str)
                .or(backup)
                .unwrap_or(key),
            args,
        )
    }
}
impl Vm {
    /// Existing widget hosts may already implement Component themselves.
    pub fn install_lookups(&mut self, locale: Translations) -> Res<()> {
        if self.language.is_some() {
            return Err("locale already installed".into());
        }
        self.language = Some(locale);
        Ok(())
    }
    pub fn install_translations(&mut self, locale: Translations) -> Res<()> {
        if self.language.is_some() {
            return Err("locale already installed".into());
        }
        let mut saved = self.external_parents.clone();
        let count = self.external_edges;
        for (c, p) in [
            (MUTABLE, COMPONENT),
            (COMPONENT, MESSAGE),
            (COMPONENT, "net/minecraft/network/chat/FormattedText"),
        ] {
            if !self.derives(c, p)?
                && let Err(e) = self.add_supertype(c, p)
            {
                self.external_edges = count;
                std::mem::swap(&mut self.external_parents, &mut saved);
                return Err(e);
            }
        }
        self.enable_components = true;
        self.language = Some(locale);
        Ok(())
    }
}
#[derive(Clone)]
pub(super) enum Content {
    Text(Value),
    Key(Value, Option<Value>, Option<Value>),
    Empty,
}
#[derive(Clone)]
pub(super) struct Chat {
    base: Content,
    following: Vec<Value>,
}
impl Session<'_> {
    fn component(&mut self, data: Chat) -> Res<Value> {
        self.charge(16 + data.following.len() * 16)?;
        let value = self.heap.allocate(MUTABLE, true)?;
        self.components.insert(value.reference()?, data);
        Ok(value)
    }
    /// Provide a screen label as an actual Component, keeping a known
    /// translation key when the active resource layer has a translation.
    pub fn chat_label(&mut self, text: &str) -> Res<Value> {
        self.guard(|s| {
            if !s.vm.enable_components || text.len() > 4096 {
                return Err("invalid screen label".into());
            }
            let raw = s.heap.string(text)?;
            let base = if s.vm.language.as_ref().is_some_and(|l| l.contains(text)) {
                Content::Key(raw, None, None)
            } else {
                Content::Text(raw)
            };
            s.component(Chat {
                base,
                following: Vec::new(),
            })
        })
    }
    /// Extract only genuine, completed component objects created by this VM.
    pub fn chat_text(&mut self, v: Value) -> Res<String> {
        self.guard(|s| {
            if !s.components.contains_key(&v.reference()?) {
                return Err("expected chat component".into());
            }
            s.resolve_text(v, 0, &mut 256)
        })
    }
    fn resolve_text(&mut self, v: Value, depth: usize, left: &mut usize) -> Res<String> {
        if depth > 16 || *left == 0 {
            return Err("text nesting budget".into());
        }
        *left -= 1;
        let mut output = if let Some(part) = v
            .reference()
            .ok()
            .and_then(|r| self.components.get(&r))
            .cloned()
        {
            let mut out = match part.base {
                Content::Text(value) => self.heap.text(value)?.to_owned(),
                Content::Empty => String::new(),
                Content::Key(k, backup, args) => {
                    self.localized(k, backup, args, depth + 1, left)?
                }
            };
            for child in part.following {
                let more = self.resolve_text(child, depth + 1, left)?;
                if out.len() + more.len() > MAX_TEXT {
                    return Err("oversized component".into());
                }
                out.push_str(&more)
            }
            out
        } else {
            self.repr(v, Ty::parse("Ljava/lang/Object;")?)?
        };
        if output.len() > MAX_TEXT {
            return Err("text too large".into());
        }
        self.charge(16 + output.len())?;
        output.shrink_to_fit();
        Ok(output)
    }
    fn localized(
        &mut self,
        key: Value,
        backup: Option<Value>,
        params: Option<Value>,
        depth: usize,
        left: &mut usize,
    ) -> Res<String> {
        let mut parts = Vec::new();
        if let Some(array) = params {
            let vals = self.heap.elements(array)?;
            if vals.len() > MAX_ARGS {
                return Err("language argument limit".into());
            }
            // Callback dispatch may mutate the heap. Drop the borrow before the loop.
            let snapshot = vals.to_vec();
            for value in snapshot {
                parts.push(self.resolve_text(value, depth + 1, left)?)
            }
        }
        let args = parts.iter().map(String::as_str).collect::<Vec<_>>();
        let fallback = backup
            .filter(|v| *v != Value::Null)
            .map(|v| self.heap.text(v))
            .transpose()?;
        let text = self.vm.language.as_ref().ok_or("no language")?.lookup(
            self.heap.text(key)?,
            fallback,
            &args,
        )?;
        self.charge(text.len() + 16)?;
        Ok(text)
    }
    pub(super) fn language_call(
        &mut self,
        m: Member<'_>,
        receiver: Option<Value>,
        args: &[Value],
    ) -> Res<Option<Value>> {
        let Some(lang) = self.vm.language.as_ref() else {
            return Ok(None);
        };
        if m.owner == I18N && receiver.is_none() {
            match (m.name, m.desc, args) {
                ("exists", "(Ljava/lang/String;)Z", [k]) => {
                    return Ok(Some(Value::I(i32::from(
                        lang.contains(self.heap.text(*k)?),
                    ))));
                }
                ("get", "(Ljava/lang/String;[Ljava/lang/Object;)Ljava/lang/String;", [k, v]) => {
                    let out = self.localized(*k, None, Some(*v), 0, &mut 256)?;
                    return Ok(Some(self.heap.string(&out)?));
                }
                _ => return Ok(None),
            }
        }
        if !self.vm.enable_components {
            return Ok(None);
        }
        if m.owner == COMPONENT && receiver.is_none() {
            let Some(sig) = m
                .desc
                .strip_suffix("Lnet/minecraft/network/chat/MutableComponent;")
            else {
                return Ok(None);
            };
            let base = match (m.name, sig, args) {
                ("empty", "()", []) => Content::Empty,
                ("literal", "(Ljava/lang/String;)", [v]) => {
                    self.heap.text(*v)?;
                    Content::Text(*v)
                }
                ("translatable", "(Ljava/lang/String;)", [v]) => Content::Key(*v, None, None),
                ("translatable", "(Ljava/lang/String;[Ljava/lang/Object;)", [v, a]) => {
                    Content::Key(*v, None, Some(*a))
                }
                ("translatableWithFallback", "(Ljava/lang/String;Ljava/lang/String;)", [v, b]) => {
                    Content::Key(*v, Some(*b), None)
                }
                (
                    "translatableWithFallback",
                    "(Ljava/lang/String;Ljava/lang/String;[Ljava/lang/Object;)",
                    [v, b, a],
                ) => Content::Key(*v, Some(*b), Some(*a)),
                _ => return Ok(None),
            };
            return Ok(Some(self.component(Chat {
                base,
                following: Vec::new(),
            })?));
        }
        if !matches!(
            m.owner,
            COMPONENT | MUTABLE | MESSAGE | "net/minecraft/network/chat/FormattedText"
        ) {
            return Ok(None);
        }
        let Some(v) = receiver else { return Ok(None) };
        let Some(part) = self.components.get(&v.reference()?) else {
            return Ok(None);
        };
        let value = match (m.name, m.desc, args) {
            ("getString", "()Ljava/lang/String;", []) => {
                let text = self.resolve_text(v, 0, &mut 256)?;
                self.heap.string(&text)?
            }
            ("copy" | "plainCopy", "()Lnet/minecraft/network/chat/MutableComponent;", []) => {
                let mut copy = part.clone();
                if m.name == "plainCopy" {
                    copy.following.clear()
                }
                self.component(copy)?
            }
            (
                "append",
                "(Ljava/lang/String;)Lnet/minecraft/network/chat/MutableComponent;"
                | "(Lnet/minecraft/network/chat/Component;)Lnet/minecraft/network/chat/MutableComponent;",
                [x],
            ) if m.owner == MUTABLE => {
                if part.following.len() >= 128 || *x == Value::Null || *x == v {
                    return Err("invalid component append".into());
                }
                self.components
                    .get_mut(&v.reference()?)
                    .ok_or("unknown component")?
                    .following
                    .push(*x);
                v
            }
            _ => return Ok(None),
        };
        Ok(Some(value))
    }
}
/// Sequential and indexed parameters are independent. Treat Minecraft-style
/// numeric placeholders as strings. Unknown formatting operations are refused.
fn format_language(input: &str, args: &[&str]) -> Res<String> {
    if input.len() > MAX_TEXT {
        return Err("format input budget".into());
    }
    let mut output = String::new();
    let mut next = 0usize;
    let mut rest = input;
    while let Some(percent) = rest.find('%') {
        output.push_str(&rest[..percent]);
        rest = &rest[percent + 1..];
        if let Some(after) = rest.strip_prefix('%') {
            output.push('%');
            rest = after;
            continue;
        }
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        let explicit = if digits > 0 && rest.as_bytes().get(digits) == Some(&b'$') {
            let idx = rest[..digits]
                .parse::<usize>()
                .ok()
                .and_then(|i| i.checked_sub(1))
                .ok_or("format index")?;
            rest = &rest[digits + 1..];
            Some(idx)
        } else {
            None
        };
        let width = rest
            .bytes()
            .take_while(|c| c.is_ascii_digit() || *c == b'.')
            .count();
        match rest.as_bytes().get(width) {
            Some(b's') if width == 0 => {}
            Some(b'd' | b'f') => {}
            _ => return Err("unsupported language format".into()),
        }
        let idx = explicit.unwrap_or_else(|| {
            next += 1;
            next - 1
        });
        let arg = *args.get(idx).ok_or("missing argument")?;
        if output.len().saturating_add(arg.len()) > MAX_TEXT {
            return Err("format output budget".into());
        }
        output.push_str(arg);
        rest = &rest[width + 1..];
    }
    if output.len() + rest.len() > MAX_TEXT {
        return Err("format output budget".into());
    }
    output.push_str(rest);
    Ok(output)
}
