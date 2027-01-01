use relay_archive::*;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(1);
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("temp")
            .join("tests");
        std::fs::create_dir_all(&path).unwrap();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let leaf = format!(
            "case-{}-{now}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        );
        let dir = path.canonicalize().unwrap().join(leaf);
        std::fs::create_dir(&dir).unwrap();
        Self(dir)
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let base = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("temp/tests")
            .canonicalize();
        if let (Ok(parent), Ok(here)) = (base, self.0.canonicalize())
            && here == self.0
            && here.parent() == Some(parent.as_path())
            && here
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|s| s.starts_with("case-"))
        {
            let _ = std::fs::remove_dir_all(here);
        }
    }
}
fn archive(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for &(name, bytes) in entries {
        zip.start_file(
            name,
            SimpleFileOptions::default().compression_method(CompressionMethod::Deflated),
        )
        .unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}
fn class(owner: &str) -> Vec<u8> {
    let mut bytes = vec![0xca, 0xfe, 0xba, 0xbe, 0, 0, 0, 65, 0, 5];
    for (name, index) in [(owner, 1), ("java/lang/Object", 3)] {
        bytes.extend([1, 0, name.len() as u8]);
        bytes.extend(name.as_bytes());
        bytes.extend([7, 0, index]);
    }
    bytes.extend([0, 33, 0, 2, 0, 4, 0, 0, 0, 0, 0, 0, 0, 0]);
    bytes
}
fn path(id: u64) -> String {
    format!("{id}.jar")
}
fn install(root: &Path, id: u64, data: &[u8]) -> serde_json::Value {
    let dir = root.join(id.to_string());
    std::fs::create_dir(&dir).unwrap();
    write_new(&dir.join(path(id)), data).unwrap();
    serde_json::json!({"id":id,"kind":"mc-mods","fileName":path(id),"fileLength":data.len(),"sha256":sha256(data)})
}
fn catalog(entries: &[serde_json::Value]) -> Catalog {
    Catalog::parse(&serde_json::to_vec(entries).unwrap()).unwrap()
}
fn plan(id: u64) -> Plan {
    Plan {
        schema: SCHEMA,
        files: vec![Selection {
            id,
            kind: Kind::Resource,
            path: "assets/demo/panel.png".into(),
            target: "panel.png".into(),
        }],
        metadata: vec![],
    }
}
fn add(root: &Path, id: u64, value: &[u8]) -> Catalog {
    catalog(&[install(
        root,
        id,
        &archive(&[("assets/demo/panel.png", value)]),
    )])
}

#[test]
fn positive_roundtrip_and_non_overwrite() -> Result<()> {
    let parent = Scratch::new();
    let root = &parent.0;
    let original = class("example/Widget");
    let source = archive(&[
        ("assets/demo/panel.png", b"texture"),
        ("example/Widget.class", &original),
        ("example/Unselected.class", b"malformed"),
    ]);
    let c = catalog(&[install(root, 7, &source)]);
    let package = root.join("imported");
    std::fs::create_dir(&package).unwrap();
    for (name, data) in [
        ("panel.png", &b"texture"[..]),
        ("screen.class", &original),
        ("alias.class", &original),
        ("menus.json", b"{\"menus\":[]}\n"),
    ] {
        write_new(&package.join(name), data)?;
    }
    let manifest = match_package(root, &c, &[7], &package, &["menus.json".into()])?;
    let encoded = manifest.encode()?;
    let plan = Plan::parse(&manifest.plan().encode()?)?;
    assert_eq!(manifest, index(root, &c, &plan, Some(&package))?);
    assert_eq!(manifest, Manifest::parse(&encoded)?);
    let b = load_pinned(root, &encoded, &sha256(&encoded))?;
    assert_eq!(b.vm().len(), 1);
    assert_eq!(b.class("example/Widget"), Some(original.as_slice()));
    assert!(b.class("example/Unselected").is_none());
    assert_eq!(
        b.file("alias.class").unwrap().as_ptr(),
        b.file("screen.class").unwrap().as_ptr()
    );
    b.check_package(&package)?;
    let dest = root.join("new");
    b.unpack_new(&dest)?;
    b.check_package(&dest)?;
    assert!(b.unpack_new(&dest).is_err());
    assert!(write_new(&dest.join("menus.json"), b"overwrite").is_err());
    b.check_package(&dest)?;
    Ok(())
}

#[test]
fn tampering_and_paths_are_rejected() -> Result<()> {
    let s = Scratch::new();
    let root = &s.0;
    let c = add(root, 1, b"payload");
    let base = index(root, &c, &plan(1), None)?;
    let lock = base.encode()?;
    assert!(load_pinned(root, &lock, &"0".repeat(64)).is_err());
    for name in [
        "..",
        "../escape.png",
        "path/p.png",
        "c:\\p.png",
        "file:stream.png",
        "Nul.png",
        "COM1.png",
        ".dot.png",
        "panel.png ",
        "payload.exe",
    ] {
        let mut bad = base.clone();
        bad.files[0].source.target = name.into();
        assert!(bad.validate().is_err(), "{name}");
    }
    for name in [
        "/absolute.png",
        "assets/../bad.png",
        "assets\\demo.png",
        "assets/d.png:other",
        "assets//bad.png",
        "data/./a.png",
        "META-INF/a.png",
    ] {
        let mut bad = base.clone();
        bad.files[0].source.path = name.into();
        assert!(bad.validate().is_err(), "{name}");
    }
    let mut bad = base.clone();
    bad.files[0].sha256 = "0".repeat(64);
    assert!(load_verified(root, &bad).is_err());
    let mut bad = base.clone();
    bad.files[0].bytes = 3;
    assert!(load_verified(root, &bad).is_err());
    let mut bad = base.clone();
    bad.files[0].bytes = MAX_ASSET_BYTES + 1;
    assert!(bad.validate().is_err());
    let mut bad = base.clone();
    bad.jars[0].file_name = "../1.jar".into();
    assert!(bad.validate().is_err());
    let mut bad = base.clone();
    bad.jars[0].sha256 = "c".repeat(64);
    assert!(bad.check_catalog(&c).is_err());
    let mut bad = base.clone();
    bad.files.push(bad.files[0].clone());
    bad.files[1].source.target = "PANEL.png".into();
    assert!(bad.validate().is_err());
    let p = root.join("1/1.jar");
    let mut changed = std::fs::read(&p).unwrap();
    changed[15] ^= 1;
    std::fs::write(&p, changed).unwrap();
    assert!(load_verified(root, &base).is_err());
    Ok(())
}

#[test]
fn changed_archives_do_not_affect_active_readers() -> Result<()> {
    let s = Scratch::new();
    let root = &s.0;
    let c = add(root, 1, b"previous");
    let m = index(root, &c, &plan(1), None)?;
    let live = LiveBundle::new(load_verified(root, &m)?);
    let previous = live.snapshot()?;
    let c = add(root, 2, b"next");
    let next = index(root, &c, &plan(2), None)?.encode()?;
    let digest = sha256(&next);
    assert!(live.reload(root, &next, &"0".repeat(64)).is_err());
    assert!(
        live.reload_checked(root, &next, &digest, |_| Err(
            "rejected by application".into()
        ))
        .is_err()
    );
    assert!(Arc::ptr_eq(&previous, &live.snapshot()?));
    assert!(live.reload(root, &next, &digest)?);
    assert!(!live.reload(root, &next, &digest)?);
    assert_eq!(previous.file("panel.png"), Some(&b"previous"[..]));
    assert_eq!(live.snapshot()?.file("panel.png"), Some(&b"next"[..]));
    Ok(())
}

#[test]
fn ambiguous_sources_require_explicit_plan() -> Result<()> {
    let s = Scratch::new();
    let root = &s.0;
    let bytes = archive(&[
        ("assets/demo/panel.png", b"same"),
        ("assets/demo/other.png", b"same"),
    ]);
    let c = catalog(&[install(root, 4, &bytes)]);
    let package = root.join("package");
    std::fs::create_dir(&package).unwrap();
    write_new(&package.join("panel.png"), b"same")?;
    let error = match_package(root, &c, &[4], &package, &[]).unwrap_err();
    assert!(error.contains("ambiguous"), "{error}");
    let m = index(root, &c, &plan(4), Some(&package))?;
    load_verified(root, &m)?.check_package(&package)?;
    Ok(())
}

#[test]
fn malformed_archives_refused_before_publish() -> Result<()> {
    let s = Scratch::new();
    let root = &s.0;
    let base = archive(&[("assets/demo/panel.png", b"normal data")]);
    let mut bad = base.clone();
    bad.truncate(bad.len() - 1);
    let mut header = base.clone();
    header[30] = b'x';
    let mut duplicate = archive(&[
        ("assets/demo/panel.png", b"same"),
        ("assets/demo/other.png", b"other"),
    ]);
    for i in 0..duplicate.len() - 9 {
        if &duplicate[i..i + 9] == b"other.png" {
            duplicate[i..i + 9].copy_from_slice(b"panel.png")
        }
    }
    let mut traversal = base.clone();
    for i in 0..traversal.len() - 7 {
        if &traversal[i..i + 7] == b"assets/" {
            traversal[i..i + 7].copy_from_slice(b"asd/../")
        }
    }
    let mut count = base.clone();
    let n = count.len();
    count[n - 14..n - 10].fill(0xff);
    let mut corrupt = base.clone();
    let offset = 30
        + u16::from_le_bytes([base[26], base[27]]) as usize
        + u16::from_le_bytes([base[28], base[29]]) as usize;
    corrupt[offset] ^= 0x40;
    let compressed = archive(&[("assets/demo/panel.png", &vec![0; 2 * 1024 * 1024])]);
    for (i, input) in [
        bad, header, duplicate, traversal, count, corrupt, compressed,
    ]
    .iter()
    .enumerate()
    {
        let id = i as u64 + 1;
        let c = catalog(&[install(root, id, input)]);
        assert!(
            index(root, &c, &plan(id), None).is_err(),
            "unexpected archive acceptance {i}"
        );
    }
    Ok(())
}

#[test]
fn mismatched_class_name_and_unapproved_inputs() -> Result<()> {
    let s = Scratch::new();
    let root = &s.0;
    let bytes = archive(&[("example/Widget.class", &class("example/Other"))]);
    let c = catalog(&[install(root, 5, &bytes)]);
    let p = Plan {
        schema: SCHEMA,
        files: vec![Selection {
            id: 5,
            kind: Kind::Class,
            path: "example/Widget".into(),
            target: "main.class".into(),
        }],
        metadata: vec![],
    };
    assert!(index(root, &c, &p, None).is_err());
    assert!(c.jar(6).is_err());
    assert!(Plan::parse(br#"{"schema":1,"files":[],"load_everything":true}"#).is_err());
    assert!(Plan::parse(br#"{"schema":1,"schema":1,"files":[]}"#).is_err());
    assert!(Manifest::parse(br#"{"schema":1,"jars":[],"files":[]}"#).is_err());
    Ok(())
}

#[test]
fn reentrant_refresh_cannot_overwrite_a_newer_publication() -> Result<()> {
    let s = Scratch::new();
    let root = &s.0;
    let current = add(root, 1, b"first");
    let slow = add(root, 2, b"second");
    let newer = add(root, 3, b"third");
    let live = LiveBundle::new(load_verified(
        root,
        &index(root, &current, &plan(1), None)?,
    )?);
    let a = index(root, &slow, &plan(2), None)?.encode()?;
    let b = index(root, &newer, &plan(3), None)?.encode()?;
    let error = live.reload_checked(root, &a, &sha256(&a), |_| {
        assert!(live.reload(root, &b, &sha256(&b))?);
        Ok(())
    });
    assert!(error.is_err());
    assert_eq!(live.snapshot()?.file("panel.png"), Some(&b"third"[..]));
    Ok(())
}

#[test]
fn explicit_replacement_changes_only_named_entries() -> Result<()> {
    let s = Scratch::new();
    let root = &s.0;
    let a = add(root, 11, b"old");
    let new_bytes = archive(&[
        ("assets/demo/panel.png", b"fresh"),
        ("example/Other.class", b"not selected"),
    ]);
    let b = catalog(&[install(root, 12, &new_bytes)]);
    let missing = archive(&[("assets/demo/moved.png", b"fresh")]);
    let c = catalog(&[install(root, 13, &missing)]);
    let mut m = index(root, &a, &plan(11), None)?;
    m.metadata.push(Sidecar {
        target: "config.json".into(),
        text: "{}".into(),
        sha256: sha256(b"{}"),
    });
    let fresh = reindex(root, &b, &m, &[(11, 12)])?;
    assert_eq!(fresh.metadata, m.metadata);
    assert_eq!(fresh.files[0].source.path, m.files[0].source.path);
    assert_eq!(fresh.files[0].source.target, m.files[0].source.target);
    assert_eq!(fresh.files[0].source.id, 12);
    let bundle = load_verified(root, &fresh)?;
    assert_eq!(bundle.file("panel.png"), Some(&b"fresh"[..]));
    assert_eq!(bundle.file("config.json"), Some(&b"{}"[..]));
    assert!(bundle.vm().is_empty());
    assert!(reindex(root, &c, &m, &[(11, 13)]).is_err());
    assert!(reindex(root, &b, &m, &[(9, 12)]).is_err());
    assert!(reindex(root, &b, &m, &[(11, 12), (11, 12)]).is_err());
    assert!(reindex(root, &b, &m, &[]).is_err());
    Ok(())
}

#[test]
fn cli_roundtrip_checks_inputs_and_does_not_replace_outputs() -> Result<()> {
    let s = Scratch::new();
    let root = &s.0;
    let distribution = root.join("distribution");
    std::fs::create_dir(&distribution).unwrap();
    let raw = archive(&[("assets/demo/panel.png", b"panel")]);
    let item = install(&distribution, 7, &raw);
    write_new(
        &root.join("files.json"),
        &serde_json::to_vec(&[item]).unwrap(),
    )?;
    write_new(&root.join("plan.json"), &plan(7).encode()?)?;
    let run = |args: &[&str], accept: bool| {
        let result = std::process::Command::new(env!("CARGO_BIN_EXE_relay-archive"))
            .current_dir(root)
            .args(args)
            .output()
            .unwrap();
        assert_eq!(
            result.status.success(),
            accept,
            "{args:?} stdout={} stderr={}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
    };
    let index_args = [
        "index",
        "--distribution",
        "distribution",
        "--plan",
        "plan.json",
        "--out",
        "approved.lock",
    ];
    run(&index_args, true);
    run(&index_args, false);
    let digest = sha256(&read_config(&root.join("approved.lock"))?);
    run(
        &[
            "verify",
            "--distribution",
            "distribution",
            "--manifest",
            "approved.lock",
            "--pin",
            &digest,
        ],
        true,
    );
    run(
        &[
            "verify",
            "--distribution",
            "distribution",
            "--manifest",
            "approved.lock",
            "--pin",
            "not-a-pin",
        ],
        false,
    );
    run(
        &[
            "plan",
            "--manifest",
            "approved.lock",
            "--out",
            "reused.json",
        ],
        true,
    );
    let unpack = [
        "unpack",
        "--distribution",
        "distribution",
        "--manifest",
        "approved.lock",
        "--out",
        "ready",
    ];
    run(&unpack, true);
    run(&unpack, false);
    run(
        &[
            "match",
            "--distribution",
            "distribution",
            "--package",
            "ready",
            "--id",
            "7",
            "--out",
            "recovered.lock",
        ],
        true,
    );
    assert_eq!(
        read_config(&root.join("approved.lock"))?,
        read_config(&root.join("recovered.lock"))?
    );
    run(
        &[
            "verify",
            "--distribution",
            "distribution",
            "--manifest",
            "approved.lock",
            "--unrecognized",
            "value",
        ],
        false,
    );
    Ok(())
}

#[test]
fn metadata_is_explicit_pinned_and_bounded() -> Result<()> {
    let s = Scratch::new();
    let root = &s.0;
    let c = add(root, 1, b"payload");
    let mut m = index(root, &c, &plan(1), None)?;
    let mut meta = Sidecar {
        target: "screen.json".into(),
        text: "{}".into(),
        sha256: sha256(b"{}"),
    };
    m.metadata.push(meta.clone());
    m.validate()?;
    m.metadata[0].text = "{\"unsafe\":true}".into();
    assert!(load_verified(root, &m).is_err());
    m.metadata[0] = meta.clone();
    m.metadata.push(meta.clone());
    assert!(m.validate().is_err());
    meta.target = "../screen.json".into();
    m.metadata = vec![meta.clone()];
    assert!(m.validate().is_err());
    meta.target = "screen.json".into();
    meta.text = "not-json".into();
    meta.sha256 = sha256(meta.text.as_bytes());
    m.metadata = vec![meta.clone()];
    assert!(m.validate().is_err());
    meta.text = format!("\"{}\"", "x".repeat(MAX_SIDECAR_BYTES));
    meta.sha256 = sha256(meta.text.as_bytes());
    m.metadata = vec![meta];
    assert!(m.validate().is_err());
    Ok(())
}

#[test]
fn local_catalog_rejects_duplicate_ids_and_traversal() -> Result<()> {
    let s = Scratch::new();
    let root = &s.0;
    let bytes = archive(&[("assets/demo/panel.png", b"data")]);
    let record = install(root, 5, &bytes);
    let multiple = serde_json::to_vec(&[record.clone(), record.clone()]).unwrap();
    assert!(Catalog::parse(&multiple).is_err());
    for name in [
        "..\\5.jar",
        "../5.jar",
        "x:y.jar",
        "C:\\temp\\5.jar",
        "CON.jar",
    ] {
        let mut bad = record.clone();
        bad["fileName"] = name.into();
        let c = catalog(&[bad]);
        assert!(index(root, &c, &plan(5), None).is_err());
    }
    let mut bad = record.clone();
    bad["kind"] = "other".into();
    assert!(catalog(&[bad]).jar(5).is_err());
    Ok(())
}

#[test]
fn no_partial_distribution_when_a_package_directory_exceeds_the_scan_budget() {
    let scratch = Scratch::new();
    let sub = scratch.0.join("42");
    std::fs::create_dir(&sub).unwrap();
    for i in 0..257 {
        std::fs::write(sub.join(format!("{i}.txt")), b"").unwrap();
    }
    assert!(
        matches!(Distribution::open(&scratch.0,None),Err(e) if e=="package directory entry limit")
    );
}

#[test]
fn recipe_query_reports_missing_type_and_keeps_unresolved_conditions() -> Result<()> {
    let scratch = Scratch::new();
    let path = "data/example/recipe/paired.json";
    let doc=br##"{"type":"example:join","ingredients":[{"item":"sample:cog"},{"tag":"other:metal"}],"neoforge:conditions":[{}]}"##;
    let jar = archive(&[(path, doc)]);
    std::fs::write(scratch.0.join("example.jar"), jar).unwrap();
    let mut dist = Distribution::open(&scratch.0, None)?;
    assert_eq!(dist.recipe_candidates("").unwrap_err(), "empty recipe type");
    assert_eq!(
        dist.recipe_candidates("example:join")?,
        vec![(
            path.into(),
            vec!["sample:cog".into()],
            vec!["#other:metal".into()],
            true
        )]
    );
    Ok(())
}
