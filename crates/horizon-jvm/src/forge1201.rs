//! Forge 47.x in Horizon's Java 17 VM. Developer prototype, one fresh game folder per run.
//! The launcher's module layer is essential: a flat class path cannot run ModLauncher.
//! See docs/java-bridge-1201.md.

use crate::{
    BRIDGE, Bridge, Loader, STARTING, boot, create_vm, describe, option_path, plain_path, strings,
};
use jni::objects::{JString, JValue};
use serde_json::Value;
use std::path::{Component, Path, PathBuf};

pub mod kinetics;

pub fn active() -> bool {
    crate::get().is_some_and(|b| matches!(b.loader, Loader::Forge1201))
}

/// FML resolves duplicate IDs before it registers content. The porter's
/// output directory is keyed by ID, so a second jar must not overwrite
/// the selected version just because its filename sorted last.
pub(crate) fn selected_jars<'a>(
    entries: impl Iterator<Item = (&'a str, &'a str)>,
    loaded: &[String],
) -> Result<Vec<bool>, String> {
    let entries = entries.collect::<Vec<_>>();
    let mut groups = std::collections::BTreeMap::<&str, Vec<usize>>::new();
    for (i, (id, _)) in entries.iter().enumerate() {
        if !id.is_empty() {
            groups.entry(id).or_default().push(i);
        }
    }
    let mut selected = vec![true; entries.len()];
    for (id, indices) in groups {
        if indices.len() < 2 {
            continue;
        }
        let version = loaded
            .iter()
            .filter_map(|s| s.split_once(' '))
            .find(|(key, _)| *key == id)
            .map(|(_, version)| version);
        let mut matched = 0;
        for i in indices {
            selected[i] = Some(entries[i].1) == version;
            matched += usize::from(selected[i]);
        }
        if matched != 1 {
            return Err(format!(
                "ambiguous duplicate Forge jars for {id}, keep only the version selected by FML ({version:?})"
            ));
        }
    }
    Ok(selected)
}

pub(crate) const BOOT: &str = "dev/horizonlab/bridge/forge1201/ForgeBoot";
const MAIN: &str = "cpw.mods.bootstraplauncher.BootstrapLauncher";
const PLATFORM: &str = "forge1201-platform.jar";

struct Launch {
    options: Vec<String>,
    args: Vec<String>,
}

fn paths(root: &Path, list: &str, sep: char) -> Result<String, String> {
    let mut files = Vec::new();
    for file in list.split(sep) {
        let path = Path::new(file);
        if !file.starts_with("libraries/")
            || !file.ends_with(".jar")
            || file.contains(['\\', ':', ';'])
            || path
                .components()
                .any(|c| !matches!(c, Component::Normal(_)))
        {
            return Err(format!("invalid Forge library path: {file}"));
        }
        let full = root.join(path);
        if !full.is_file() {
            return Err(format!("missing Forge library: {}", full.display()));
        }
        files.push(option_path(&full)?);
    }
    std::env::join_paths(files)
        .map_err(|e| format!("Forge class path: {e}"))?
        .into_string()
        .map_err(|_| "non-Unicode library path".into())
}

/// Installer paths are relative to the install, even when the game runs elsewhere.
/// JNI requires a single option for '--add-opens=...' and '--module-path=...'.
fn parse_launch(root: &Path, text: &str, sep: char) -> Result<Launch, String> {
    let mut words = text.split_whitespace();
    let mut options = Vec::new();
    loop {
        let flag = words.next().ok_or("missing Forge BootstrapLauncher")?;
        if flag == MAIN {
            break;
        }
        let option = match flag {
            "-p" | "--module-path" => format!(
                "--module-path={}",
                paths(root, words.next().ok_or("missing module path")?, sep)?
            ),
            "--add-modules" | "--add-opens" | "--add-exports" => format!(
                "{flag}={}",
                words.next().ok_or("missing module option value")?
            ),
            "-DlibraryDirectory=libraries" => format!(
                "-DlibraryDirectory={}",
                option_path(&root.join("libraries"))?.display()
            ),
            "-Djava.net.preferIPv6Addresses=system" => flag.into(),
            _ if flag.starts_with("-DignoreList=") => format!("{flag},forge1201-boot.jar"),
            _ if flag.starts_with("-DlegacyClassPath=") => format!(
                "-DlegacyClassPath={}",
                paths(root, flag.split_once('=').unwrap().1, sep)?
            ),
            _ => return Err(format!("unsupported Forge launch option: {flag}")),
        };
        options.push(option);
    }
    let args: Vec<_> = words.collect();
    let value = |key| args.chunks_exact(2).find(|p| p[0] == key).map(|p| p[1]);
    if args.len() != 10
        || value("--launchTarget") != Some("forgeserver")
        || value("--fml.mcVersion") != Some("1.20.1")
        || value("--fml.forgeGroup") != Some("net.minecraftforge")
        || !value("--fml.forgeVersion").is_some_and(|v| v.starts_with("47."))
        || value("--fml.mcpVersion").is_none()
    {
        return Err("expected Forge 47.x for Minecraft 1.20.1 (forgeserver)".into());
    }
    for key in [
        "--module-path=",
        "-DlibraryDirectory=",
        "-DlegacyClassPath=",
    ] {
        if options.iter().filter(|o| o.starts_with(key)).count() != 1 {
            return Err(format!("expected exactly one {key} in Forge install"));
        }
    }
    Ok(Launch {
        options,
        args: args.into_iter().map(str::to_string).collect(),
    })
}

fn launch(root: &Path) -> Result<Launch, String> {
    let dir = root.join("libraries/net/minecraftforge/forge");
    let (name, sep) = if cfg!(windows) {
        ("win_args.txt", ';')
    } else {
        ("unix_args.txt", ':')
    };
    let mut installs = Vec::new();
    for entry in std::fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))? {
        let entry = entry.map_err(|e| e.to_string())?;
        if entry
            .file_name()
            .to_string_lossy()
            .starts_with("1.20.1-47.")
            && entry.path().join(name).is_file()
        {
            installs.push(entry.path().join(name));
        }
    }
    let [path] = installs.as_slice() else {
        return Err(format!(
            "expected one Forge 1.20.1-47.x server installation in {}",
            dir.display()
        ));
    };
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    parse_launch(root, &text, sep)
}

/// A Fabric-only jar can belong to a Forge pack if the pack supplies its
/// own Connector dependency locator. Never infer that from the filename.
fn check_jars(jars: &[PathBuf]) -> Result<(), String> {
    let mut fabric = None;
    let mut connector = false;
    for path in jars {
        let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let zip = zip::ZipArchive::new(file).map_err(|e| format!("{}: {e}", path.display()))?;
        connector |= zip
            .index_for_name("org/sinytra/connector/locator/ConnectorLocator.class")
            .is_some()
            && zip
                .index_for_name(
                    "META-INF/services/net.minecraftforge.forgespi.locating.IDependencyLocator",
                )
                .is_some();
        if zip.index_for_name("META-INF/mods.toml").is_none() {
            if zip.index_for_name("fabric.mod.json").is_some() {
                fabric.get_or_insert(path);
                continue;
            }
            for (marker, loader) in [
                ("quilt.mod.json", "Quilt"),
                ("META-INF/neoforge.mods.toml", "NeoForge"),
            ] {
                if zip.index_for_name(marker).is_some() {
                    return Err(format!(
                        "{} is for {loader}, expected a Forge 1.20.1 jar",
                        path.display()
                    ));
                }
            }
        }
    }
    if let Some(path) = fabric
        && !connector
    {
        return Err(format!(
            "{} is for Fabric, expected a Forge 1.20.1 jar or an installed Sinytra Connector",
            path.display()
        ));
    }
    Ok(())
}

/// Starts only FML's loading stages. The returned report is built from ModList and ForgeRegistries.
/// The caller provides a new game directory, never a player's existing instance.
pub fn start(
    home: &Path,
    install: &Path,
    game: &Path,
    jars: &[PathBuf],
) -> Result<(&'static Bridge, Value), String> {
    let _guard = STARTING.lock().unwrap_or_else(|e| e.into_inner());
    if BRIDGE.get().is_some() {
        return Err("another JVM is already running".into());
    }
    let absolute = |p: &Path| {
        std::path::absolute(p)
            .map(|p| plain_path(&p))
            .map_err(|e| e.to_string())
    };
    let root = absolute(install)?;
    let game = absolute(game)?;
    let mut launch = launch(&root)?;
    let boot_jar = root.join("horizon/forge1201-boot.jar");
    let platform = root.join("horizon").join(PLATFORM);
    if !platform.is_file() || !boot_jar.is_file() {
        return Err("run tools/java_bridge/forge1201/prepare.py to build Forge support".into());
    }
    let release = std::fs::read_to_string(home.join("release"))
        .map_err(|e| format!("Java home {}: {e}", home.display()))?;
    if !release.lines().any(|l| l.starts_with("JAVA_VERSION=\"17.")) {
        return Err("Forge 1.20.1 requires a Java 17 home".into());
    }
    check_jars(jars)?;
    std::fs::create_dir(&game)
        .map_err(|e| format!("expected a new game folder {}: {e}", game.display()))?;
    let mods = game.join("mods");
    std::fs::create_dir(&mods).map_err(|e| e.to_string())?;
    for jar in std::iter::once(&platform).chain(jars) {
        let target = mods.join(jar.file_name().ok_or("jar without a name")?);
        if target.exists() {
            return Err(format!("duplicate jar: {}", target.display()));
        }
        std::fs::copy(jar, &target).map_err(|e| format!("{}: {e}", jar.display()))?;
    }
    launch
        .args
        .extend(["--gameDir".into(), game.to_string_lossy().into_owned()]);
    let log = crate::write_jar(&game, "log4j2-horizon.xml", crate::LOG4J_CONFIG.as_bytes())?;
    let local_boot = game.join("forge1201-boot.jar");
    std::fs::copy(&boot_jar, &local_boot).map_err(|e| format!("{}: {e}", boot_jar.display()))?;
    let vm = create_vm(home, &[local_boot], None, &log, &launch.options)?;
    let mut env = vm
        .attach_current_thread_permanently()
        .map_err(|e| format!("attach: {e}"))?;
    let java_version = boot(&mut env, jars).map_err(|e| describe(&mut env, e))?;
    let json = env
        .with_local_frame(12, |env| -> jni::errors::Result<String> {
            let args = strings(env, &launch.args)?;
            let result = env
                .call_static_method(
                    BOOT,
                    "start",
                    "([Ljava/lang/String;)Ljava/lang/String;",
                    &[JValue::Object(&args)],
                )?
                .l()?;
            let result = JString::from(result);
            Ok(env.get_string(&result)?.into())
        })
        .map_err(|e| describe(&mut env, e))?;
    let report: Value = serde_json::from_str(&json).map_err(|e| format!("Forge report: {e}"))?;
    let loaded = report["mods"].as_object().ok_or("missing mod list")?;
    if report["mods"]["minecraft"] != "1.20.1"
        || !loaded.contains_key("horizon_forge1201")
        || !report["mods"]["forge"]
            .as_str()
            .is_some_and(|v| v.starts_with("47."))
    {
        return Err("unexpected Minecraft, Forge or platform in mod list".into());
    }
    let mods = loaded
        .iter()
        .map(|(id, v)| format!("{} {}", id, v.as_str().unwrap_or_default()))
        .collect();
    let bridge = BRIDGE.get_or_init(|| Bridge {
        vm,
        java_version,
        home: home.to_path_buf(),
        mods,
        loader: Loader::Forge1201,
        class_archive: None,
    });
    Ok((bridge, report))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn with_libraries(test: impl FnOnce(&Path)) {
        let time = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap();
        let root = std::env::temp_dir().join(format!(
            "horizon forge {} {}",
            std::process::id(),
            time.as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        fs::create_dir(root.join("libraries")).unwrap();
        for name in ["a.jar", "b.jar"] {
            fs::write(root.join("libraries").join(name), []).unwrap();
        }
        test(&root);
        for name in ["a.jar", "b.jar"] {
            fs::remove_file(root.join("libraries").join(name)).unwrap();
        }
        fs::remove_dir(root.join("libraries")).unwrap();
        fs::remove_dir(root).unwrap();
    }

    fn fixture(sep: char) -> String {
        format!(
            "-p libraries/a.jar{sep}libraries/b.jar\n--add-opens java.base/java.lang=ALL-UNNAMED
            -DlibraryDirectory=libraries -DlegacyClassPath=libraries/a.jar
            -DignoreList=a.jar {MAIN} --launchTarget forgeserver
            --fml.forgeVersion 47.4.32 --fml.mcVersion 1.20.1
            --fml.forgeGroup net.minecraftforge --fml.mcpVersion 20230612.114412"
        )
    }

    #[test]
    fn installer_paths_and_vm_options_work_in_a_directory_with_spaces() {
        with_libraries(|root| {
            for sep in [';', ':'] {
                let launch = parse_launch(root, &fixture(sep), sep).unwrap();
                let module_path = launch.options[0].strip_prefix("--module-path=").unwrap();
                let paths: Vec<_> = std::env::split_paths(module_path).collect();
                assert_eq!(
                    paths,
                    [root.join("libraries/a.jar"), root.join("libraries/b.jar")]
                );
                assert_eq!(
                    launch.options[1],
                    "--add-opens=java.base/java.lang=ALL-UNNAMED"
                );
                assert_eq!(launch.options[4], "-DignoreList=a.jar,forge1201-boot.jar");
                assert_eq!(launch.args.len(), 10);
            }
        });
    }

    #[test]
    fn rejects_missing_or_escaping_libraries_wrong_targets_and_foreign_flags() {
        with_libraries(|root| {
            for (old, new) in [
                ("b.jar", "missing.jar"),
                ("b.jar", "../a.jar"),
                ("b.jar", "../libraries/a.jar"),
                ("forgeserver", "forgeclient"),
                ("1.20.1", "1.21.1"),
                ("47.4.32", "48.1.0"),
                ("-p ", "-javaagent:Foo.jar -p "),
                ("-p ", "-p libraries/a.jar -p "),
            ] {
                assert!(
                    parse_launch(root, &fixture(';').replace(old, new), ';').is_err(),
                    "{new}"
                );
            }
        });
    }

    #[test]
    fn carry_only_the_version_chosen_by_fml() {
        let jars = [("idas", "1.11.1"), ("single", "1"), ("idas", "1.10.3")];
        let loaded = ["idas 1.11.1".to_string()];
        assert_eq!(
            selected_jars(jars.into_iter(), &loaded).unwrap(),
            [true, true, false]
        );
        assert_eq!(
            selected_jars(jars.into_iter().rev(), &loaded).unwrap(),
            [false, true, true]
        );
        assert!(selected_jars(jars.into_iter(), &[]).is_err());
        assert!(selected_jars([jars[0], jars[0]].into_iter(), &loaded).is_err());
    }

    #[test]
    fn rejects_fabric_only_but_accepts_multiloader_jars() {
        with_libraries(|root| {
            let path = root.join("libraries/a.jar");
            assert!(check_jars(std::slice::from_ref(&path)).is_err());
            for forge in [false, true] {
                let mut jar = zip::ZipWriter::new(fs::File::create(&path).unwrap());
                jar.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
                    .unwrap();
                if forge {
                    jar.start_file(
                        "META-INF/mods.toml",
                        zip::write::SimpleFileOptions::default(),
                    )
                    .unwrap();
                }
                jar.finish().unwrap();
                assert_eq!(check_jars(std::slice::from_ref(&path)).is_ok(), forge);
                let locator = root.join("libraries/b.jar");
                let mut jar = zip::ZipWriter::new(fs::File::create(&locator).unwrap());
                for entry in [
                    "org/sinytra/connector/locator/ConnectorLocator.class",
                    "META-INF/services/net.minecraftforge.forgespi.locating.IDependencyLocator",
                ] {
                    jar.start_file(entry, zip::write::SimpleFileOptions::default())
                        .unwrap();
                }
                jar.finish().unwrap();
                assert!(check_jars(&[path.clone(), locator]).is_ok());
            }
        });
    }
}
