//! Offline CLI. No shell is invoked by this executable.
#![forbid(unsafe_code)]
use relay_archive::*;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = r#"relay-archive — explicitly selected local JAR members
  match  --distribution DIR --id ID [--id ID] --package DIR [--metadata FILE] --out NEW_LOCK
  index  --distribution DIR --plan PLAN [--package DIR] --out NEW_LOCK
  reindex --distribution DIR --manifest OLD_LOCK --replace OLD_ID:NEW_ID [--pin OLD_SHA256] --out NEW_LOCK
  plan   --manifest LOCK --out NEW_PLAN
  verify --distribution DIR --manifest LOCK [--pin SHA256] [--package DIR]
  unpack --distribution DIR --manifest LOCK [--pin SHA256] --out NEW_DIR

All archive commands check the local catalog. The default is files.json beside
distribution. Pass --catalog FILE to select another catalog. Repeated --metadata
arguments declare local JSON sidecars by file name. Output paths must be new.
"#;
fn run() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let Some(action) = args.next() else {
        print!("{USAGE}");
        return Ok(());
    };
    let cmd = action.to_str().ok_or("command encoding")?;
    if matches!(cmd, "--help" | "help" | "-h") {
        print!("{USAGE}");
        return Ok(());
    }
    let mut ids = Vec::new();
    let mut replacements = Vec::new();
    let mut metadata = Vec::new();
    let mut flags = BTreeMap::new();
    let required: &[&str] = match cmd {
        "match" => &["--distribution", "--package", "--out"],
        "index" => &["--distribution", "--plan", "--out"],
        "verify" => &["--distribution", "--manifest"],
        "unpack" | "reindex" => &["--distribution", "--manifest", "--out"],
        "plan" => &["--manifest", "--out"],
        _ => return Err(format!("unknown command {cmd}\n{USAGE}")),
    };
    while let Some(k) = args.next() {
        let key = k.to_str().ok_or("option encoding")?;
        let value = args
            .next()
            .ok_or_else(|| format!("missing value for {key}"))?;
        match key {
            "--replace" if cmd == "reindex" => {
                let (old, new) = value
                    .to_str()
                    .and_then(|s| s.split_once(':'))
                    .ok_or("expected --replace OLD_ID:NEW_ID")?;
                replacements.push((
                    old.parse().map_err(|_| "invalid old ID")?,
                    new.parse().map_err(|_| "invalid new ID")?,
                ));
            }
            "--id" if cmd == "match" => ids.push(
                value
                    .to_str()
                    .ok_or("ID encoding")?
                    .parse()
                    .map_err(|_| "invalid numeric ID")?,
            ),
            "--metadata" if cmd == "match" => {
                metadata.push(value.into_string().map_err(|_| "metadata name encoding")?)
            }
            _ if required.contains(&key)
                || cmd != "plan" && key == "--catalog"
                || matches!(cmd, "index" | "verify") && key == "--package"
                || matches!(cmd, "verify" | "unpack" | "reindex") && key == "--pin" =>
            {
                if flags.insert(key.to_owned(), PathBuf::from(value)).is_some() {
                    return Err(format!("duplicate option {key}"));
                }
            }
            _ => return Err(format!("unknown option {key} for {cmd}")),
        }
    }
    for &flag in required {
        if !flags.contains_key(flag) {
            return Err(format!("missing {flag} for {cmd}"));
        }
    }
    if cmd == "plan" {
        let manifest = Manifest::parse(&read_config(&flags["--manifest"])?)?;
        write_new(&flags["--out"], &manifest.plan().encode()?)?;
        println!("plan written to {}", flags["--out"].display());
        return Ok(());
    }
    let root = &flags["--distribution"];
    let catalog_path = flags
        .get("--catalog")
        .cloned()
        .unwrap_or_else(|| root.with_file_name("files.json"));
    let catalog = Catalog::parse(&read_config(&catalog_path)?)?;
    let package = flags.get("--package").map(|p| p.as_path());
    if matches!(cmd, "match" | "index" | "reindex") {
        let manifest = if cmd == "match" {
            match_package(root, &catalog, &ids, &flags["--package"], &metadata)?
        } else if cmd == "reindex" {
            let raw = read_config(&flags["--manifest"])?;
            if let Some(pin) = flags.get("--pin")
                && pin.to_str() != Some(sha256(&raw).as_str())
            {
                return Err("old manifest pin mismatch".into());
            }
            let old = Manifest::parse(&raw)?;
            let new = reindex(root, &catalog, &old, &replacements)?;
            let changed = new
                .files
                .iter()
                .filter(|n| {
                    !old.files
                        .iter()
                        .any(|o| o.source.target == n.source.target && o.sha256 == n.sha256)
                })
                .count();
            println!(
                "updated members={changed}, retained local metadata={}",
                new.metadata.len()
            );
            new
        } else {
            let plan = Plan::parse(&read_config(&flags["--plan"])?)?;
            index(root, &catalog, &plan, package)?
        };
        let raw = manifest.encode()?;
        let bundle = load_verified(root, &manifest)?;
        if let Some(dir) = package {
            bundle.check_package(dir)?;
        }
        write_new(&flags["--out"], &raw)?;
        println!(
            "manifest={} sha256={}",
            flags["--out"].display(),
            sha256(&raw)
        );
        report(&bundle, &manifest)
    } else {
        let raw = read_config(&flags["--manifest"])?;
        if let Some(pin) = flags.get("--pin")
            && pin.to_str() != Some(sha256(&raw).as_str())
        {
            return Err("manifest pin mismatch".into());
        }
        let manifest = Manifest::parse(&raw)?;
        manifest.check_catalog(&catalog)?;
        let bundle = load_verified(root, &manifest)?;
        if let Some(dir) = package {
            bundle.check_package(dir)?
        }
        if cmd == "unpack" {
            bundle.unpack_new(&flags["--out"])?
        }
        println!(
            "manifest={} sha256={}",
            flags["--manifest"].display(),
            sha256(&raw)
        );
        report(&bundle, &manifest)
    }
    Ok(())
}
fn report(bundle: &Bundle, manifest: &Manifest) {
    println!(
        "verified archives={} unique_classes={} original_members={} metadata={} output_bytes={}",
        manifest.jars.len(),
        bundle.vm().len(),
        manifest.files.len(),
        manifest.metadata.len(),
        bundle.files().map(|(_, b)| b.len()).sum::<usize>()
    )
}
fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("relay-archive: {error}");
            ExitCode::FAILURE
        }
    }
}
