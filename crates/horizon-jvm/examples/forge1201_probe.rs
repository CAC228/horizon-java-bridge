//! Forge loader probe. Run in a new scratch directory with the install and optional mods folder.
use horizon_jvm::forge1201;
use horizon_mods::{Content, Package};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

fn main() -> Result<(), String> {
    let mut args = std::env::args_os().skip(1);
    let install = PathBuf::from(args.next().ok_or("expected an install folder")?);
    let home = PathBuf::from(std::env::var_os("JAVA_HOME").ok_or("set JAVA_HOME to JDK 17")?);
    let jars = if let Some(dir) = args.next() {
        let jars = horizon_jvm::jars(Path::new(&dir));
        if jars.is_empty() {
            return Err("no .jar files found in the supplied directory".into());
        }
        jars
    } else {
        vec![install.join("horizon/forge1201-fixture.jar")]
    };
    if args.next().is_some() {
        return Err("usage: forge1201_probe INSTALL [MODS]".into());
    }
    horizon_jvm::set_log_sink(Some(|line| eprintln!("{line}")));
    let (bridge, mut report) = forge1201::start(&home, &install, Path::new("game"), &jars)?;
    bridge.check_class("net/minecraft/world/level/block/Block")?;
    println!("Forge loaded: {}", bridge.mods().join(", "));
    let out = std::env::current_dir().map_err(|e| e.to_string())?;
    std::fs::write(out.join("registries.json"), report.to_string()).map_err(|e| e.to_string())?;
    let folders = horizon_jvm::content::preview(&jars, &out.join("content"), &|s| println!("{s}"))?;
    let mut blocks = BTreeSet::new();
    let mut items = BTreeSet::new();
    for folder in folders {
        let package = Package::read(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        let content = Content::read(&folder, &package.manifest)
            .map_err(|e| format!("{}: {e}", folder.display()))?;
        let carry: serde_json::Value = serde_json::from_slice(
            &std::fs::read(folder.parent().unwrap().join("carry-report.json"))
                .map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        let upgraded = carry["recipes_upgraded"].as_u64().unwrap_or_default();
        let removed = carry["recipes_unregistered"].as_array().map_or(0, Vec::len);
        let mut skipped: Vec<_> = carry["outside"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|path| path.as_str())
            .filter(|path| {
                path.starts_with("data/") && path.contains("/recipes/") && path.ends_with(".json")
            })
            .chain(
                carry["recipes_unregistered"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|path| path.as_str()),
            )
            .collect();
        skipped.sort_unstable();
        report["differences"][&package.manifest.id] = carry["differences"].clone();
        report["skipped_recipes"][&package.manifest.id] = serde_json::json!(skipped);
        report["horizon"]["recipes"][&package.manifest.id] = serde_json::json!({
            "converted": upgraded.saturating_sub(removed as u64),
            "outside": skipped.len()
        });
        println!(
            "Horizon read {} blocks, {} standalone items from {}",
            content.blocks.len(),
            content.items.len(),
            package.manifest.id
        );
        for b in content.blocks {
            if b.item {
                items.insert(b.id.clone());
            }
            blocks.insert(b.id);
        }
        items.extend(content.items.into_iter().map(|item| item.id));
    }
    for (name, read) in [("blocks", blocks), ("items", items)] {
        let registered: BTreeSet<String> =
            serde_json::from_value(report[name].clone()).map_err(|e| e.to_string())?;
        report["horizon"][name] = serde_json::json!({
            "registered": registered.len(), "read": registered.intersection(&read).count(),
            "missing": registered.difference(&read).collect::<Vec<_>>(),
            "extra": read.difference(&registered).collect::<Vec<_>>()
        });
    }
    report["java"] = bridge.java_version().into();
    println!("Registry comparison: {}", report["horizon"]);
    std::fs::write(
        out.join("report.json"),
        serde_json::to_vec_pretty(&report).unwrap(),
    )
    .map_err(|e| e.to_string())?;
    horizon_jvm::exit(0, std::time::Duration::from_secs(10), || {});
    Ok(())
}
