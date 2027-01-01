//! Handwritten class-file fixtures. No javac, JVM, or JAR required.
use Value::{D, F, I, J, Null};
use relay_vm::{Heap, Host, Member, NoHost, Result, Value, Vm};

fn u16be(data: &mut Vec<u8>, n: u16) {
    data.extend_from_slice(&n.to_be_bytes())
}
fn u32be(data: &mut Vec<u8>, n: usize) {
    data.extend_from_slice(&(n as u32).to_be_bytes())
}
fn ref2(op: u8, index: u16) -> [u8; 3] {
    [op, (index >> 8) as u8, index as u8]
}

struct Builder {
    symbols: Vec<u8>,
    next: u16,
    name: u16,
    parent: u16,
    code: u16,
    fields: Vec<Vec<u8>>,
    methods: Vec<Vec<u8>>,
}
impl Builder {
    fn new(name: &str, parent: &str) -> Self {
        let mut b = Self {
            symbols: vec![],
            next: 1,
            name: 0,
            parent: 0,
            code: 0,
            fields: vec![],
            methods: vec![],
        };
        b.name = b.class(name);
        b.parent = b.class(parent);
        b.code = b.utf("Code");
        b
    }
    fn main() -> Self {
        Self::new("example/Calc", "java/lang/Object")
    }
    fn add(&mut self, tag: u8, body: &[u8]) -> u16 {
        let id = self.next;
        self.next += 1;
        self.symbols.push(tag);
        self.symbols.extend_from_slice(body);
        id
    }
    fn utf(&mut self, s: &str) -> u16 {
        let mut body = (s.len() as u16).to_be_bytes().to_vec();
        body.extend_from_slice(s.as_bytes());
        self.add(1, &body)
    }
    fn class(&mut self, s: &str) -> u16 {
        let index = self.utf(s);
        self.add(7, &index.to_be_bytes())
    }
    fn member(&mut self, kind: u8, index: u16, name: &str, desc: &str) -> u16 {
        let mut nat = self.utf(name).to_be_bytes().to_vec();
        u16be(&mut nat, self.utf(desc));
        let mut data = index.to_be_bytes().to_vec();
        u16be(&mut data, self.add(12, &nat));
        self.add(kind, &data)
    }
    fn field(&mut self, flags: u16, name: &str, desc: &str) {
        let mut data = flags.to_be_bytes().to_vec();
        u16be(&mut data, self.utf(name));
        u16be(&mut data, self.utf(desc));
        u16be(&mut data, 0);
        self.fields.push(data);
    }
    fn function(
        &mut self,
        flags: u16,
        name: &str,
        desc: &str,
        stack: u16,
        locals: u16,
        ops: &[u8],
    ) {
        let mut data = flags.to_be_bytes().to_vec();
        u16be(&mut data, self.utf(name));
        u16be(&mut data, self.utf(desc));
        u16be(&mut data, 1);
        u16be(&mut data, self.code);
        u32be(&mut data, 12 + ops.len());
        u16be(&mut data, stack);
        u16be(&mut data, locals);
        u32be(&mut data, ops.len());
        data.extend_from_slice(ops);
        u16be(&mut data, 0);
        u16be(&mut data, 0);
        self.methods.push(data)
    }
    fn method(&mut self, name: &str, desc: &str, ops: &[u8]) {
        self.function(9, name, desc, 12, 8, ops);
    }
    fn guarded(&mut self, name: &str, desc: &str, code: &[u8], handlers: &[[u16; 4]]) {
        self.method(name, desc, code);
        let body = self.methods.last_mut().unwrap();
        let size = 12 + code.len() + 8 * handlers.len();
        body[10..14].copy_from_slice(&(size as u32).to_be_bytes());
        body.truncate(body.len() - 4);
        u16be(body, handlers.len() as u16);
        for &row in handlers {
            for word in row {
                u16be(body, word)
            }
        }
        u16be(body, 0);
    }
    fn finish(self) -> Vec<u8> {
        let mut out = vec![0xca, 0xfe, 0xba, 0xbe, 0, 0, 0, 65];
        u16be(&mut out, self.next);
        out.extend(self.symbols);
        u16be(&mut out, 33);
        u16be(&mut out, self.name);
        u16be(&mut out, self.parent);
        u16be(&mut out, 0);
        for entries in [self.fields, self.methods] {
            u16be(&mut out, entries.len() as u16);
            for data in entries {
                out.extend(data)
            }
        }
        u16be(&mut out, 0);
        out
    }
    fn vm(self) -> Vm {
        let mut vm = Vm::new();
        vm.load(&self.finish()).unwrap();
        vm
    }
}
const CALC: &str = "example/Calc";

#[test]
fn host_ancestry_is_scoped_to_external_owners() -> Result<()> {
    let mut b = Builder::new(CALC, "example/ImageButton");
    b.method("isButton", "(Lexample/Button;)I", &[4, 172]);
    b.method("listener", "(Lexample/EventListener;)I", &[5, 172]);
    let mut vm = b.vm();
    let mut s = vm.session(1024)?;
    let v = s.attach(CALC)?;
    assert!(
        s.call_static(&mut NoHost, CALC, "isButton", "(Lexample/Button;)I", &[v])
            .is_err()
    );
    vm.add_supertype("example/ImageButton", "example/Button")?;
    vm.add_supertype("example/Button", "example/EventListener")?;
    for (child, parent) in [
        ("example/Button", "example/EventListener"),
        ("example/EventListener", "example/ImageButton"),
        ("example/EventListener", CALC),
        (CALC, "example/Widget"),
        ("java/lang/Fake", "example/Button"),
        ("example/Button", "java/lang/String"),
        ("[Lexample/Array;", "example/Widget"),
    ] {
        assert!(vm.add_supertype(child, parent).is_err())
    }
    assert!(
        vm.load(&Builder::new("example/Button", "java/lang/Object").finish())
            .is_err()
    );
    let mut s = vm.session(1024)?;
    let v = s.attach(CALC)?;
    assert_eq!(
        s.call_static(&mut NoHost, CALC, "isButton", "(Lexample/Button;)I", &[v])?,
        Some(I(1))
    );
    assert_eq!(
        s.call_static(
            &mut NoHost,
            CALC,
            "listener",
            "(Lexample/EventListener;)I",
            &[v]
        )?,
        Some(I(2))
    );
    let unknown = s.external("example/OtherWidget", 1)?;
    assert!(
        s.call_static(
            &mut NoHost,
            CALC,
            "isButton",
            "(Lexample/Button;)I",
            &[unknown]
        )
        .is_err()
    );
    Ok(())
}

#[test]
fn map_views_track_identity_and_changes() -> Result<()> {
    let mut b = Builder::main();
    let map = b.class("java/util/HashMap");
    let ctor = b.member(10, map, "<init>", "()V");
    b.method(
        "map",
        "()Ljava/util/Map;",
        &[&ref2(187, map)[..], &[89], &ref2(183, ctor), &[176]].concat(),
    );
    let vm = b.vm();
    let mut s = vm.session(8192)?;
    let m = s
        .call_static(&mut NoHost, CALC, "map", "()Ljava/util/Map;", &[])?
        .unwrap();
    let key = s.string("control")?;
    let alias = s.string("control")?;
    let value = s.external("example/Widget", 13)?;
    let another = s.external("example/Widget", 54)?;
    let entries = s
        .call_virtual(&mut NoHost, m, "entrySet", "()Ljava/util/Set;", &[])?
        .unwrap();
    let put = "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;";
    assert_eq!(
        s.call_virtual(&mut NoHost, m, "put", put, &[key, value])?,
        Some(Null)
    );
    assert_eq!(
        s.call_virtual(&mut NoHost, m, "put", put, &[alias, another])?,
        Some(value)
    );
    assert_eq!(
        s.call_virtual(
            &mut NoHost,
            m,
            "get",
            "(Ljava/lang/Object;)Ljava/lang/Object;",
            &[key]
        )?,
        Some(another)
    );
    assert_eq!(
        s.call_virtual(&mut NoHost, entries, "size", "()I", &[])?,
        Some(I(1))
    );
    let iter = s
        .call_virtual(
            &mut NoHost,
            entries,
            "iterator",
            "()Ljava/util/Iterator;",
            &[],
        )?
        .unwrap();
    let getter = "()Ljava/lang/Object;";
    let entry = s
        .call_virtual(&mut NoHost, iter, "next", getter, &[])?
        .unwrap();
    assert_eq!(
        s.call_virtual(&mut NoHost, entry, "getKey", getter, &[])?,
        Some(key)
    );
    assert_eq!(
        s.call_virtual(&mut NoHost, entry, "getValue", getter, &[])?,
        Some(another)
    );
    assert_eq!(
        s.call_virtual(&mut NoHost, iter, "hasNext", "()Z", &[])?,
        Some(I(0))
    );
    s.call_virtual(&mut NoHost, m, "put", put, &[Null, value])?;
    assert_eq!(
        s.call_virtual(&mut NoHost, entries, "size", "()I", &[])?,
        Some(I(2))
    );
    assert!(
        s.call_virtual(&mut NoHost, iter, "next", getter, &[])
            .is_err()
    );
    Ok(())
}

#[test]
fn modified_utf8_and_illegal_descriptors() -> Result<()> {
    let mut b = Builder::main();
    let text = b.add(1, &[0, 8, 0xc0, 0x80, 0xed, 0xa0, 0xbe, 0xed, 0xb6, 0x8a]);
    let value = b.add(8, &text.to_be_bytes());
    b.method("лиса", "()Ljava/lang/String;", &[18, value as u8, 176]);
    let vm = b.vm();
    let mut s = vm.session(1024)?;
    let v = s
        .call_static(&mut NoHost, CALC, "лиса", "()Ljava/lang/String;", &[])?
        .unwrap();
    assert_eq!(s.text(v)?, "\0🦊");
    for desc in [
        "(🦊)V",
        "(Lэт/тест;)[🦊",
        "(Ljava/lang/Object;",
        "()🦊",
        "()L../Foo;",
    ] {
        let mut bad = Builder::main();
        bad.method("bad", desc, &[177]);
        assert!(Vm::new().load(&bad.finish()).is_err())
    }
    Ok(())
}
fn call(vm: &Vm, name: &str, desc: &str, args: &[Value]) -> Result<Value> {
    vm.session(4096)?
        .call_static(&mut NoHost, CALC, name, desc, args)?
        .ok_or_else(|| "missing return".into())
}

#[test]
fn arithmetic_and_category_two_operands() -> Result<()> {
    let mut b = Builder::main();
    b.method("div", "(II)I", &[26, 27, 108, 172]);
    b.method("add", "(II)I", &[26, 27, 96, 172]);
    b.method("mul", "(JJ)J", &[30, 32, 105, 173]);
    b.method("dup", "(J)J", &[30, 92, 97, 173]);
    b.method("badDup", "(J)J", &[30, 89, 173]);
    b.method("badStore", "(J)J", &[4, 60, 30, 173]);
    b.method("nanLt", "(DD)I", &[38, 40, 151, 172]);
    b.method("nanGt", "(FF)I", &[34, 35, 150, 172]);
    b.method(
        "wide",
        "(I)I",
        &[196, 132, 0, 0, 255, 1, 196, 21, 0, 0, 172],
    );
    let vm = b.vm();
    assert_eq!(
        call(&vm, "div", "(II)I", &[I(i32::MIN), I(-1)])?,
        I(i32::MIN)
    );
    assert!(call(&vm, "div", "(II)I", &[I(1), I(0)]).is_err());
    assert_eq!(
        call(&vm, "add", "(II)I", &[I(i32::MAX), I(1)])?,
        I(i32::MIN)
    );
    assert_eq!(call(&vm, "mul", "(JJ)J", &[J(i64::MAX), J(2)])?, J(-2));
    assert_eq!(call(&vm, "dup", "(J)J", &[J(12)])?, J(24));
    for name in ["badDup", "badStore"] {
        assert!(call(&vm, name, "(J)J", &[J(2)]).is_err())
    }
    assert_eq!(call(&vm, "nanLt", "(DD)I", &[D(f64::NAN), D(1.)])?, I(-1));
    assert_eq!(call(&vm, "nanGt", "(FF)I", &[F(1.), F(f32::NAN)])?, I(1));
    assert_eq!(call(&vm, "wide", "(I)I", &[I(0)])?, I(-255));
    Ok(())
}

#[test]
fn malformed_classes_and_bounded_dispatch() -> Result<()> {
    let mut b = Builder::main();
    let recur = b.member(10, b.name, "recur", "()I");
    b.method("recur", "()I", &[&ref2(184, recur)[..], &[172]].concat());
    b.method("loop", "()I", &[167, 0, 0]);
    b.method("middle", "()I", &[167, 0, 1, 3, 172]);
    b.method("outside", "()I", &[167, 255, 255, 3, 172]);
    b.method("unsupported", "()I", &[202, 3, 172]);
    b.method("badret", "()I", &[3, 176]);
    b.method("wrongType", "()I", &[1, 172]);
    b.method("badPool", "()I", &[19, 255, 255, 172]);
    b.function(9, "badStack", "()I", 0, 0, &[3, 172]);
    b.method("good", "()I", &[7, 172]);
    let bytes = b.finish();
    for cut in 0..bytes.len() {
        assert!(Vm::new().load(&bytes[..cut]).is_err(), "cut={cut}")
    }
    let mut vm = Vm::new();
    assert!(
        vm.load(&Builder::new("java/lang/Object", "x").finish())
            .is_err()
    );
    assert!(vm.load(&Builder::new("loop", "loop").finish()).is_err());
    vm.load(&bytes)?;
    assert!(vm.load(&bytes).is_err());
    assert!(vm.session(0).is_err() && vm.session(relay_vm::MAX_FUEL + 1).is_err());
    let mut run = vm.session(40)?;
    assert!(
        run.call_static(&mut NoHost, CALC, "loop", "()I", &[])
            .is_err()
    );
    assert!(run.failed());
    assert!(run.steps() <= 40);
    assert!(
        run.call_static(&mut NoHost, CALC, "good", "()I", &[])
            .is_err()
    );
    let mut run = vm.session(200)?;
    assert!(
        run.call_static(&mut NoHost, CALC, "recur", "()I", &[])
            .is_err()
    );
    assert_eq!(run.peak_depth(), relay_vm::MAX_DEPTH);
    for name in [
        "middle",
        "outside",
        "unsupported",
        "badret",
        "badPool",
        "wrongType",
        "badStack",
    ] {
        assert!(call(&vm, name, "()I", &[]).is_err(), "{name}")
    }
    assert_eq!(call(&vm, "good", "()I", &[])?, I(4));
    Ok(())
}

#[test]
fn arrays_and_handles() -> Result<()> {
    let mut b = Builder::main();
    b.method("bytes", "(II)I", &[26, 188, 8, 89, 3, 27, 84, 3, 51, 172]);
    b.method("chars", "(II)I", &[26, 188, 5, 89, 3, 27, 85, 3, 52, 172]);
    b.method("bools", "(II)I", &[26, 188, 4, 89, 3, 27, 84, 3, 51, 172]);
    b.method("badArray", "()I", &[4, 188, 9, 3, 46, 172]);
    b.method(
        "store",
        "([Ljava/lang/Object;Ljava/lang/Object;)V",
        &[42, 3, 43, 83, 177],
    );
    b.method(
        "mismatch",
        "(Ljava/lang/String;)Ljava/lang/Object;",
        &[42, 176],
    );
    let vm = b.vm();
    let mut s = vm.session(1024)?;
    assert_eq!(call(&vm, "bytes", "(II)I", &[I(1), I(255)])?, I(-1));
    assert_eq!(call(&vm, "chars", "(II)I", &[I(1), I(-1)])?, I(65535));
    assert_eq!(call(&vm, "bools", "(II)I", &[I(1), I(254)])?, I(0));
    for n in [-1, 0, relay_vm::MAX_ARRAY_LEN as i32 + 1, i32::MAX] {
        assert!(call(&vm, "bytes", "(II)I", &[I(n), I(1)]).is_err())
    }
    assert!(call(&vm, "badArray", "()I", &[]).is_err());
    let id = s.external("example/Item", 1)?;
    assert_eq!(id, s.external("example/Item", 1)?);
    assert_ne!(id, s.external("example/Item", 2)?);
    let text = s.string("x")?;
    let array = s.array("[Ljava/lang/String;", &[Null])?;
    let d = "([Ljava/lang/Object;Ljava/lang/Object;)V";
    s.call_static(&mut NoHost, CALC, "store", d, &[array, text])?;
    assert_eq!(s.elements(array)?, [text]);
    assert!(
        s.call_static(&mut NoHost, CALC, "store", d, &[array, id])
            .is_err()
    );
    let mut t = vm.session(1024)?;
    assert!(t.id(id).is_err());
    assert!(t.external("bad/../name", 7).is_err());
    assert!(
        t.call_static(
            &mut NoHost,
            CALC,
            "mismatch",
            "(Ljava/lang/String;)Ljava/lang/Object;",
            &[text]
        )
        .is_err()
    );
    let mut t = vm.session(4096)?;
    assert!(t.string(&"A".repeat(4097)).is_err());
    for i in 0..relay_vm::MAX_OBJECTS as u32 {
        t.external("example/Test", i)?;
    }
    assert!(t.external("example/Test", 65535).is_err());
    Ok(())
}

#[test]
fn runtime_dispatch_and_field_identity() -> Result<()> {
    let mut parent = Builder::new("example/Parent", "java/lang/Object");
    let root = parent.member(10, parent.parent, "<init>", "()V");
    let x = parent.member(9, parent.name, "number", "I");
    parent.field(0x11, "number", "I");
    let init = [
        &[42][..],
        &ref2(183, root),
        &[42, 27],
        &ref2(181, x),
        &[177],
    ]
    .concat();
    parent.function(1, "<init>", "(I)V", 3, 2, &init);
    parent.function(
        1,
        "get",
        "()I",
        1,
        1,
        &[&[42][..], &ref2(180, x), &[172]].concat(),
    );
    parent.function(
        1,
        "bad",
        "()V",
        2,
        1,
        &[&[42, 3][..], &ref2(181, x), &[177]].concat(),
    );
    let mut child = Builder::new(CALC, "example/Parent");
    let p = child.member(10, child.parent, "<init>", "(I)V");
    let get = child.member(10, child.parent, "get", "()I");
    let new = child.member(10, child.name, "<init>", "(I)V");
    child.function(
        1,
        "<init>",
        "(I)V",
        2,
        2,
        &[&[42, 27][..], &ref2(183, p), &[177]].concat(),
    );
    child.function(
        1,
        "get",
        "()I",
        2,
        1,
        &[&[42][..], &ref2(183, get), &[4, 96, 172]].concat(),
    );
    let make = [
        &ref2(187, child.name)[..],
        &[89, 26],
        &ref2(183, new),
        &[89, 76],
        &ref2(182, get),
        &[43],
        &ref2(182, get),
        &[96, 172],
    ]
    .concat();
    child.method("make", "(I)I", &make);
    child.method(
        "invalid",
        "()Lexample/Calc;",
        &[&ref2(187, child.name)[..], &[176]].concat(),
    );
    let mut vm = Vm::new();
    vm.load(&child.finish())?;
    vm.load(&parent.finish())?;
    assert_eq!(call(&vm, "make", "(I)I", &[I(7)])?, I(16));
    assert!(call(&vm, "invalid", "()Lexample/Calc;", &[]).is_err());
    let mut s = vm.session(4096)?;
    let a = s.construct(&mut NoHost, CALC, "(I)V", &[I(31)])?;
    let b = s.construct(&mut NoHost, CALC, "(I)V", &[I(37)])?;
    assert_ne!(a, b);
    assert_eq!(
        s.call_virtual(&mut NoHost, a, "get", "()I", &[])?,
        Some(I(32))
    );
    assert_eq!(
        s.call_virtual(&mut NoHost, b, "get", "()I", &[])?,
        Some(I(38))
    );
    assert!(s.call_virtual(&mut NoHost, b, "bad", "()V", &[]).is_err());
    Ok(())
}

#[test]
fn malformed_host_answers_and_unreachable_external_apis() -> Result<()> {
    let mut b = Builder::main();
    let host = b.class("example/Host");
    let callid = b.member(10, host, "get", "()I");
    let field = b.member(9, host, "level", "I");
    b.method("call", "()I", &[&ref2(184, callid)[..], &[172]].concat());
    b.method("field", "()I", &[&ref2(178, field)[..], &[172]].concat());
    b.method(
        "newHost",
        "()Lexample/Host;",
        &[&ref2(187, host)[..], &[176]].concat(),
    );
    let vm = b.vm();
    struct Bad(Value);
    impl Host for Bad {
        fn invoke(
            &mut self,
            _: &mut Heap,
            _: Member<'_>,
            _: Option<Value>,
            _: &[Value],
        ) -> Result<Option<Value>> {
            Ok(Some(self.0))
        }
        fn read(&mut self, _: &mut Heap, _: Member<'_>, _: Option<Value>) -> Result<Value> {
            Ok(self.0)
        }
        fn allocate(&mut self, _: &mut Heap, _: &str) -> Result<Value> {
            Ok(self.0)
        }
    }
    for (name, desc) in [
        ("call", "()I"),
        ("field", "()I"),
        ("newHost", "()Lexample/Host;"),
    ] {
        assert!(call(&vm, name, desc, &[]).is_err());
        let mut s = vm.session(200)?;
        let external = s.external("example/Host", 1)?;
        assert!(
            s.call_static(&mut Bad(external), CALC, name, desc, &[])
                .is_err()
        );
        assert!(s.failed());
    }
    Ok(())
}

#[test]
fn switches_and_wide_branch() -> Result<()> {
    let mut b = Builder::main();
    for (op, key, entries) in [
        (170, "table", vec![28_i32, 1, 2, 24, 26]),
        (171, "lookup", vec![32, 2, 1, 28, 2, 30]),
    ] {
        let mut code = vec![26, op, 0, 0];
        for i in entries {
            code.extend_from_slice(&i.to_be_bytes())
        }
        // Targets are relative to the opcode at offset 1.
        code.extend([0, 5, 172, 6, 172, 2, 172]);
        b.method(key, "(I)I", &code);
    }
    b.method("jump", "()I", &[200, 0, 0, 0, 5, 7, 172]);
    b.method("broken", "()I", &[200, 128, 0, 0, 0, 7, 172]);
    let vm = b.vm();
    for k in ["table", "lookup"] {
        for (x, y) in [(0, -1), (1, 2), (2, 3), (i32::MIN, -1), (i32::MAX, -1)] {
            assert_eq!(call(&vm, k, "(I)I", &[I(x)])?, I(y))
        }
    }
    assert_eq!(call(&vm, "jump", "()I", &[])?, I(4));
    assert!(call(&vm, "broken", "()I", &[]).is_err());
    Ok(())
}

#[test]
fn arrays_copy_overlap_and_fresh_clone() -> Result<()> {
    let mut b = Builder::main();
    let arrays = b.class("java/util/Arrays");
    let system = b.class("java/lang/System");
    let desc = b.class("[I");
    let copy = b.member(
        10,
        system,
        "arraycopy",
        "(Ljava/lang/Object;ILjava/lang/Object;II)V",
    );
    let resize = b.member(10, arrays, "copyOf", "([II)[I");
    let fill = b.member(10, arrays, "fill", "([IIII)V");
    let clone = b.member(10, desc, "clone", "()Ljava/lang/Object;");
    b.method(
        "shift",
        "([I)V",
        &[&[42, 3, 42, 4, 6][..], &ref2(184, copy), &[177]].concat(),
    );
    b.method(
        "grow",
        "([II)[I",
        &[&[42, 27][..], &ref2(184, resize), &[176]].concat(),
    );
    b.method(
        "fill",
        "([I)V",
        &[&[42, 4, 6, 8][..], &ref2(184, fill), &[177]].concat(),
    );
    b.method(
        "clone",
        "([I)Ljava/lang/Object;",
        &[&[42][..], &ref2(182, clone), &[176]].concat(),
    );
    let vm = b.vm();
    let mut s = vm.session(1024)?;
    let v = s.array("[I", &[I(1), I(2), I(3), I(4)])?;
    s.call_static(&mut NoHost, CALC, "shift", "([I)V", &[v])?;
    assert_eq!(s.elements(v)?, [I(1), I(1), I(2), I(3)]);
    let copy = s
        .call_static(&mut NoHost, CALC, "clone", "([I)Ljava/lang/Object;", &[v])?
        .unwrap();
    assert_ne!(copy, v);
    s.call_static(&mut NoHost, CALC, "fill", "([I)V", &[v])?;
    assert_eq!(s.elements(v)?, [I(1), I(5), I(5), I(3)]);
    assert_eq!(s.elements(copy)?, [I(1), I(1), I(2), I(3)]);
    let grown = s
        .call_static(&mut NoHost, CALC, "grow", "([II)[I", &[v, I(6)])?
        .unwrap();
    assert_eq!(s.elements(grown)?, [I(1), I(5), I(5), I(3), I(0), I(0)]);
    assert!(
        s.call_static(&mut NoHost, CALC, "grow", "([II)[I", &[v, I(i32::MAX)])
            .is_err()
    );
    Ok(())
}

#[test]
fn utf8_default_roundtrip_and_array_constructor() -> Result<()> {
    let mut b = Builder::main();
    let class = b.class("java/lang/String");
    let new = b.member(10, class, "<init>", "([B)V");
    b.method(
        "text",
        "([B)Ljava/lang/String;",
        &[&ref2(187, class)[..], &[89, 42], &ref2(183, new), &[176]].concat(),
    );
    let vm = b.vm();
    let mut s = vm.session(1024)?;
    let bytes = s.array(
        "[B",
        &"✨"
            .as_bytes()
            .iter()
            .map(|&b| I(b as i32))
            .collect::<Vec<_>>(),
    )?;
    let text = s
        .call_static(
            &mut NoHost,
            CALC,
            "text",
            "([B)Ljava/lang/String;",
            &[bytes],
        )?
        .unwrap();
    assert_eq!(s.text(text)?, "✨");
    let out = s
        .call_virtual(&mut NoHost, text, "getBytes", "()[B", &[])?
        .unwrap();
    assert_eq!(s.elements(out)?, s.elements(bytes)?);
    let invalid = s.array("[B", &[I(-1)])?;
    assert!(
        s.call_static(
            &mut NoHost,
            CALC,
            "text",
            "([B)Ljava/lang/String;",
            &[invalid]
        )
        .is_err()
    );
    Ok(())
}

#[test]
fn nested_guest_exceptions_use_callsite_and_order() -> Result<()> {
    let mut b = Builder::main();
    let npe = b.class("java/lang/NullPointerException");
    let arithmetic = b.class("java/lang/ArithmeticException");
    let runtime = b.class("java/lang/RuntimeException");
    let f = b.member(10, b.name, "divide", "(I)I");
    b.method("divide", "(I)I", &[4, 26, 108, 172]);
    let body = [&[26][..], &ref2(184, f), &[172, 87, 2, 172, 87, 8, 172]].concat();
    b.guarded(
        "first",
        "(I)I",
        &body,
        &[[1, 4, 5, npe], [1, 4, 8, arithmetic], [0, 4, 5, 0]],
    );
    b.guarded(
        "parent",
        "(I)I",
        &body,
        &[[0, 4, 5, runtime], [1, 4, 8, arithmetic]],
    );
    b.guarded("endExcluded", "(I)I", &body, &[[0, 1, 5, 0]]);
    b.guarded("wrongType", "(I)I", &body, &[[1, 4, 5, npe]]);
    b.guarded("malformedTarget", "(I)I", &body, &[[0, 4, 2, npe]]);
    b.guarded("emptyRange", "(I)I", &body, &[[1, 1, 5, 0]]);
    b.guarded("malformedPool", "(I)I", &body, &[[1, 4, 5, f]]);
    let vm = b.vm();
    assert_eq!(call(&vm, "first", "(I)I", &[I(1)])?, I(1));
    assert_eq!(call(&vm, "first", "(I)I", &[I(0)])?, I(5));
    assert_eq!(call(&vm, "parent", "(I)I", &[I(0)])?, I(-1));
    for name in ["endExcluded", "wrongType"] {
        let mut s = vm.session(1024)?;
        assert!(
            s.call_static(&mut NoHost, CALC, name, "(I)I", &[I(0)])
                .is_err()
        );
        assert_eq!(
            s.class_of(s.uncaught().unwrap())?,
            "java/lang/ArithmeticException"
        );
    }
    for name in ["malformedTarget", "emptyRange", "malformedPool"] {
        let mut s = vm.session(1024)?;
        assert!(
            s.call_static(&mut NoHost, CALC, name, "(I)I", &[I(1)])
                .is_err()
        );
        assert_eq!(s.steps(), 0);
        assert!(s.uncaught().is_none());
    }
    Ok(())
}

#[test]
fn catch_all_cannot_bypass_limits_or_host_policy() -> Result<()> {
    let mut b = Builder::main();
    let target = b.class("example/External");
    let denied = b.member(10, target, "read", "()I");
    b.guarded("loop", "()I", &[1, 191, 87, 167, 255, 253], &[[0, 2, 2, 0]]);
    b.guarded(
        "large",
        "(I)I",
        &[26, 188, 10, 190, 172, 87, 2, 172],
        &[[0, 4, 5, 0]],
    );
    b.guarded(
        "host",
        "()I",
        &[&ref2(184, denied)[..], &[172, 87, 4, 172]].concat(),
        &[[0, 3, 4, 0]],
    );
    b.guarded("badThrow", "()I", &[3, 191, 87, 3, 172], &[[0, 2, 2, 0]]);
    let vm = b.vm();
    let mut run = vm.session(128)?;
    assert!(
        run.call_static(&mut NoHost, CALC, "loop", "()I", &[])
            .is_err()
    );
    assert_eq!(run.steps(), 128);
    assert!(run.uncaught().is_none());
    assert_eq!(call(&vm, "large", "(I)I", &[I(-3)])?, I(-1));
    assert!(call(&vm, "large", "(I)I", &[I(20000)]).is_err());
    assert!(call(&vm, "badThrow", "()I", &[]).is_err());
    assert!(call(&vm, "host", "()I", &[]).is_err());
    struct Denied;
    impl Host for Denied {
        fn invoke(
            &mut self,
            _: &mut Heap,
            _: Member<'_>,
            _: Option<Value>,
            _: &[Value],
        ) -> Result<Option<Value>> {
            Err("guest exception java/lang/RuntimeException".into())
        }
    }
    let mut run = vm.session(128)?;
    assert!(
        run.call_static(&mut Denied, CALC, "host", "()I", &[])
            .is_err()
    );
    assert!(run.failed() && run.uncaught().is_none());
    Ok(())
}

#[test]
fn explicit_custom_exception_preserves_message() -> Result<()> {
    let mut error = Builder::new("example/Failure", "java/lang/RuntimeException");
    let ctor = error.member(10, error.parent, "<init>", "(Ljava/lang/String;)V");
    error.function(
        1,
        "<init>",
        "(Ljava/lang/String;)V",
        2,
        2,
        &[&[42, 43][..], &ref2(183, ctor), &[177]].concat(),
    );
    let mut b = Builder::main();
    let superclass = b.class("java/lang/Throwable");
    let child = b.class("example/Failure");
    let ctor = b.member(10, child, "<init>", "(Ljava/lang/String;)V");
    let getter = b.member(10, superclass, "getMessage", "()Ljava/lang/String;");
    let code = [
        &ref2(187, child)[..],
        &[89, 42],
        &ref2(183, ctor),
        &[191],
        &ref2(182, getter),
        &[176],
    ]
    .concat();
    b.guarded(
        "attempt",
        "(Ljava/lang/String;)Ljava/lang/String;",
        &code,
        &[[0, 9, 9, superclass]],
    );
    let mut vm = b.vm();
    vm.load(&error.finish())?;
    let mut s = vm.session(1024)?;
    let v = s.string("outside limits")?;
    let result = s.call_static(
        &mut NoHost,
        CALC,
        "attempt",
        "(Ljava/lang/String;)Ljava/lang/String;",
        &[v],
    )?;
    assert_eq!(result, Some(v));
    assert!(s.uncaught().is_none());
    Ok(())
}

#[test]
fn class_tokens_and_array_components() -> Result<()> {
    let vm = Builder::main().vm();
    let mut s = vm.session(1024)?;
    let text = s.string("widget")?;
    let token = s.class_literal("java/lang/String")?;
    assert_eq!(
        s.call_virtual(
            &mut NoHost,
            token,
            "isInstance",
            "(Ljava/lang/Object;)Z",
            &[text]
        )?,
        Some(I(1))
    );
    assert_eq!(
        s.call_virtual(
            &mut NoHost,
            token,
            "isInstance",
            "(Ljava/lang/Object;)Z",
            &[Null]
        )?,
        Some(I(0))
    );
    let array = s.class_literal("[Ljava/lang/String;")?;
    assert_eq!(
        s.call_virtual(
            &mut NoHost,
            array,
            "getComponentType",
            "()Ljava/lang/Class;",
            &[]
        )?,
        Some(token)
    );
    let ints = s.class_literal("[I")?;
    let primitive = s
        .call_virtual(
            &mut NoHost,
            ints,
            "getComponentType",
            "()Ljava/lang/Class;",
            &[],
        )?
        .unwrap();
    assert!(s.heap().is_primitive_type(primitive)?);
    assert_eq!(s.represented_type(primitive)?, "int");
    assert!(
        s.call_virtual(
            &mut NoHost,
            token,
            "newInstance",
            "()Ljava/lang/Object;",
            &[]
        )
        .is_err()
    );
    Ok(())
}

#[test]
fn caught_constructor_failure_does_not_expose_uninitialized_alias() -> Result<()> {
    let mut bad = Builder::new("example/Incomplete", "java/lang/Object");
    let root = bad.member(10, bad.parent, "<init>", "()V");
    bad.function(
        1,
        "<init>",
        "()V",
        1,
        1,
        &[&[42][..], &ref2(183, root), &[1, 191]].concat(),
    );
    let mut caller = Builder::main();
    let target = caller.class("example/Incomplete");
    let ctor = caller.member(10, target, "<init>", "()V");
    let code = [
        &ref2(187, target)[..],
        &[89, 75],
        &ref2(183, ctor),
        &[42, 176, 87, 42, 176],
    ]
    .concat();
    caller.guarded(
        "newInstance",
        "()Ljava/lang/Object;",
        &code,
        &[[5, 8, 10, 0]],
    );
    let mut vm = caller.vm();
    vm.load(&bad.finish())?;
    let result = call(&vm, "newInstance", "()Ljava/lang/Object;", &[]);
    assert!(result.unwrap_err().contains("failed construction"));
    Ok(())
}

#[test]
fn approved_factory_can_return_a_native_linked_set() -> Result<()> {
    let mut b = Builder::main();
    let owner = b.class("example/Factories");
    let sig = "()Ljava/util/LinkedHashSet;";
    let factory = b.member(10, owner, "newLinkedHashSet", sig);
    b.method(
        "make",
        "()Ljava/util/Set;",
        &[&ref2(184, factory)[..], &[176]].concat(),
    );
    let vm = b.vm();
    struct Factory;
    impl Host for Factory {
        fn invoke(
            &mut self,
            heap: &mut Heap,
            m: Member<'_>,
            receiver: Option<Value>,
            args: &[Value],
        ) -> Result<Option<Value>> {
            if (m.owner, m.name, m.desc, receiver, args)
                == (
                    "example/Factories",
                    "newLinkedHashSet",
                    "()Ljava/util/LinkedHashSet;",
                    None,
                    &[][..],
                )
            {
                Ok(Some(heap.new_set(true)?))
            } else {
                Err("not allowed".into())
            }
        }
    }
    let mut s = vm.session(1024)?;
    let v = s
        .call_static(&mut Factory, CALC, "make", "()Ljava/util/Set;", &[])?
        .unwrap();
    let x = s.string("key")?;
    let y = s.string("key")?;
    for (input, expected) in [(x, I(1)), (y, I(0))] {
        assert_eq!(
            s.call_virtual(&mut NoHost, v, "add", "(Ljava/lang/Object;)Z", &[input])?,
            Some(expected)
        );
    }
    assert!(s.identity_equality(x).is_err());
    let a = s.external("example/Holder", 1)?;
    let b = s.external("example/Holder", 2)?;
    s.identity_equality(a)?;
    s.identity_equality(b)?;
    for (input, expected) in [(a, I(1)), (b, I(1)), (a, I(0))] {
        assert_eq!(
            s.call_virtual(&mut NoHost, v, "add", "(Ljava/lang/Object;)Z", &[input])?,
            Some(expected)
        );
    }
    let unapproved = s.external("example/Holder", 3)?;
    assert!(
        s.call_virtual(
            &mut NoHost,
            v,
            "add",
            "(Ljava/lang/Object;)Z",
            &[unapproved]
        )
        .is_err()
    );
    Ok(())
}

// InvokeDynamic sites are constructed without Java tooling. Each test class
// exercises a single site and exactly one bootstrap descriptor.
const ALT_DESC: &str = "(Ljava/lang/invoke/MethodHandles$Lookup;Ljava/lang/String;Ljava/lang/invoke/MethodType;[Ljava/lang/Object;)Ljava/lang/invoke/CallSite;";
impl Builder {
    fn method_type(&mut self, desc: &str) -> u16 {
        let text = self.utf(desc);
        self.add(16, &text.to_be_bytes())
    }
    fn integer(&mut self, n: i32) -> u16 {
        self.add(3, &n.to_be_bytes())
    }
    fn dynamic(
        mut self,
        bootstrap_target: (&str, &str),
        call: &str,
        desc: &str,
        args: &[u16],
        before: &[u8],
        ret: u8,
    ) -> Vec<u8> {
        let (bootstrap, method) = bootstrap_target;
        let attr = self.utf("BootstrapMethods");
        let owner = self.class(bootstrap);
        let reference = self.member(10, owner, method, ALT_DESC);
        let handle = self.add(15, &ref2(6, reference));
        let mut nat = self.utf(call).to_be_bytes().to_vec();
        u16be(&mut nat, self.utf(desc));
        let signature = self.add(12, &nat);
        let mut site_data = vec![0, 0];
        u16be(&mut site_data, signature);
        let site = self.add(18, &site_data);
        self.method(
            "site",
            desc,
            &[before, &ref2(186, site), &[0, 0, ret]].concat(),
        );
        let mut bytes = self.finish();
        bytes.truncate(bytes.len() - 2);
        u16be(&mut bytes, 1);
        u16be(&mut bytes, attr);
        u32be(&mut bytes, 6 + 2 * args.len());
        u16be(&mut bytes, 1);
        u16be(&mut bytes, handle);
        u16be(&mut bytes, args.len() as u16);
        for &arg in args {
            u16be(&mut bytes, arg)
        }
        bytes
    }
}
#[test]
fn alternate_lambda_bridges_validate_types() -> Result<()> {
    let primary = "(Ljava/lang/String;)Ljava/lang/String;";
    let erased = "(Ljava/lang/Object;)Ljava/lang/Object;";
    let factory = "()Lexample/Mapper;";
    for mode in [4, 1, 7] {
        let mut b = Builder::main();
        b.method("identity", primary, &[42, 176]);
        let sam = b.method_type(primary);
        let target = b.member(10, b.name, "identity", primary);
        let handle = b.add(15, &ref2(6, target));
        let alternate = b.method_type(erased);
        let flags = b.integer(mode);
        let count = b.integer(1);
        let bytes = b.dynamic(
            ("java/lang/invoke/LambdaMetafactory", "altMetafactory"),
            "apply",
            factory,
            &[sam, handle, sam, flags, count, alternate],
            &[],
            176,
        );
        let mut vm = Vm::new();
        vm.load(&bytes)?;
        let mut s = vm.session(1024)?;
        let result = s.call_static(&mut NoHost, CALC, "site", factory, &[]);
        if mode != 4 {
            assert!(result.is_err());
            assert_eq!(s.steps(), 0);
            continue;
        }
        let f = result?.unwrap();
        let text = s.string("input")?;
        for desc in [primary, erased] {
            assert_eq!(
                s.call_virtual(&mut NoHost, f, "apply", desc, &[text])?,
                Some(text)
            );
        }
        let wrong = s.box_value("java/lang/Integer", I(3))?;
        assert!(
            s.call_virtual(&mut NoHost, f, "apply", erased, &[wrong])
                .is_err()
        );
    }
    Ok(())
}
#[test]
fn type_switch_respects_null_and_restart() -> Result<()> {
    let mut b = Builder::main();
    let text = b.class("java/lang/String");
    let number = b.class("java/lang/Number");
    let object = b.class("java/lang/Object");
    let desc = "(Ljava/lang/Object;I)I";
    let bytes = b.dynamic(
        ("java/lang/runtime/SwitchBootstraps", "typeSwitch"),
        "typeSwitch",
        desc,
        &[text, number, object],
        &[42, 27],
        172,
    );
    let mut vm = Vm::new();
    vm.load(&bytes)?;
    let mut s = vm.session(1024)?;
    let one = s.string("yes")?;
    let two = s.box_value("java/lang/Float", F(1.0))?;
    for (v, start, expected) in [
        (one, 0, 0),
        (one, 1, 2),
        (two, 0, 1),
        (Null, 0, -1),
        (two, 3, 3),
    ] {
        assert_eq!(
            s.call_static(&mut NoHost, CALC, "site", desc, &[v, I(start)])?,
            Some(I(expected))
        );
    }
    assert!(
        s.call_static(&mut NoHost, CALC, "site", desc, &[one, I(4)])
            .is_err()
    );
    assert_eq!(
        s.class_of(s.uncaught().unwrap())?,
        "java/lang/IndexOutOfBoundsException"
    );
    Ok(())
}

#[test]
fn enum_switch_requires_approved_enum_binding() -> Result<()> {
    let mut b = Builder::main();
    let a = b.utf("START");
    let a = b.add(8, &a.to_be_bytes());
    let z = b.utf("END");
    let z = b.add(8, &z.to_be_bytes());
    let desc = "(Lexample/Phase;I)I";
    let bytes = b.dynamic(
        ("java/lang/runtime/SwitchBootstraps", "enumSwitch"),
        "enumSwitch",
        desc,
        &[a, z],
        &[42, 27],
        172,
    );
    let mut vm = Vm::new();
    vm.load(&bytes)?;
    let mut s = vm.session(1024)?;
    struct Enum;
    impl Host for Enum {
        fn is_instance(&self, h: &Heap, v: Value, owner: &str) -> bool {
            h.class_of(v).is_ok_and(|n| n == "example/Phase") && owner == "java/lang/Enum"
        }
        fn invoke(
            &mut self,
            h: &mut Heap,
            m: Member<'_>,
            recv: Option<Value>,
            args: &[Value],
        ) -> Result<Option<Value>> {
            if (m.owner, m.name, m.desc) == ("example/Phase", "name", "()Ljava/lang/String;")
                && args.is_empty()
                && h.id(recv.ok_or("enum receiver")?)? == 3
            {
                Ok(Some(h.string("END")?))
            } else {
                Err("not allowed".into())
            }
        }
    }
    let phase = s.external("example/Phase", 3)?;
    for (from, expected) in [(0, 1), (1, 1), (2, 2)] {
        assert_eq!(
            s.call_static(&mut Enum, CALC, "site", desc, &[phase, I(from)])?,
            Some(I(expected))
        );
    }
    assert!(
        s.call_static(&mut NoHost, CALC, "site", desc, &[phase, I(0)])
            .is_err()
    );
    Ok(())
}

#[test]
fn isolated_static_fields_are_explicit_and_session_local() -> Result<()> {
    let mut b = Builder::main();
    b.field(9, "counter", "I");
    b.field(0x19, "limit", "I");
    let counter = b.member(9, b.name, "counter", "I");
    let limit = b.member(9, b.name, "limit", "I");
    b.function(
        8,
        "<clinit>",
        "()V",
        1,
        0,
        &[&[7][..], &ref2(179, limit), &[177]].concat(),
    );
    b.method(
        "step",
        "()I",
        &[
            &ref2(178, counter)[..],
            &[4, 96, 89],
            &ref2(179, counter),
            &[172],
        ]
        .concat(),
    );
    b.method(
        "tamper",
        "()V",
        &[&[4][..], &ref2(179, limit), &[177]].concat(),
    );
    let vm = b.vm();
    let mut a = vm.session(1024)?;
    let mut b = vm.session(1024)?;
    assert!(a.local_static(CALC, "counter", "I").is_err());
    a.initialize_local(&mut NoHost, CALC)?;
    b.initialize_local(&mut NoHost, CALC)?;
    for expected in [I(1), I(2)] {
        assert_eq!(
            a.call_static(&mut NoHost, CALC, "step", "()I", &[])?,
            Some(expected)
        )
    }
    assert_eq!(a.local_static(CALC, "counter", "I")?, I(2));
    assert_eq!(b.local_static(CALC, "counter", "I")?, I(0));
    assert_eq!(b.local_static(CALC, "limit", "I")?, I(4));
    assert!(
        a.call_static(&mut NoHost, CALC, "tamper", "()V", &[])
            .is_err()
    );
    assert!(a.local_static(CALC, "counter", "I").is_err());
    let mut other = vm.session(1024)?;
    assert!(
        other
            .call_static(&mut NoHost, CALC, "step", "()I", &[])
            .unwrap_err()
            .contains("unbound read")
    );
    Ok(())
}
#[test]
fn old_host_static_ownership_is_not_silently_replaced() -> Result<()> {
    let mut b = Builder::main();
    b.field(9, "tag", "I");
    let field = b.member(9, b.name, "tag", "I");
    b.method("tag", "()I", &[&ref2(178, field)[..], &[172]].concat());
    let vm = b.vm();
    struct Reader;
    impl Host for Reader {
        fn read(&mut self, _: &mut Heap, m: Member<'_>, _: Option<Value>) -> Result<Value> {
            if (m.owner, m.name, m.desc) == (CALC, "tag", "I") {
                Ok(I(17))
            } else {
                Err("denied".into())
            }
        }
    }
    let mut host = Reader;
    let mut s = vm.session(1024)?;
    assert_eq!(
        s.call_static(&mut host, CALC, "tag", "()I", &[])?,
        Some(I(17))
    );
    assert!(s.initialize_local(&mut host, CALC).is_err());
    let mut t = vm.session(1024)?;
    t.initialize_local(&mut host, CALC)?;
    assert_eq!(
        t.call_static(&mut host, CALC, "tag", "()I", &[])?,
        Some(I(0))
    );
    Ok(())
}

#[test]
fn isolated_monitors_are_balanced_across_calls_and_exceptions() -> Result<()> {
    let mut b = Builder::main();
    let obj = b.class("java/lang/Object");
    let ctor = b.member(10, obj, "<init>", "()V");
    let sig = "(Ljava/lang/Object;)I";
    let mut code = ref2(187, obj).to_vec();
    code.push(89);
    code.extend_from_slice(&ref2(183, ctor));
    code.push(176);
    b.method("lock", "()Ljava/lang/Object;", &code);
    b.method("twice", sig, &[42, 194, 42, 194, 42, 195, 42, 195, 8, 172]);
    b.guarded(
        "cleanup",
        sig,
        &[
            42, 194, 4, 3, 108, 87, 42, 195, 3, 172, 76, 42, 195, 43, 191, 87, 8, 172,
        ],
        &[[2, 6, 10, 0], [10, 15, 15, 0]],
    );
    let npe = b.class("java/lang/NullPointerException");
    b.guarded(
        "nullLock",
        sig,
        &[42, 194, 42, 195, 3, 172, 87, 4, 172],
        &[[0, 2, 6, npe]],
    );
    b.method("leak", sig, &[42, 194, 4, 172]);
    b.method("throwLeak", sig, &[42, 194, 4, 3, 108, 172]);
    b.method("unlock", sig, &[42, 195, 4, 172]);
    b.method("overflow", sig, &[42, 194, 167, 255, 254]);
    b.function(0x29, "sync", "()I", 1, 0, &[7, 172]);
    b.function(0x21, "instanceSync", "()I", 1, 1, &[5, 172]);
    let mut vm = Vm::new();
    let owner = vm.load(&b.finish())?;
    let mut s = vm.session(2048)?;
    let v = s
        .call_static(&mut NoHost, &owner, "lock", "()Ljava/lang/Object;", &[])?
        .unwrap();
    assert_eq!(s.class_of(v)?, "java/lang/Object");
    for name in ["twice", "cleanup"] {
        assert_eq!(
            s.call_static(&mut NoHost, &owner, name, sig, &[v])?,
            Some(I(5))
        );
    }
    assert_eq!(
        s.call_static(&mut NoHost, &owner, "nullLock", sig, &[Null])?,
        Some(I(1))
    );
    s.initialize_local(&mut NoHost, &owner)?;
    assert_eq!(
        s.call_static(&mut NoHost, &owner, "sync", "()I", &[])?,
        Some(I(4))
    );
    let o = s.attach(&owner)?;
    assert_eq!(
        s.call_virtual(&mut NoHost, o, "instanceSync", "()I", &[])?,
        Some(I(2))
    );
    for name in ["leak", "unlock", "throwLeak", "overflow", "twice", "sync"] {
        let mut s = vm.session(2048)?;
        let result = if name == "sync" {
            s.call_static(&mut NoHost, &owner, name, "()I", &[])
        } else {
            let v = if name == "twice" {
                s.external("example/Lock", 4)?
            } else {
                s.attach(&owner)?
            };
            s.call_static(&mut NoHost, &owner, name, sig, &[v])
        };
        let reason = result.unwrap_err();
        assert!(reason.contains("monitor"), "{name}: {reason}");
        assert_eq!(s.uncaught(), None);
        assert!(s.failed());
    }
    Ok(())
}

#[test]
fn literal_split_limits_utf16_search_and_array_length() -> Result<()> {
    let mut b = Builder::main();
    let array = b.class("java/lang/reflect/Array");
    let len = b.member(10, array, "getLength", "(Ljava/lang/Object;)I");
    let mut code = vec![42];
    code.extend_from_slice(&ref2(184, len));
    code.push(172);
    b.method("size", "(Ljava/lang/Object;)I", &code);
    let mut vm = Vm::new();
    let owner = vm.load(&b.finish())?;
    let mut s = vm.session(8192)?;
    let c = s.class_literal(&owner)?;
    assert_eq!(
        s.call_virtual(&mut NoHost, c, "desiredAssertionStatus", "()Z", &[])?,
        Some(I(0))
    );
    let src = s.string("a.bb...")?;
    let dot = s.string(r"\.")?;
    let quoted = s.string(r"\Q.\E")?;
    let desc = "(Ljava/lang/String;I)[Ljava/lang/String;";
    for (limit, want) in [
        (0, vec!["a", "bb"]),
        (1, vec!["a.bb..."]),
        (2, vec!["a", "bb..."]),
        (-1, vec!["a", "bb", "", "", ""]),
    ] {
        for p in [dot, quoted] {
            let pieces = s
                .call_virtual(&mut NoHost, src, "split", desc, &[p, I(limit)])?
                .unwrap();
            let strings = s
                .elements(pieces)?
                .iter()
                .map(|x| s.text(*x))
                .collect::<Result<Vec<_>>>()?;
            assert_eq!(strings, want);
            if limit == 1 {
                assert_eq!(s.elements(pieces)?, &[src]);
            }
            assert_eq!(
                s.call_static(
                    &mut NoHost,
                    &owner,
                    "size",
                    "(Ljava/lang/Object;)I",
                    &[pieces]
                )?,
                Some(I(want.len() as i32))
            );
        }
    }
    let text = s.string("a\u{1f6e0}.a\u{1f6e0}")?;
    for (method, code, start, want) in [
        ("indexOf", 0x1f6e0, 2, 5),
        ("lastIndexOf", 0x1f6e0, 4, 1),
        ("lastIndexOf", 0x1f6e0, -1, -1),
        ("indexOf", 0xd83d, -1, 1),
    ] {
        assert_eq!(
            s.call_virtual(&mut NoHost, text, method, "(II)I", &[I(code), I(start)])?,
            Some(I(want))
        );
    }
    let empty = s.string("")?;
    let result = s
        .call_virtual(&mut NoHost, empty, "split", desc, &[dot, I(0)])?
        .unwrap();
    assert_eq!(s.elements(result)?, &[empty]);
    let regex = s.string("(a+)+")?;
    assert!(
        s.call_virtual(&mut NoHost, text, "split", desc, &[regex, I(0)])
            .is_err()
    );
    Ok(())
}

#[test]
fn lazy_streams_are_single_use_and_short_circuit() -> Result<()> {
    struct Visit {
        seen: Vec<i32>,
    }
    impl Host for Visit {
        fn invoke(
            &mut self,
            h: &mut Heap,
            m: Member<'_>,
            r: Option<Value>,
            a: &[Value],
        ) -> Result<Option<Value>> {
            let [value] = a else {
                return Err("arity".into());
            };
            let n = h.unbox(*value)?.int()?;
            self.seen.push(n);
            match (m.owner, m.name, h.id(r.unwrap())?) {
                ("java/util/function/Predicate", "test", 1) => Ok(Some(I((n % 2 == 0) as i32))),
                ("java/util/function/Function", "apply", 2) => Ok(Some(*value)),
                _ => Err("unbound test".into()),
            }
        }
    }
    let vm = Vm::new();
    let mut s = vm.session(8192)?;
    let mut h = Visit { seen: vec![] };
    let list = s.new_list()?;
    let predicate = s.external("java/util/function/Predicate", 1)?;
    let map = s.external("java/util/function/Function", 2)?;
    for n in 1..=8 {
        let v = s.box_value("java/lang/Integer", I(n))?;
        s.call_virtual(&mut NoHost, list, "add", "(Ljava/lang/Object;)Z", &[v])?;
    }
    let stream = s
        .call_virtual(&mut h, list, "stream", "()Ljava/util/stream/Stream;", &[])?
        .unwrap();
    let stage = s
        .call_virtual(
            &mut h,
            stream,
            "filter",
            "(Ljava/util/function/Predicate;)Ljava/util/stream/Stream;",
            &[predicate],
        )?
        .unwrap();
    let stage = s
        .call_virtual(
            &mut h,
            stage,
            "skip",
            "(J)Ljava/util/stream/Stream;",
            &[J(1)],
        )?
        .unwrap();
    let stage = s
        .call_virtual(
            &mut h,
            stage,
            "map",
            "(Ljava/util/function/Function;)Ljava/util/stream/Stream;",
            &[map],
        )?
        .unwrap();
    assert!(h.seen.is_empty());
    let first = s
        .call_virtual(&mut h, stage, "findFirst", "()Ljava/util/Optional;", &[])?
        .unwrap();
    assert_eq!(h.seen, [1, 2, 3, 4, 4]);
    assert_eq!(s.unbox(s.optional_value(first)?)?, I(4));
    let yes = s
        .call_virtual(
            &mut h,
            first,
            "orElseGet",
            "(Ljava/util/function/Supplier;)Ljava/lang/Object;",
            &[Null],
        )?
        .unwrap();
    assert_eq!(s.unbox(yes)?, I(4));
    let empty = s.optional(Null)?;
    assert_eq!(empty, s.optional(Null)?);
    let no = s.call_virtual(
        &mut h,
        empty,
        "map",
        "(Ljava/util/function/Function;)Ljava/util/Optional;",
        &[map],
    )?;
    assert_eq!(no, Some(empty));
    assert_eq!(h.seen, [1, 2, 3, 4, 4]);
    assert!(s.call_virtual(&mut h, stream, "count", "()J", &[]).is_err());
    assert_eq!(
        s.class_of(s.uncaught().unwrap())?,
        "java/lang/IllegalStateException"
    );
    Ok(())
}

#[test]
fn fixed_list_aliases_its_array_and_iterators_remove_once() -> Result<()> {
    let mut b = Builder::main();
    let arrays = b.class("java/util/Arrays");
    let desc = "([Ljava/lang/Object;)Ljava/util/List;";
    let factory = b.member(10, arrays, "asList", desc);
    let mut code = vec![42];
    code.extend_from_slice(&ref2(184, factory));
    code.push(176);
    b.method("view", desc, &code);
    let mut vm = Vm::new();
    let c = vm.load(&b.finish())?;
    let mut s = vm.session(2048)?;
    let a = s.string("a")?;
    let b = s.string("b")?;
    let array = s.array("[Ljava/lang/String;", &[a, b])?;
    let fixed = s
        .call_static(&mut NoHost, &c, "view", desc, &[array])?
        .unwrap();
    assert_eq!(
        s.call_virtual(
            &mut NoHost,
            fixed,
            "set",
            "(ILjava/lang/Object;)Ljava/lang/Object;",
            &[I(0), b]
        )?,
        Some(a)
    );
    assert_eq!(s.elements(array)?, [b, b]);
    let list = s.new_list()?;
    s.call_virtual(
        &mut NoHost,
        list,
        "addAll",
        "(Ljava/util/Collection;)Z",
        &[fixed],
    )?;
    let it = s
        .call_virtual(&mut NoHost, list, "iterator", "()Ljava/util/Iterator;", &[])?
        .unwrap();
    assert_eq!(
        s.call_virtual(&mut NoHost, it, "next", "()Ljava/lang/Object;", &[])?,
        Some(b)
    );
    s.call_virtual(&mut NoHost, it, "remove", "()V", &[])?;
    assert_eq!(s.list(list)?, [b]);
    assert!(
        s.call_virtual(&mut NoHost, it, "remove", "()V", &[])
            .is_err()
    );
    assert_eq!(
        s.class_of(s.uncaught().unwrap())?,
        "java/lang/IllegalStateException"
    );
    Ok(())
}

#[test]
fn array_deque_handles_both_ends_and_checks_iterator_versions() -> Result<()> {
    let mut b = Builder::main();
    let deque = b.class("java/util/ArrayDeque");
    let ctor = b.member(10, deque, "<init>", "()V");
    let mut code = ref2(187, deque).to_vec();
    code.push(89);
    code.extend_from_slice(&ref2(183, ctor));
    code.push(176);
    b.method("create", "()Ljava/util/Deque;", &code);
    let mut vm = Vm::new();
    let c = vm.load(&b.finish())?;
    for terminal in ["null", "empty", "iterator"] {
        let mut s = vm.session(2048)?;
        let q = s
            .call_static(&mut NoHost, &c, "create", "()Ljava/util/Deque;", &[])?
            .unwrap();
        let a = s.string("a")?;
        let b = s.string("b")?;
        let offer = "(Ljava/lang/Object;)Z";
        let get = "()Ljava/lang/Object;";
        assert_eq!(
            s.call_virtual(&mut NoHost, q, "poll", get, &[])?,
            Some(Null)
        );
        assert_eq!(
            s.call_virtual(&mut NoHost, q, "offerLast", offer, &[b])?,
            Some(I(1))
        );
        assert_eq!(
            s.call_virtual(&mut NoHost, q, "offerFirst", offer, &[a])?,
            Some(I(1))
        );
        assert_eq!(
            s.call_virtual(&mut NoHost, q, "peekFirst", get, &[])?,
            Some(a)
        );
        let iter = s
            .call_virtual(&mut NoHost, q, "iterator", "()Ljava/util/Iterator;", &[])?
            .unwrap();
        assert_eq!(
            s.call_virtual(&mut NoHost, iter, "next", get, &[])?,
            Some(a)
        );
        s.call_virtual(&mut NoHost, iter, "remove", "()V", &[])?;
        assert_eq!(
            s.call_virtual(&mut NoHost, q, "pollLast", get, &[])?,
            Some(b)
        );
        match terminal {
            "null" => {
                assert!(
                    s.call_virtual(&mut NoHost, q, "add", offer, &[Null])
                        .is_err()
                );
                assert_eq!(
                    s.class_of(s.uncaught().unwrap())?,
                    "java/lang/NullPointerException"
                );
            }
            "empty" => {
                assert!(s.call_virtual(&mut NoHost, q, "pop", get, &[]).is_err());
                assert_eq!(
                    s.class_of(s.uncaught().unwrap())?,
                    "java/util/NoSuchElementException"
                );
            }
            _ => {
                assert!(
                    s.call_virtual(&mut NoHost, iter, "hasNext", "()Z", &[])
                        .is_err()
                );
                assert_eq!(s.uncaught(), None);
            }
        }
        assert!(s.failed());
    }
    Ok(())
}

#[test]
fn primitive_sort_orders_nan_and_preserves_a_subrange() -> Result<()> {
    let mut b = Builder::main();
    let arrays = b.class("java/util/Arrays");
    let all = b.member(10, arrays, "sort", "([D)V");
    let part = b.member(10, arrays, "sort", "([III)V");
    let mut code = vec![42];
    code.extend_from_slice(&ref2(184, all));
    code.push(177);
    b.method("all", "([D)V", &code);
    let mut code = vec![42, 27, 28];
    code.extend_from_slice(&ref2(184, part));
    code.push(177);
    b.method("part", "([III)V", &code);
    let mut vm = Vm::new();
    let owner = vm.load(&b.finish())?;
    let mut s = vm.session(2048)?;
    let v = s.array(
        "[D",
        &[
            D(-f64::NAN),
            D(0.0),
            D(33.),
            D(-0.0),
            D(f64::NEG_INFINITY),
            D(f64::NAN),
        ],
    )?;
    s.call_static(&mut NoHost, &owner, "all", "([D)V", &[v])?;
    let a = s.elements(v)?;
    assert_eq!(a[0], D(f64::NEG_INFINITY));
    assert_eq!(a[1].double()?.to_bits(), (-0.0f64).to_bits());
    assert_eq!(a[2].double()?.to_bits(), 0);
    assert_eq!(a[3], D(33.));
    assert!(a[4].double()?.is_nan() && a[5].double()?.is_nan());
    let v = s.array("[I", &[I(9), I(5), I(8), I(3), I(0)])?;
    s.call_static(&mut NoHost, &owner, "part", "([III)V", &[v, I(1), I(4)])?;
    assert_eq!(s.elements(v)?, [I(9), I(3), I(5), I(8), I(0)]);
    assert!(
        s.call_static(&mut NoHost, &owner, "part", "([III)V", &[v, I(1), I(6)])
            .is_err()
    );
    assert_eq!(
        s.class_of(s.uncaught().unwrap())?,
        "java/lang/ArrayIndexOutOfBoundsException"
    );
    Ok(())
}

#[test]
fn integer_stream_terminals_are_lazy_and_single_use() -> Result<()> {
    struct Key(usize);
    impl Host for Key {
        fn invoke(
            &mut self,
            h: &mut Heap,
            m: Member<'_>,
            v: Option<Value>,
            items: &[Value],
        ) -> Result<Option<Value>> {
            assert_eq!(m.name, "applyAsInt");
            assert_eq!(h.id(v.unwrap())?, 11);
            self.0 += 1;
            Ok(Some(h.unbox(items[0])?))
        }
    }
    let vm = Vm::new();
    let mut s = vm.session(8192)?;
    let list = s.new_list()?;
    let f = s.external("java/util/function/ToIntFunction", 11)?;
    let mut host = Key(0);
    let stream_desc = "(Ljava/util/function/ToIntFunction;)Ljava/util/stream/IntStream;";
    for (name, expected) in [
        ("min", None),
        ("max", Some(i32::MAX)),
        ("min", Some(-1)),
        ("sum", Some(i32::MIN)),
        ("count", Some(3)),
    ] {
        if expected.is_some() && s.list(list)?.is_empty() {
            for n in [i32::MAX, 2, -1] {
                let v = s.box_value("java/lang/Integer", I(n))?;
                s.call_virtual(&mut NoHost, list, "add", "(Ljava/lang/Object;)Z", &[v])?;
            }
        }
        let before = host.0;
        let stream = s
            .call_virtual(
                &mut host,
                list,
                "stream",
                "()Ljava/util/stream/Stream;",
                &[],
            )?
            .unwrap();
        let ints = s
            .call_virtual(&mut host, stream, "mapToInt", stream_desc, &[f])?
            .unwrap();
        assert_eq!(host.0, before);
        if name == "sum" {
            assert_eq!(
                s.call_virtual(&mut host, ints, name, "()I", &[])?,
                expected.map(I)
            );
        } else if name == "count" {
            assert_eq!(
                s.call_virtual(&mut host, ints, name, "()J", &[])?,
                Some(J(3))
            );
        } else {
            let result = s
                .call_virtual(&mut host, ints, name, "()Ljava/util/OptionalInt;", &[])?
                .unwrap();
            let v = s.call_virtual(&mut host, result, "orElse", "(I)I", &[I(17)])?;
            assert_eq!(v, Some(I(expected.unwrap_or(17))));
        }
        assert_eq!(
            host.0 - before,
            if name == "count" {
                0
            } else {
                s.list(list)?.len()
            }
        );
    }
    Ok(())
}

#[test]
fn comparing_double_is_lazy_stable_and_orders_nan_last() -> Result<()> {
    struct Distance {
        calls: usize,
        fail: bool,
    }
    impl Host for Distance {
        fn invoke(
            &mut self,
            h: &mut Heap,
            m: Member<'_>,
            r: Option<Value>,
            a: &[Value],
        ) -> Result<Option<Value>> {
            assert_eq!(m.name, "applyAsDouble");
            assert_eq!(h.id(r.unwrap())?, 41);
            let distances = [3.0, 1.0, 1.0, f64::NAN, -0.0, 0.0, -f64::NAN];
            self.calls += 1;
            if self.fail && self.calls == 2 {
                return Err("denied distance source".into());
            }
            Ok(Some(D(distances[h.id(a[0])? as usize])))
        }
    }
    let mut b = Builder::main();
    let cmp = b.class("java/util/Comparator");
    let desc = "(Ljava/util/function/ToDoubleFunction;)Ljava/util/Comparator;";
    let factory = b.member(11, cmp, "comparingDouble", desc);
    let mut code = vec![42];
    code.extend_from_slice(&ref2(184, factory));
    code.push(176);
    b.method("distance", desc, &code);
    let mut vm = Vm::new();
    let c = vm.load(&b.finish())?;
    for (n, want, fail) in [
        (3u32, vec![1, 2, 0], false),
        (7, vec![4, 5, 1, 2, 0, 3, 6], false),
        (3, vec![], true),
    ] {
        let mut h = Distance { calls: 0, fail };
        let mut s = vm.session(8192)?;
        let function = s.external("java/util/function/ToDoubleFunction", 41)?;
        let order = s
            .call_static(&mut NoHost, &c, "distance", desc, &[function])?
            .unwrap();
        let list = s.new_list()?;
        for i in 0..n {
            let item = s.external("example/Entry", i)?;
            s.call_virtual(&mut NoHost, list, "add", "(Ljava/lang/Object;)Z", &[item])?;
        }
        let stream = s
            .call_virtual(&mut h, list, "stream", "()Ljava/util/stream/Stream;", &[])?
            .unwrap();
        let sorted = s
            .call_virtual(
                &mut h,
                stream,
                "sorted",
                "(Ljava/util/Comparator;)Ljava/util/stream/Stream;",
                &[order],
            )?
            .unwrap();
        assert_eq!(h.calls, 0);
        let out = s.call_virtual(&mut h, sorted, "toList", "()Ljava/util/List;", &[]);
        if fail {
            assert!(out.unwrap_err().contains("denied distance source"));
            assert_eq!(h.calls, 2);
            assert!(s.failed());
            continue;
        }
        let result = out?.unwrap();
        let values =
            |x: Value| -> Result<Vec<u32>> { s.list(x)?.iter().map(|v| s.id(*v)).collect() };
        assert_eq!(values(result)?, want);
        assert_eq!(values(list)?, (0..n).collect::<Vec<_>>());
    }
    Ok(())
}

#[test]
fn approved_lazy_initializers_preserve_cycles_and_do_not_scan_unused_classes() -> Result<()> {
    // A.x=2; A.x=B.y+1; B.y=A.x+3. This cycle is legal for one thread.
    let mut a = Builder::new("init/A", "java/lang/Object");
    let b_type = a.class("init/B");
    let x = a.member(9, a.name, "x", "I");
    let y = a.member(9, b_type, "y", "I");
    a.field(0x0009, "x", "I");
    let mut code = vec![5];
    code.extend_from_slice(&ref2(179, x));
    code.extend_from_slice(&ref2(178, y));
    code.extend_from_slice(&[4, 96]);
    code.extend_from_slice(&ref2(179, x));
    code.push(177);
    a.function(8, "<clinit>", "()V", 3, 0, &code);
    let mut read = ref2(178, x).to_vec();
    read.push(172);
    a.method("read", "()I", &read);
    let mut b = Builder::new("init/B", "java/lang/Object");
    b.field(0x0009, "y", "I");
    let a_type = b.class("init/A");
    let x = b.member(9, a_type, "x", "I");
    let y = b.member(9, b.name, "y", "I");
    let mut code = ref2(178, x).to_vec();
    code.extend_from_slice(&[6, 96]);
    code.extend_from_slice(&ref2(179, y));
    code.push(177);
    b.function(8, "<clinit>", "()V", 2, 0, &code);
    let mut poison = Builder::new("init/Unused", "java/lang/Object");
    poison.function(8, "<clinit>", "()V", 2, 0, &[4, 3, 108, 87, 177]);
    let mut outer = Builder::main();
    let target = outer.class("init/Unused");
    let invoke = outer.member(10, target, "trigger", "()I");
    poison.method("trigger", "()I", &[3, 172]);
    let mut code = ref2(184, invoke).to_vec();
    code.extend_from_slice(&[172, 87, 4, 172]);
    outer.guarded("bypass", "()I", &code, &[[0, 3, 4, 0]]);
    let mut vm = Vm::new();
    let a = vm.load(&a.finish())?;
    let b = vm.load(&b.finish())?;
    let poison = vm.load(&poison.finish())?;
    let outer = vm.load(&outer.finish())?;
    let mut denied = vm.session(1024)?;
    assert!(
        denied
            .call_static(&mut NoHost, &a, "read", "()I", &[])
            .is_err()
    );
    let mut only_a = vm.session(1024)?;
    only_a.allow_initializers(&[&a])?;
    assert!(
        only_a
            .call_static(&mut NoHost, &a, "read", "()I", &[])
            .is_err()
    );
    let mut s = vm.session(1024)?;
    s.allow_initializers(&[&a, &b, &poison])?;
    assert_eq!(s.steps(), 0);
    assert_eq!(
        s.call_static(&mut NoHost, &a, "read", "()I", &[])?,
        Some(I(6))
    );
    assert_eq!(s.local_static(&b, "y", "I")?, I(5));
    let calls = s.calls();
    assert_eq!(
        s.call_static(&mut NoHost, &a, "read", "()I", &[])?,
        Some(I(6))
    );
    assert_eq!(s.calls(), calls + 1);
    let failure = s
        .call_static(&mut NoHost, &outer, "bypass", "()I", &[])
        .unwrap_err();
    assert!(failure.contains("initializer failed"));
    assert!(s.failed());
    assert_eq!(s.uncaught(), None);
    let mut unknown = vm.session(1024)?;
    assert!(unknown.allow_initializers(&["java/lang/System"]).is_err());
    Ok(())
}

#[test]
fn lazy_active_use_orders_superclass_and_default_interface() -> Result<()> {
    #[derive(Default)]
    struct Trace(Vec<i32>);
    impl Host for Trace {
        fn invoke(
            &mut self,
            _: &mut Heap,
            m: Member<'_>,
            r: Option<Value>,
            a: &[Value],
        ) -> Result<Option<Value>> {
            if (m.owner, m.name, m.desc, r) != ("init/Log", "append", "(I)V", None) {
                return Err("unexpected call".into());
            }
            self.0.push(a[0].int()?);
            Ok(None)
        }
    }
    fn with_trace(name: &str, parent: &str, value: u8) -> Builder {
        let mut b = Builder::new(name, parent);
        let log = b.class("init/Log");
        let append = b.member(10, log, "append", "(I)V");
        let mut code = vec![value + 3];
        code.extend_from_slice(&ref2(184, append));
        code.push(177);
        b.function(8, "<clinit>", "()V", 1, 0, &code);
        b
    }
    let base = with_trace("init/Base", "java/lang/Object", 1);
    let mut iface = with_trace("init/Default", "java/lang/Object", 2);
    iface.function(1, "defaultMethod", "()V", 0, 1, &[177]);
    let off = 10 + iface.symbols.len();
    let mut bytes = iface.finish();
    bytes[off..off + 2].copy_from_slice(&0x0601u16.to_be_bytes());
    let mut child = with_trace("init/Child", "init/Base", 3);
    child.function(0x29, "run", "()I", 1, 0, &[7, 172]);
    let interface = child.class("init/Default");
    let offset = 10 + child.symbols.len() + 6;
    let mut class = child.finish();
    class[offset..offset + 2].copy_from_slice(&1u16.to_be_bytes());
    class.splice(offset + 2..offset + 2, interface.to_be_bytes());
    let mut vm = Vm::new();
    let base = vm.load(&base.finish())?;
    let iface = vm.load(&bytes)?;
    let owner = vm.load(&class)?;
    let mut host = Trace::default();
    let mut s = vm.session(1024)?;
    s.allow_initializers(&[&owner, &base, &iface])?;
    for _ in 0..2 {
        assert_eq!(
            s.call_static(&mut host, &owner, "run", "()I", &[])?,
            Some(I(4))
        );
    }
    assert_eq!(host.0, [1, 2, 3]);
    assert!(s.allow_initializers(&[&owner]).is_err());
    Ok(())
}

fn static_factory(b: &mut Builder, name: &str, owner: &str) {
    let class = b.class(owner);
    let ctor = b.member(10, class, "<init>", "()V");
    b.method(
        name,
        "()Ljava/lang/Object;",
        &[&ref2(187, class)[..], &[89], &ref2(183, ctor), &[176]].concat(),
    );
}

#[test]
fn local_atomics_preserve_reference_identity_and_overflow() -> Result<()> {
    let mut b = Builder::main();
    for (name, kind) in [
        ("i", "AtomicInteger"),
        ("j", "AtomicLong"),
        ("z", "AtomicBoolean"),
        ("r", "AtomicReference"),
    ] {
        static_factory(&mut b, name, &format!("java/util/concurrent/atomic/{kind}"));
    }
    let vm = b.vm();
    let mut s = vm.session(8192)?;
    let mut create = |name| -> Result<Value> {
        Ok(
            s.call_static(&mut NoHost, CALC, name, "()Ljava/lang/Object;", &[])?
                .unwrap(),
        )
    };
    let (i, j, z, r) = (create("i")?, create("j")?, create("z")?, create("r")?);
    s.call_virtual(&mut NoHost, i, "set", "(I)V", &[I(i32::MAX)])?;
    assert_eq!(
        s.call_virtual(&mut NoHost, i, "getAndIncrement", "()I", &[])?,
        Some(I(i32::MAX))
    );
    assert_eq!(
        s.call_virtual(&mut NoHost, i, "get", "()I", &[])?,
        Some(I(i32::MIN))
    );
    assert_eq!(
        s.call_virtual(&mut NoHost, i, "decrementAndGet", "()I", &[])?,
        Some(I(i32::MAX))
    );
    assert_eq!(
        s.call_virtual(&mut NoHost, i, "longValue", "()J", &[])?,
        Some(J(i32::MAX as i64))
    );
    assert_eq!(
        s.call_virtual(&mut NoHost, j, "getAndAdd", "(J)J", &[J(i64::MAX)])?,
        Some(J(0))
    );
    assert_eq!(
        s.call_virtual(&mut NoHost, j, "incrementAndGet", "()J", &[])?,
        Some(J(i64::MIN))
    );
    assert_eq!(
        s.call_virtual(
            &mut NoHost,
            j,
            "compareAndExchange",
            "(JJ)J",
            &[J(i64::MIN), J(2)]
        )?,
        Some(J(i64::MIN))
    );
    assert_eq!(
        s.call_virtual(&mut NoHost, j, "get", "()J", &[])?,
        Some(J(2))
    );
    for expected in [I(1), I(0)] {
        assert_eq!(
            s.call_virtual(&mut NoHost, z, "compareAndSet", "(ZZ)Z", &[I(0), I(1)])?,
            Some(expected)
        );
    }
    let text = s
        .call_virtual(&mut NoHost, z, "toString", "()Ljava/lang/String;", &[])?
        .unwrap();
    assert_eq!(s.text(text)?, "true");
    let key = s.uuid(0x1234)?;
    let alias = s.uuid(0x1234)?;
    let cas = "(Ljava/lang/Object;Ljava/lang/Object;)Z";
    for (from, to, expected) in [(Null, key, 1), (alias, j, 0), (key, j, 1)] {
        assert_eq!(
            s.call_virtual(&mut NoHost, r, "compareAndSet", cas, &[from, to])?,
            Some(I(expected))
        );
    }
    assert_eq!(
        s.call_virtual(&mut NoHost, r, "get", "()Ljava/lang/Object;", &[])?,
        Some(j)
    );
    Ok(())
}

#[test]
fn uuid_roundtrip_comparison_and_unsupported_entropy() -> Result<()> {
    let mut b = Builder::main();
    let class = b.class("java/util/UUID");
    let ctor = b.member(10, class, "<init>", "(JJ)V");
    let desc = "(JJ)Ljava/util/UUID;";
    b.method(
        "instantiate",
        desc,
        &[
            &ref2(187, class)[..],
            &[89, 30, 32],
            &ref2(183, ctor),
            &[176],
        ]
        .concat(),
    );
    let parse = "(Ljava/lang/String;)Ljava/util/UUID;";
    let factory = b.member(10, class, "fromString", parse);
    b.method(
        "parse",
        parse,
        &[&[42][..], &ref2(184, factory), &[176]].concat(),
    );
    let random = b.member(10, class, "randomUUID", "()Ljava/util/UUID;");
    b.method(
        "random",
        "()Ljava/util/UUID;",
        &[&ref2(184, random)[..], &[176]].concat(),
    );
    let vm = b.vm();
    let mut s = vm.session(8192)?;
    let id = 0xf81d4fae_7dec_11d0_a765_00a0c91e6bf6u128;
    let u = s
        .call_static(
            &mut NoHost,
            CALC,
            "instantiate",
            desc,
            &[J((id >> 64) as i64), J(id as i64)],
        )?
        .unwrap();
    assert_eq!(s.uuid_value(u)?, id);
    let text = s
        .call_virtual(&mut NoHost, u, "toString", "()Ljava/lang/String;", &[])?
        .unwrap();
    assert_eq!(s.text(text)?, "f81d4fae-7dec-11d0-a765-00a0c91e6bf6");
    let copy = s
        .call_static(&mut NoHost, CALC, "parse", parse, &[text])?
        .unwrap();
    assert_ne!(copy, u);
    assert_eq!(s.uuid_value(copy)?, id);
    for (name, expected) in [("version", 1), ("variant", 2), ("clockSequence", 0x2765)] {
        assert_eq!(
            s.call_virtual(&mut NoHost, u, name, "()I", &[])?,
            Some(I(expected))
        );
    }
    assert_eq!(
        s.call_virtual(&mut NoHost, u, "timestamp", "()J", &[])?,
        Some(J(0x01d0_7dec_f81d_4fae))
    );
    assert_eq!(
        s.call_virtual(&mut NoHost, u, "node", "()J", &[])?,
        Some(J(0x00a0c91e6bf6))
    );
    let smaller_unsigned = s.uuid(0)?;
    assert_eq!(
        s.call_virtual(
            &mut NoHost,
            u,
            "compareTo",
            "(Ljava/util/UUID;)I",
            &[smaller_unsigned]
        )?,
        Some(I(-1))
    );
    assert!(
        s.call_static(&mut NoHost, CALC, "random", "()Ljava/util/UUID;", &[])
            .is_err()
    );
    assert!(s.uncaught().is_none());
    let mut negative = vm.session(2048)?;
    let broken = negative.string("not-a-uuid")?;
    assert!(
        negative
            .call_static(&mut NoHost, CALC, "parse", parse, &[broken])
            .is_err()
    );
    assert_eq!(
        negative.class_of(negative.uncaught().unwrap())?,
        "java/lang/IllegalArgumentException"
    );
    Ok(())
}

#[test]
fn concurrent_map_sequential_rules_and_nulls() -> Result<()> {
    let mut b = Builder::main();
    static_factory(&mut b, "map", "java/util/concurrent/ConcurrentHashMap");
    let vm = b.vm();
    for (k, v) in [(Null, I(0)), (I(1), Null)] {
        let mut s = vm.session(8192)?;
        let map = s
            .call_static(&mut NoHost, CALC, "map", "()Ljava/lang/Object;", &[])?
            .unwrap();
        let other = s
            .call_static(&mut NoHost, CALC, "map", "()Ljava/lang/Object;", &[])?
            .unwrap();
        let key = s.uuid(7)?;
        let alias = s.uuid(7)?;
        let val = s.string("status")?;
        let put = "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;";
        assert_eq!(
            s.call_virtual(&mut NoHost, map, "put", put, &[key, val])?,
            Some(Null)
        );
        assert_eq!(
            s.call_virtual(&mut NoHost, map, "putIfAbsent", put, &[alias, alias])?,
            Some(val)
        );
        s.call_virtual(&mut NoHost, other, "putAll", "(Ljava/util/Map;)V", &[map])?;
        assert_eq!(
            s.call_virtual(
                &mut NoHost,
                other,
                "remove",
                "(Ljava/lang/Object;)Ljava/lang/Object;",
                &[alias]
            )?,
            Some(val)
        );
        let input = [
            if k == Null { Null } else { key },
            if v == Null { Null } else { val },
        ];
        assert!(
            s.call_virtual(&mut NoHost, map, "put", put, &input)
                .is_err()
        );
        assert_eq!(
            s.class_of(s.uncaught().unwrap())?,
            "java/lang/NullPointerException"
        );
    }
    Ok(())
}

#[test]
fn patterns_find_utf16_captures_split_and_replace() -> Result<()> {
    let vm = Vm::new();
    let mut s = vm.session(24000)?;
    let template = s.compile_pattern(r"\{\{\s*([\w.]+)\s*\}\}")?;
    let text = s.string("🛠 {{value.id}} / {{ status }}")?;
    let matcher = s
        .call_virtual(
            &mut NoHost,
            template,
            "matcher",
            "(Ljava/lang/CharSequence;)Ljava/util/regex/Matcher;",
            &[text],
        )?
        .unwrap();
    assert_eq!(
        s.call_virtual(&mut NoHost, matcher, "groupCount", "()I", &[])?,
        Some(I(1))
    );
    for (field, offset) in [("value.id", 3), ("status", 18)] {
        assert_eq!(
            s.call_virtual(&mut NoHost, matcher, "find", "()Z", &[])?,
            Some(I(1))
        );
        assert_eq!(
            s.call_virtual(&mut NoHost, matcher, "start", "()I", &[])?,
            Some(I(offset))
        );
        let name = s
            .call_virtual(
                &mut NoHost,
                matcher,
                "group",
                "(I)Ljava/lang/String;",
                &[I(1)],
            )?
            .unwrap();
        assert_eq!(s.text(name)?, field);
    }
    assert_eq!(
        s.call_virtual(&mut NoHost, matcher, "find", "()Z", &[])?,
        Some(I(0))
    );
    let sub = s.string("[$1]")?;
    let output = s
        .call_virtual(
            &mut NoHost,
            matcher,
            "replaceAll",
            "(Ljava/lang/String;)Ljava/lang/String;",
            &[sub],
        )?
        .unwrap();
    assert_eq!(s.text(output)?, "🛠 [value.id] / [status]");
    let words = s.string("a  b\t \tc   ")?;
    let space = s.string(r"\s+")?;
    let split = s
        .call_virtual(
            &mut NoHost,
            words,
            "split",
            "(Ljava/lang/String;I)[Ljava/lang/String;",
            &[space, I(0)],
        )?
        .unwrap();
    let output = s
        .elements(split)?
        .iter()
        .map(|&v| s.text(v))
        .collect::<Result<Vec<_>>>()?;
    assert_eq!(output, vec!["a", "b", "c"]);
    let csv = s.string("1a 2b")?;
    let parts = s.string(r"(\d)([a-z])")?;
    let replacement = s.string("$2$1")?;
    let only = s
        .call_virtual(
            &mut NoHost,
            csv,
            "replaceFirst",
            "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
            &[parts, replacement],
        )?
        .unwrap();
    assert_eq!(s.text(only)?, "a1 2b");
    Ok(())
}
#[test]
fn pattern_classes_boundaries_greedy_fallback_and_empty_match() -> Result<()> {
    let vm = Vm::new();
    let mut s = vm.session(65536)?;
    for (pattern, input, value) in [
        (r"(?i)^(?:aux|com[1-9]|lpt[1-9])(?:\.|$)", "CoM5.", true),
        (r"(?i)^(?:aux|com[1-9]|lpt[1-9])(?:\.|$)", "com0.", false),
        (
            r"\bvoid\s+main\s*\(\s*(void)?\s*\)",
            "void main (void)",
            true,
        ),
        (r"\bvoid\s+main\s*\(\s*(void)?\s*\)", "void main ()", true),
        (r"[^\s\p{Cntrl}]{1,4}", "x y", false),
        (r"[^\s\p{Cntrl}]{1,4}", "x-y", true),
        (r"[^\s\p{Cntrl}]{1,4}", "abcde", false),
        (r"^a+ab$", "aaaab", true),
        (r"x|xy", "xy", true),
        (r"a.b", "a\nb", false),
        (
            r"^\p{InCombiningDiacriticalMarks}+$",
            "\u{302}\u{301}",
            true,
        ),
        (r"^$", "", true),
    ] {
        let text = s.string(input)?;
        let p = s.string(pattern)?;
        assert_eq!(
            s.call_virtual(&mut NoHost, text, "matches", "(Ljava/lang/String;)Z", &[p])?,
            Some(I(value as i32)),
            "{pattern} {input:?}"
        );
    }
    let text = s.string("ab")?;
    let p = s.string("")?;
    let sub = s.string("-")?;
    let out = s
        .call_virtual(
            &mut NoHost,
            text,
            "replaceAll",
            "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
            &[p, sub],
        )?
        .unwrap();
    assert_eq!(s.text(out)?, "-a-b-");
    Ok(())
}
#[test]
fn pattern_budgets_and_non_catchable_unsupported_forms() -> Result<()> {
    let vm = Vm::new();
    for p in [
        r"(x+)+",
        r"(?<=x)y",
        r"(?=x)y",
        r"(\w)\1",
        r"[ab&&[b]]",
        r"a{99999}",
        r"[z-a]",
        r"(\p{Unknown})",
        r"(((((((((a)))))))))",
    ] {
        let mut s = vm.session(1024)?;
        assert!(s.compile_pattern(p).is_err(), "{p}");
        assert!(s.failed());
        assert!(s.uncaught().is_none());
    }
    let mut s = vm.session(200)?;
    let text = s.string("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")?;
    let hard = s.string("a*a*a*a*a*a*a*a*a*z")?;
    assert!(
        s.call_virtual(
            &mut NoHost,
            text,
            "matches",
            "(Ljava/lang/String;)Z",
            &[hard]
        )
        .unwrap_err()
        .contains("fuel")
    );
    assert!(s.failed());
    assert!(s.steps() <= 200);
    let mut s = vm.session(4096)?;
    let text = s.string("aaaaaaaaaaaaaaaaaaaaaaaa")?;
    let p = s.string("a")?;
    let sub = s.string(&"A".repeat(300))?;
    assert!(
        s.call_virtual(
            &mut NoHost,
            text,
            "replaceAll",
            "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
            &[p, sub]
        )
        .is_err()
    );
    Ok(())
}

#[test]
fn hostile_pattern_strings_are_bounded_and_do_not_escape_sessions() -> Result<()> {
    let vm = Vm::new();
    let symbols = "abç🧪{}[]()-\\.,*+?$^|012349\\d\\s\\w"
        .chars()
        .collect::<Vec<_>>();
    let mut seed = 0x9eb76b65u64;
    let mut accepted = 0;
    for size in 0..768usize {
        let mut pattern = String::new();
        for _ in 0..(size % 57) {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            pattern.push(symbols[((seed >> 32) as usize) % symbols.len()]);
        }
        let mut s = vm.session(512)?;
        let p = s.string(&pattern)?;
        let text = s.string("abc? 3, 42 🧪")?;
        match s.call_virtual(&mut NoHost, text, "matches", "(Ljava/lang/String;)Z", &[p]) {
            Ok(Some(I(0 | 1))) => accepted += 1,
            Err(_) => assert!(s.failed()),
            _ => panic!("invalid matcher result"),
        }
        assert!(s.steps() <= 512)
    }
    assert!(accepted > 0 && accepted < 768);
    eprintln!("regex bounded samples 768, accepted={accepted}");
    Ok(())
}

// Relay 13. Synthetic class files retain the real JVM owner/descriptor pairs.
// No classpath, locale files, javac or external runtime are consulted.
mod next13_assembly {
    use super::*;
    use relay_vm::{Session, Translations};

    const OBJ: &str = "()Ljava/lang/Object;";
    const OFFER: &str = "(Ljava/lang/Object;)Z";
    const PUT: &str = "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;";
    const MAP: &str = "()Ljava/util/EnumMap;";
    const PHASE: &str = "example/Phase";
    const COMPONENT: &str = "net/minecraft/network/chat/Component";
    const MUTABLE: &str = "net/minecraft/network/chat/MutableComponent";
    const I18N: &str = "net/minecraft/client/resources/language/I18n";
    const TEXT: &str = "()Ljava/lang/String;";
    const I18N_GET: &str = "(Ljava/lang/String;[Ljava/lang/Object;)Ljava/lang/String;";

    fn invoke(
        s: &mut Session<'_>,
        v: Value,
        name: &str,
        desc: &str,
        args: &[Value],
    ) -> Result<Value> {
        s.call_virtual(&mut NoHost, v, name, desc, args)?
            .ok_or("missing value".into())
    }

    fn call(s: &mut Session<'_>, name: &str, desc: &str, args: &[Value]) -> Result<Value> {
        s.call_static(&mut NoHost, CALC, name, desc, args)?
            .ok_or("missing value".into())
    }

    fn list_vm() -> Vm {
        let mut b = Builder::main();
        let list = b.class("java/util/LinkedList");
        for (name, args, source) in [
            ("list", "()", false),
            ("copyList", "(Ljava/util/Collection;)", true),
        ] {
            let init = b.member(10, list, "<init>", &format!("{args}V"));
            let mut code = ref2(187, list).to_vec();
            code.push(89);
            if source {
                code.push(42);
            }
            code.extend(ref2(183, init));
            code.push(176);
            b.method(name, &format!("{args}Ljava/util/List;"), &code);
        }
        let owner = b.class("java/util/Deque");
        let add = b.member(11, owner, "addFirst", "(Ljava/lang/Object;)V");
        let owner = b.class("java/util/List");
        let get = b.member(11, owner, "get", "(I)Ljava/lang/Object;");
        let mut code = vec![42, 1];
        code.extend(ref2(185, add));
        code.extend([2, 0, 42, 3]);
        code.extend(ref2(185, get));
        code.extend([2, 0, 176]);
        b.method(
            "prependNull",
            "(Ljava/util/LinkedList;)Ljava/lang/Object;",
            &code,
        );
        b.vm()
    }

    #[test]
    fn linked_list_nulls_shared_between_list_and_deque() -> Result<()> {
        let vm = list_vm();
        let mut s = vm.session(4096)?;
        let q = call(&mut s, "list", "()Ljava/util/List;", &[])?;
        let x = s.string("X")?;
        assert_eq!(invoke(&mut s, q, "offerLast", OFFER, &[x])?, I(1));
        assert_eq!(
            call(
                &mut s,
                "prependNull",
                "(Ljava/util/LinkedList;)Ljava/lang/Object;",
                &[q]
            )?,
            Null
        );
        assert_eq!(invoke(&mut s, q, "getFirst", OBJ, &[])?, Null);
        assert_eq!(invoke(&mut s, q, "size", "()I", &[])?, I(2));
        assert_eq!(invoke(&mut s, q, "offerLast", OFFER, &[Null])?, I(1));
        let copy = call(
            &mut s,
            "copyList",
            "(Ljava/util/Collection;)Ljava/util/List;",
            &[q],
        )?;
        assert_eq!(
            invoke(&mut s, q, "removeLastOccurrence", OFFER, &[Null])?,
            I(1)
        );
        assert_eq!(invoke(&mut s, q, "peekLast", OBJ, &[])?, x);
        assert_eq!(
            invoke(&mut s, q, "removeFirstOccurrence", OFFER, &[Null])?,
            I(1)
        );
        assert_eq!(
            invoke(&mut s, q, "removeFirstOccurrence", OFFER, &[Null])?,
            I(0)
        );
        assert_eq!(invoke(&mut s, q, "remove", OBJ, &[])?, x);
        assert_eq!(invoke(&mut s, q, "poll", OBJ, &[])?, Null);
        assert_eq!(invoke(&mut s, copy, "size", "()I", &[])?, I(3));
        assert_eq!(invoke(&mut s, copy, "pop", OBJ, &[])?, Null);
        assert_eq!(invoke(&mut s, copy, "removeLast", OBJ, &[])?, Null);
        assert_eq!(invoke(&mut s, copy, "pop", OBJ, &[])?, x);
        assert!(invoke(&mut s, copy, "pop", OBJ, &[]).is_err());
        assert_eq!(
            s.class_of(s.uncaught().unwrap())?,
            "java/util/NoSuchElementException"
        );
        Ok(())
    }

    #[test]
    fn linked_list_refuses_null_collection_and_invalidated_iterator() -> Result<()> {
        let vm = list_vm();
        let mut s = vm.session(2048)?;
        assert!(
            call(
                &mut s,
                "copyList",
                "(Ljava/util/Collection;)Ljava/util/List;",
                &[Null]
            )
            .is_err()
        );
        assert_eq!(
            s.class_of(s.uncaught().unwrap())?,
            "java/lang/NullPointerException"
        );
        let mut s = vm.session(2048)?;
        let q = call(&mut s, "list", "()Ljava/util/List;", &[])?;
        invoke(&mut s, q, "add", OFFER, &[Null])?;
        let iter = invoke(&mut s, q, "iterator", "()Ljava/util/Iterator;", &[])?;
        invoke(&mut s, q, "offerFirst", OFFER, &[Null])?;
        assert!(invoke(&mut s, iter, "next", OBJ, &[]).is_err());
        assert!(s.failed());
        Ok(())
    }

    fn enum_class(name: &str) -> Vec<u8> {
        let mut b = Builder::new(name, "java/lang/Enum");
        let descriptor = "(Ljava/lang/String;I)V";
        let parent = b.member(10, b.parent, "<init>", descriptor);
        let init = b.member(10, b.name, "<init>", descriptor);
        let mut code = vec![42, 43, 28];
        code.extend(ref2(183, parent));
        code.push(177);
        b.function(2, "<init>", descriptor, 3, 3, &code);
        let mut clinit = Vec::new();
        // Non-alphabetical order and reverse puts distinguish ordinal sorting
        // from insertion order, hash order and lexical key ordering.
        for (ordinal, label) in ["ZED", "ALPHA", "MID"].into_iter().enumerate() {
            let ty = format!("L{name};");
            b.field(0x4019, label, &ty);
            let field = b.member(9, b.name, label, &ty);
            let utf = b.utf(label);
            let text = b.add(8, &utf.to_be_bytes());
            clinit.extend(ref2(187, b.name));
            clinit.push(89);
            clinit.extend(ref2(19, text));
            clinit.push(3 + ordinal as u8);
            clinit.extend(ref2(183, init));
            clinit.extend(ref2(179, field));
        }
        clinit.push(177);
        b.function(8, "<clinit>", "()V", 4, 0, &clinit);
        let offset = 10 + b.symbols.len();
        let mut raw = b.finish();
        raw[offset..offset + 2].copy_from_slice(&0x4031u16.to_be_bytes());
        raw
    }

    fn enum_vm() -> Result<Vm> {
        let mut b = Builder::main();
        let map = b.class("java/util/EnumMap");
        let make = b.member(10, map, "<init>", "(Ljava/lang/Class;)V");
        for (name, kind) in [("create", PHASE), ("wrong", CALC)] {
            let token = b.class(kind);
            let mut code = ref2(187, map).to_vec();
            code.push(89);
            code.extend(ref2(19, token));
            code.extend(ref2(183, make));
            code.push(176);
            b.method(name, MAP, &code);
        }
        let copy = b.member(10, map, "<init>", "(Ljava/util/EnumMap;)V");
        let mut code = ref2(187, map).to_vec();
        code.extend([89, 42]);
        code.extend(ref2(183, copy));
        code.push(176);
        b.method("copy", "(Ljava/util/EnumMap;)Ljava/util/EnumMap;", &code);
        let mut vm = b.vm();
        vm.load(&enum_class(PHASE))?;
        vm.load(&enum_class("example/Other"))?;
        Ok(vm)
    }

    #[test]
    fn enum_map_ordinal_order_null_values_copy_and_reinsert() -> Result<()> {
        let vm = enum_vm()?;
        let mut s = vm.session(16384)?;
        s.initialize_local(&mut NoHost, PHASE)?;
        let map = call(&mut s, "create", MAP, &[])?;
        let a = s.local_static(PHASE, "ZED", "Lexample/Phase;")?;
        let b = s.local_static(PHASE, "ALPHA", "Lexample/Phase;")?;
        let c = s.local_static(PHASE, "MID", "Lexample/Phase;")?;
        for key in [c, b, a] {
            assert_eq!(invoke(&mut s, map, "put", PUT, &[key, key])?, Null);
        }
        assert_eq!(invoke(&mut s, map, "put", PUT, &[b, Null])?, b);
        assert_eq!(invoke(&mut s, map, "containsKey", OFFER, &[b])?, I(1));
        assert_eq!(
            invoke(
                &mut s,
                map,
                "remove",
                "(Ljava/lang/Object;)Ljava/lang/Object;",
                &[a]
            )?,
            a
        );
        assert_eq!(invoke(&mut s, map, "put", PUT, &[a, c])?, Null);
        let copy = call(
            &mut s,
            "copy",
            "(Ljava/util/EnumMap;)Ljava/util/EnumMap;",
            &[map],
        )?;
        s.call_virtual(&mut NoHost, map, "clear", "()V", &[])?;
        assert_eq!(invoke(&mut s, map, "size", "()I", &[])?, I(0));
        let keys = invoke(&mut s, copy, "keySet", "()Ljava/util/Set;", &[])?;
        let values = invoke(&mut s, copy, "values", "()Ljava/util/Collection;", &[])?;
        for (view, expected) in [(keys, [a, b, c]), (values, [c, Null, c])] {
            let it = invoke(&mut s, view, "iterator", "()Ljava/util/Iterator;", &[])?;
            for item in expected {
                assert_eq!(invoke(&mut s, it, "next", OBJ, &[])?, item);
            }
            assert_eq!(invoke(&mut s, it, "hasNext", "()Z", &[])?, I(0));
        }
        Ok(())
    }

    #[test]
    fn enum_map_rejects_non_enum_token_null_and_wrong_domain() -> Result<()> {
        let vm = enum_vm()?;
        let mut s = vm.session(2048)?;
        assert!(call(&mut s, "wrong", MAP, &[]).is_err());
        for null in [true, false] {
            let mut s = vm.session(4096)?;
            s.initialize_local(&mut NoHost, "example/Other")?;
            let wrong = s.local_static("example/Other", "ZED", "Lexample/Other;")?;
            let key = if null { Null } else { wrong };
            let map = call(&mut s, "create", MAP, &[])?;
            assert_eq!(invoke(&mut s, map, "containsKey", OFFER, &[key])?, I(0));
            assert!(invoke(&mut s, map, "put", PUT, &[key, wrong]).is_err());
            if null {
                assert_eq!(
                    s.class_of(s.uncaught().unwrap())?,
                    "java/lang/NullPointerException"
                );
            }
        }
        Ok(())
    }

    fn locale(entries: &[(&str, &str)]) -> Vec<u8> {
        let mut bytes = b"RL13".to_vec();
        for &(key, value) in entries {
            for s in [key, value] {
                bytes.extend((s.len() as u32).to_le_bytes());
                bytes.extend(s.as_bytes());
            }
        }
        bytes
    }

    fn translations() -> Result<Translations> {
        Translations::from_bytes(&locale(&[
            ("container.title", "%2$s — %1$s / %s / %2$02d / %%"),
            ("name", "Привет, %s"),
            ("plain", "Двигатель"),
            ("wrong", "%3$s"),
            ("unknown", "%q"),
            ("number", "%d и %.2f"),
        ]))
    }

    #[test]
    fn translation_utf8_mixed_placeholders_and_malformed_input() -> Result<()> {
        let dict = translations()?;
        assert!(dict.contains("plain"));
        assert!(!dict.contains("absent"));
        assert_eq!(dict.translate("absent", &[])?, "absent");
        assert_eq!(
            dict.translate("container.title", &["Бак", "42"])?,
            "42 — Бак / Бак / 42 / %"
        );
        assert_eq!(dict.translate("number", &["3", "2.50"])?, "3 и 2.50");
        assert_eq!(dict.translate("name", &["🛠"])?, "Привет, 🛠");
        assert!(dict.translate("wrong", &["1", "2"]).is_err());
        assert!(dict.translate("unknown", &["1"]).is_err());
        assert!(dict.translate("plain", &[""; 65]).is_err());
        assert!(dict.translate("name", &[&"a".repeat(32_768)]).is_err());
        let mut truncated = locale(&[("a", "b")]);
        truncated.pop();
        let mut invalid_utf8 = locale(&[("a", "b")]);
        *invalid_utf8.last_mut().unwrap() = 0xff;
        for data in [
            b"RL12".to_vec(),
            b"RL13\x01".to_vec(),
            truncated,
            invalid_utf8,
            locale(&[("a", "v"), ("a", "w")]),
            locale(&[("\0", "bad")]),
            locale(&[(&"x".repeat(1025), "bad")]),
            locale(&[("long", &"y".repeat(32769))]),
        ] {
            assert!(Translations::from_bytes(&data).is_err());
        }
        Ok(())
    }

    fn chat_vm() -> Vm {
        let mut b = Builder::main();
        for (class, method, sig, loads) in [
            (I18N, "exists", "(Ljava/lang/String;)Z", &[42][..]),
            (I18N, "get", I18N_GET, &[42, 43][..]),
            (
                COMPONENT,
                "empty",
                "()Lnet/minecraft/network/chat/MutableComponent;",
                &[][..],
            ),
            (
                COMPONENT,
                "literal",
                "(Ljava/lang/String;)Lnet/minecraft/network/chat/MutableComponent;",
                &[42][..],
            ),
            (
                COMPONENT,
                "translatable",
                "(Ljava/lang/String;)Lnet/minecraft/network/chat/MutableComponent;",
                &[42][..],
            ),
            (
                COMPONENT,
                "translatable",
                "(Ljava/lang/String;[Ljava/lang/Object;)Lnet/minecraft/network/chat/MutableComponent;",
                &[42, 43][..],
            ),
            (
                COMPONENT,
                "translatableWithFallback",
                "(Ljava/lang/String;Ljava/lang/String;)Lnet/minecraft/network/chat/MutableComponent;",
                &[42, 43][..],
            ),
        ] {
            let owner = b.class(class);
            let target = b.member(if class == COMPONENT { 11 } else { 10 }, owner, method, sig);
            let mut code = loads.to_vec();
            code.extend(ref2(184, target));
            code.push(if sig.ends_with('Z') { 172 } else { 176 });
            b.method(method, sig, &code);
        }
        let message = b.class("com/mojang/brigadier/Message");
        let text = b.member(11, message, "getString", TEXT);
        let mut ops = vec![42];
        ops.extend(ref2(185, text));
        ops.extend([1, 0, 176]);
        b.method(
            "render",
            "(Lcom/mojang/brigadier/Message;)Ljava/lang/String;",
            &ops,
        );
        b.vm()
    }

    const LITERAL: &str = "(Ljava/lang/String;)Lnet/minecraft/network/chat/MutableComponent;";
    const COPY: &str = "()Lnet/minecraft/network/chat/MutableComponent;";
    const APPEND: &str =
        "(Lnet/minecraft/network/chat/Component;)Lnet/minecraft/network/chat/MutableComponent;";
    const FALLBACK: &str =
        "(Ljava/lang/String;Ljava/lang/String;)Lnet/minecraft/network/chat/MutableComponent;";

    #[test]
    fn i18n_explicit_lookup_only_does_not_capture_component_host() -> Result<()> {
        let mut vm = chat_vm();
        let mut s = vm.session(2048)?;
        let key = s.string("plain")?;
        assert!(call(&mut s, "exists", "(Ljava/lang/String;)Z", &[key]).is_err());
        vm.install_lookups(translations()?)?;
        assert!(vm.install_translations(translations()?).is_err());
        let mut s = vm.session(4096)?;
        for (key, expected) in [("plain", 1), ("missing", 0)] {
            let key = s.string(key)?;
            assert_eq!(
                call(&mut s, "exists", "(Ljava/lang/String;)Z", &[key])?,
                I(expected)
            );
        }
        let key = s.string("name")?;
        let guest = s.string("Кирилл")?;
        let array = s.array("[Ljava/lang/Object;", &[guest])?;
        let out = call(&mut s, "get", I18N_GET, &[key, array])?;
        assert_eq!(s.text(out)?, "Привет, Кирилл");
        assert!(call(&mut s, "literal", LITERAL, &[key]).is_err());
        Ok(())
    }

    #[test]
    fn translated_components_resolve_nested_arguments_and_copy_siblings() -> Result<()> {
        let mut vm = chat_vm();
        vm.install_translations(translations()?)?;
        assert!(vm.install_lookups(translations()?).is_err());
        let mut s = vm.session(16384)?;
        let key = s.string("name")?;
        let name = s.string("Кирилл")?;
        let nested = call(&mut s, "literal", LITERAL, &[name])?;
        let args = s.array("[Ljava/lang/Object;", &[nested])?;
        let root = call(
            &mut s,
            "translatable",
            "(Ljava/lang/String;[Ljava/lang/Object;)Lnet/minecraft/network/chat/MutableComponent;",
            &[key, args],
        )?;
        assert_eq!(s.class_of(root)?, MUTABLE);
        let punctuation = s.string("!")?;
        assert_eq!(
            invoke(&mut s, root, "append", LITERAL, &[punctuation])?,
            root
        );
        let copied = invoke(&mut s, root, "copy", COPY, &[])?;
        let plain = invoke(&mut s, root, "plainCopy", COPY, &[])?;
        let suffix = call(&mut s, "literal", LITERAL, &[punctuation])?;
        assert_eq!(invoke(&mut s, root, "append", APPEND, &[suffix])?, root);
        for (v, wanted) in [
            (root, "Привет, Кирилл!!"),
            (copied, "Привет, Кирилл!"),
            (plain, "Привет, Кирилл"),
        ] {
            let result = call(
                &mut s,
                "render",
                "(Lcom/mojang/brigadier/Message;)Ljava/lang/String;",
                &[v],
            )?;
            assert_eq!(s.text(result)?, wanted);
        }
        let backup = s.string("Запасной")?;
        for (name, wanted) in [("absent", "Запасной"), ("plain", "Двигатель")] {
            let k = s.string(name)?;
            let fallback = call(&mut s, "translatableWithFallback", FALLBACK, &[k, backup])?;
            let result = invoke(&mut s, fallback, "getString", TEXT, &[])?;
            assert_eq!(s.text(result)?, wanted);
        }
        Ok(())
    }

    #[test]
    fn component_cycles_and_bad_translation_arguments_fail_closed() -> Result<()> {
        let mut vm = chat_vm();
        vm.install_translations(translations()?)?;
        for mode in ["self", "null", "cycle", "oversized"] {
            let mut s = vm.session(8192)?;
            let a = call(&mut s, "empty", COPY, &[])?;
            let b = call(&mut s, "empty", COPY, &[])?;
            match mode {
                "self" => assert!(invoke(&mut s, a, "append", APPEND, &[a]).is_err()),
                "null" => assert!(invoke(&mut s, a, "append", APPEND, &[Null]).is_err()),
                "cycle" => {
                    invoke(&mut s, a, "append", APPEND, &[b])?;
                    invoke(&mut s, b, "append", APPEND, &[a])?;
                    assert!(invoke(&mut s, a, "getString", TEXT, &[]).is_err());
                }
                _ => {
                    let k = s.string("name")?;
                    let args = s.array("[Ljava/lang/Object;", &[a; 65])?;
                    assert!(call(&mut s, "get", I18N_GET, &[k, args]).is_err());
                }
            }
            assert!(s.failed());
        }
        Ok(())
    }

    #[test]
    fn enum_map_direct_put_accepts_erased_enum_descriptor() -> Result<()> {
        // The concrete method erases K extends Enum<K> to java/lang/Enum.
        // Through Map's generic bridge the same instance accepts Object.
        let mut b = Builder::new("example/Direct", "java/lang/Object");
        let desc = "(Ljava/lang/Enum;Ljava/lang/Object;)Ljava/lang/Object;";
        let target = b.class("java/util/EnumMap");
        let put = b.member(10, target, "put", desc);
        let mut code = vec![42, 43, 44];
        code.extend(ref2(182, put));
        code.push(176);
        let args = "(Ljava/util/EnumMap;Ljava/lang/Enum;Ljava/lang/Object;)Ljava/lang/Object;";
        b.method("replace", args, &code);
        let mut vm = enum_vm()?;
        vm.load(&b.finish())?;
        let mut s = vm.session(4096)?;
        s.initialize_local(&mut NoHost, PHASE)?;
        let key = s.local_static(PHASE, "ZED", "Lexample/Phase;")?;
        let map = call(&mut s, "create", MAP, &[])?;
        let was = s.string("old")?;
        let now = s.string("new")?;
        assert_eq!(invoke(&mut s, map, "put", PUT, &[key, was])?, Null);
        let prior = s.call_static(
            &mut NoHost,
            "example/Direct",
            "replace",
            args,
            &[map, key, now],
        )?;
        assert_eq!(prior, Some(was));
        assert_eq!(
            invoke(
                &mut s,
                map,
                "get",
                "(Ljava/lang/Object;)Ljava/lang/Object;",
                &[key]
            )?,
            now
        );
        Ok(())
    }

    #[test]
    fn enum_map_empty_copy_keeps_domain_but_empty_generic_map_cannot_infer_it() -> Result<()> {
        let mut b = Builder::new("example/Maps", "java/lang/Object");
        let generic = b.class("java/util/LinkedHashMap");
        let new_generic = b.member(10, generic, "<init>", "()V");
        let mut code = ref2(187, generic).to_vec();
        code.push(89);
        code.extend(ref2(183, new_generic));
        code.push(176);
        b.method("empty", "()Ljava/util/Map;", &code);
        let map = b.class("java/util/EnumMap");
        let init = b.member(10, map, "<init>", "(Ljava/util/Map;)V");
        let mut code = ref2(187, map).to_vec();
        code.extend([89, 42]);
        code.extend(ref2(183, init));
        code.push(176);
        let convert = "(Ljava/util/Map;)Ljava/util/EnumMap;";
        b.method("infer", convert, &code);
        let mut vm = enum_vm()?;
        vm.load(&b.finish())?;
        let mut s = vm.session(16384)?;
        s.initialize_local(&mut NoHost, PHASE)?;
        let a = s.local_static(PHASE, "ZED", "Lexample/Phase;")?;
        let b = s.local_static(PHASE, "ALPHA", "Lexample/Phase;")?;
        let empty = call(&mut s, "create", MAP, &[])?;
        let copy = call(
            &mut s,
            "copy",
            "(Ljava/util/EnumMap;)Ljava/util/EnumMap;",
            &[empty],
        )?;
        assert_eq!(invoke(&mut s, copy, "put", PUT, &[a, b])?, Null);
        assert_eq!(invoke(&mut s, empty, "size", "()I", &[])?, I(0));
        let raw = s
            .call_static(
                &mut NoHost,
                "example/Maps",
                "empty",
                "()Ljava/util/Map;",
                &[],
            )?
            .unwrap();
        invoke(&mut s, raw, "put", PUT, &[b, Null])?;
        invoke(&mut s, raw, "put", PUT, &[a, b])?;
        let sorted = s
            .call_static(&mut NoHost, "example/Maps", "infer", convert, &[raw])?
            .unwrap();
        let keys = invoke(&mut s, sorted, "keySet", "()Ljava/util/Set;", &[])?;
        let it = invoke(&mut s, keys, "iterator", "()Ljava/util/Iterator;", &[])?;
        assert_eq!(invoke(&mut s, it, "next", OBJ, &[])?, a);
        assert_eq!(invoke(&mut s, it, "next", OBJ, &[])?, b);
        s.call_virtual(&mut NoHost, raw, "clear", "()V", &[])?;
        assert!(
            s.call_static(&mut NoHost, "example/Maps", "infer", convert, &[raw])
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn chat_locale_belongs_to_vm_and_missing_key_remains_visible() -> Result<()> {
        for expected in ["Станок", "Machine", "工場"] {
            let mut vm = chat_vm();
            let input = locale(&[("ui.machine", expected)]);
            vm.install_translations(Translations::from_bytes(&input)?)?;
            let mut s = vm.session(4096)?;
            let empty = s.array("[Ljava/lang/Object;", &[])?;
            for (key, text) in [("ui.machine", expected), ("ui.unknown", "ui.unknown")] {
                let key = s.string(key)?;
                let direct = call(&mut s, "get", I18N_GET, &[key, empty])?;
                assert_eq!(s.text(direct)?, text);
                let component = call(&mut s, "translatable", LITERAL, &[key])?;
                let result = invoke(&mut s, component, "getString", TEXT, &[])?;
                assert_eq!(s.text(result)?, text);
            }
        }
        Ok(())
    }

    #[test]
    fn list_index_edits_and_queue_ends_share_one_sequence() -> Result<()> {
        let vm = list_vm();
        let mut s = vm.session(4096)?;
        let q = call(&mut s, "list", "()Ljava/util/List;", &[])?;
        let first = s.string("first")?;
        let last = s.string("last")?;
        invoke(&mut s, q, "offer", OFFER, &[last])?;
        s.call_virtual(&mut NoHost, q, "push", "(Ljava/lang/Object;)V", &[first])?;
        s.call_virtual(
            &mut NoHost,
            q,
            "add",
            "(ILjava/lang/Object;)V",
            &[I(1), Null],
        )?;
        assert_eq!(invoke(&mut s, q, "element", OBJ, &[])?, first);
        assert_eq!(invoke(&mut s, q, "getLast", OBJ, &[])?, last);
        assert_eq!(
            invoke(
                &mut s,
                q,
                "set",
                "(ILjava/lang/Object;)Ljava/lang/Object;",
                &[I(2), Null]
            )?,
            last
        );
        assert_eq!(invoke(&mut s, q, "size", "()I", &[])?, I(3));
        assert_eq!(invoke(&mut s, q, "remove", OFFER, &[Null])?, I(1));
        assert_eq!(
            invoke(&mut s, q, "remove", "(I)Ljava/lang/Object;", &[I(0)])?,
            first
        );
        assert_eq!(invoke(&mut s, q, "removeFirst", OBJ, &[])?, Null);
        assert_eq!(invoke(&mut s, q, "isEmpty", "()Z", &[])?, I(1));
        Ok(())
    }
}

#[test]
fn only_explicitly_bound_interface_defaults_can_run_on_an_external_receiver() -> Result<()> {
    struct Enabled;
    impl Host for Enabled {
        fn use_interface_default(&self, _: &Heap, _: Value, _: Member<'_>) -> bool {
            true // Deliberately overbroad host: the VM must still check member kind.
        }
    }
    let mut iface = Builder::new("probe/Signal", "java/lang/Object");
    iface.function(1, "value", "()I", 1, 1, &[8, 172]);
    iface.function(9, "badStatic", "()I", 1, 0, &[4, 172]);
    iface.function(2, "badPrivate", "()I", 1, 1, &[4, 172]);
    let offset = 10 + iface.symbols.len();
    let mut bytes = iface.finish();
    bytes[offset..offset + 2].copy_from_slice(&0x0601u16.to_be_bytes());
    let mut vm = Vm::new();
    vm.load(&bytes)?;
    let mut s = vm.session(1024)?;
    let obj = s.external("probe/Signal", 7)?;
    assert_eq!(
        s.call_virtual(&mut Enabled, obj, "value", "()I", &[])?,
        Some(I(5))
    );
    for name in ["badStatic", "badPrivate", "missing"] {
        let mut s = vm.session(1024)?;
        let obj = s.external("probe/Signal", 7)?;
        assert!(s.call_virtual(&mut Enabled, obj, name, "()I", &[]).is_err());
    }
    let mut s = vm.session(1024)?;
    let obj = s.external("probe/Signal", 7)?;
    assert!(
        s.call_virtual(&mut NoHost, obj, "value", "()I", &[])
            .is_err()
    );
    Ok(())
}

// Synthetic javac-style record with one int field. Neither class nor block
// identifiers from any pack are needed to exercise a saved graph's key type.
fn value_key(custom: bool) -> Vec<u8> {
    let owner = "example/ValueKey";
    let mut b = Builder::new(owner, "java/lang/Record");
    let base = b.member(10, b.parent, "<init>", "()V");
    b.field(0x12, "number", "I");
    let field = b.member(9, b.name, "number", "I");
    b.function(
        1,
        "<init>",
        "(I)V",
        2,
        2,
        &[
            &[42][..],
            &ref2(183, base),
            &[42, 27],
            &ref2(181, field),
            &[177],
        ]
        .concat(),
    );
    let record = b.utf("Record");
    let name = b.utf("number");
    let desc = b.utf("I");
    let bootstrap = b.utf("BootstrapMethods");
    let object_methods = b.class("java/lang/runtime/ObjectMethods");
    let method=b.member(10,object_methods,"bootstrap","(Ljava/lang/invoke/MethodHandles$Lookup;Ljava/lang/String;Ljava/lang/invoke/TypeDescriptor;Ljava/lang/Class;Ljava/lang/String;[Ljava/lang/invoke/MethodHandle;)Ljava/lang/Object;");
    let handle = b.add(15, &ref2(6, method));
    let args = [
        b.name,
        b.add(8, &name.to_be_bytes()),
        b.add(15, &ref2(1, field)),
    ];
    let site = b.member(18, 0, "equals", "(Lexample/ValueKey;Ljava/lang/Object;)Z");
    let code = [&[42, 43][..], &ref2(186, site), &[0, 0, 172]].concat();
    b.function(
        0x11,
        "equals",
        "(Ljava/lang/Object;)Z",
        2,
        2,
        if custom { &[4, 172] } else { &code },
    );
    let access_flags = 10 + b.symbols.len();
    let mut bytes = b.finish();
    bytes[access_flags..access_flags + 2].copy_from_slice(&0x31u16.to_be_bytes());
    bytes.truncate(bytes.len() - 2);
    u16be(&mut bytes, 2);
    u16be(&mut bytes, record);
    u32be(&mut bytes, 8);
    for v in [1, name, desc, 0] {
        u16be(&mut bytes, v)
    }
    u16be(&mut bytes, bootstrap);
    u32be(&mut bytes, 12);
    for v in [1, handle, 3, args[0], args[1], args[2]] {
        u16be(&mut bytes, v)
    }
    bytes
}

#[test]
fn separate_records_round_trip_as_independent_map_keys() -> Result<()> {
    for custom in [false, true] {
        let mut b = Builder::main();
        let map = b.class("java/util/HashMap");
        let init = b.member(10, map, "<init>", "()V");
        b.method(
            "map",
            "()Ljava/util/Map;",
            &[&ref2(187, map)[..], &[89], &ref2(183, init), &[176]].concat(),
        );
        let mut vm = b.vm();
        vm.enable_guest_utilities();
        vm.load(&value_key(custom))?;
        let mut s = vm.session(8192)?;
        let m = s
            .call_static(&mut NoHost, CALC, "map", "()Ljava/util/Map;", &[])?
            .unwrap();
        let key = s.construct(&mut NoHost, "example/ValueKey", "(I)V", &[I(-12)])?;
        let same = s.construct(&mut NoHost, "example/ValueKey", "(I)V", &[I(-12)])?;
        let distinct = s.construct(&mut NoHost, "example/ValueKey", "(I)V", &[I(12)])?;
        assert_ne!(key, same);
        let value = s.string("input")?;
        let put = "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;";
        let first = s.call_virtual(&mut NoHost, m, "put", put, &[key, value]);
        if custom {
            assert!(first.unwrap_err().contains("custom record equality"));
            continue;
        }
        assert_eq!(first?, Some(Null));
        let get = "(Ljava/lang/Object;)Ljava/lang/Object;";
        assert_eq!(
            s.call_virtual(&mut NoHost, m, "get", get, &[same])?,
            Some(value)
        );
        assert_eq!(
            s.call_virtual(&mut NoHost, m, "get", get, &[distinct])?,
            Some(Null)
        );
        assert_eq!(
            s.call_virtual(&mut NoHost, m, "put", put, &[same, Null])?,
            Some(value)
        );
        assert_eq!(
            s.call_virtual(&mut NoHost, m, "size", "()I", &[])?,
            Some(I(1))
        );
    }
    Ok(())
}

#[test]
fn directions_require_the_matching_catalog() -> Result<()> {
    const OWNER: &str = "net/minecraft/core/Direction";
    let mut b = Builder::main();
    let dir = b.class(OWNER);
    let load = b.member(
        10,
        dir,
        "from3DDataValue",
        "(I)Lnet/minecraft/core/Direction;",
    );
    let save = b.member(10, dir, "get3DDataValue", "()I");
    b.method(
        "index",
        "(I)I",
        &[&[26][..], &ref2(184, load), &ref2(182, save), &[172]].concat(),
    );
    let mut vm = b.vm();
    vm.install_enum_symbols(|n| (n == OWNER).then_some("DOWN,UP,NORTH,SOUTH,WEST,EAST"));
    let mut s = vm.session(8192)?;
    for v in 0..6 {
        assert_eq!(
            s.call_static(&mut NoHost, CALC, "index", "(I)I", &[I(v)])?,
            Some(I(v))
        );
    }
    drop(s);
    vm.install_enum_symbols(|n| (n == OWNER).then_some("UP,DOWN,NORTH,SOUTH,WEST,EAST"));
    assert!(
        vm.session(8192)?
            .call_static(&mut NoHost, CALC, "index", "(I)I", &[I(0)])
            .is_err()
    );
    Ok(())
}
