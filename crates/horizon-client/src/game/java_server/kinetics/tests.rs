//! Standalone end-to-end run. The Forge JVM and Horizon chunk map are real.
//! Run with the complete prepared host registry when supplied, or a small test registry.
use super::*;
use serde_json::{Value, json};
use std::{fs, path::Path, sync::Arc};

mod line;

const DIM: &str = "minecraft:overworld";
const MOTOR: Pos = [-1, 64, 5];
const SHAFT: Pos = [-1, 64, 6];
const INPUT: Pos = [-1, 64, 7];
const MIDDLE: Pos = [0, 64, 7];
const OUTPUT: Pos = [1, 65, 7];

fn registry() -> BlockRegistry {
    if let Some(base) = std::env::var_os("HORIZON_FORGE1201_TEST_RESOURCES") {
        return host_registry(Path::new(&base));
    }
    let folders = crate::game::java_mods::java_content(Path::new("empty-resources"));
    let create = folders
        .iter()
        .find(|f| f.join("data/create/horizon/block/cogwheel.json").is_file())
        .expect("supply Create for Forge 1.20.1 in --mods");
    let package = horizon_mods::Package::read(create).unwrap();
    let content = horizon_mods::Content::read(create, &package.manifest).unwrap();
    let mut rows = vec![json!(["minecraft:air", true, false, "", "minecraft:air"])];
    let mut defaults = json!({"minecraft:air":0});
    defaults["minecraft:water"] = json!(rows.len());
    for level in 0..16 {
        rows.push(json!(["minecraft:water",false,false,"",{"id":"minecraft:water","properties":{"level":level.to_string()}}]));
    }
    for part in [
        "cogwheel",
        "large_cogwheel",
        "shaft",
        "creative_motor",
        "belt",
        "water_wheel",
        "large_water_wheel",
        "mechanical_press",
    ] {
        let id = format!("create:{part}");
        let block = content.blocks.iter().find(|b| b.id == id).unwrap();
        assert!(!block.states.is_empty(), "missing states for {id}");
        for (i, state) in block.states.iter().enumerate() {
            if i == 0 || state.default {
                defaults[&id] = json!(rows.len());
            }
            rows.push(json!([id,false,false,"",{"id":id,"properties":state.properties}]));
        }
    }
    BlockRegistry::from_facts_json(
        serde_json::to_vec(&json!({"states":rows,"defaults":defaults}))
            .unwrap()
            .as_slice(),
    )
    .unwrap()
}

/// Run the same overlay builder as the game. A declarations-only check cannot
/// catch an invalid reference to a vanilla shape from a different game version.
fn host_registry(base: &Path) -> BlockRegistry {
    use horizon_client::mod_content::{self, ContentMod};
    let known = mod_content::known_components(base).unwrap();
    let mut mods = Vec::new();
    for folder in crate::game::java_mods::java_content(base) {
        let package = horizon_mods::Package::read(&folder).unwrap();
        let content = horizon_mods::Content::read(&folder, &package.manifest).unwrap();
        let candidate = ContentMod {
            id: package.manifest.id,
            content,
        };
        mod_content::accept_mod(&mut mods, candidate, &known).unwrap();
    }
    let merged = mod_content::resource_root(base, &mods, Path::new("test-overlay")).unwrap();
    assert_ne!(merged, base, "no mod content in host registry");
    let file = fs::File::open(merged.join("facts.json")).unwrap();
    let registry = BlockRegistry::from_facts_json(std::io::BufReader::new(file)).unwrap();
    for block in mods.iter().flat_map(|m| &m.content.blocks) {
        assert!(
            registry.default_state(&block.id).is_some(),
            "lost {}",
            block.id
        );
    }
    registry
}

fn find(registry: &BlockRegistry, expected: (&str, &str)) -> BlockStateId {
    let id = (0..registry.len() as u32)
        .find(|&id| {
            part(registry, id).is_some_and(|p| (p.name, p.axis) == expected)
                && registry
                    .state(BlockStateId(id))
                    .unwrap()
                    .properties
                    .get("waterlogged")
                    .is_none_or(|v| v == "false")
        })
        .unwrap();
    BlockStateId(id)
}

fn set(world: &mut World, [x, y, z]: Pos, state: BlockStateId) {
    world.set(x, y, z, state).unwrap();
}

fn snapshot(drives: &Drives, report: &mut Value, name: &str, expected: &[(Pos, f32)]) {
    let level = &drives.levels[DIM];
    let actual = level.drive.as_ref().unwrap().read_back().unwrap();
    let mut readings = Vec::new();
    assert_eq!(level.motion.len(), actual.len());
    for ((&pos, r), rpm) in level.motion.iter().zip(actual) {
        assert_eq!(r.rpm, rpm, "{name} at {pos:?}");
        readings.push(
            json!({"pos":pos,"part":r.part.name,"orientation":r.part.axis,
            "segment":r.part.segment, "rate":r.rate,"flow":r.flow,
            "rpm":rpm,"degrees":r.degrees,"stalled":r.stalled}),
        );
    }
    eprintln!("Create {name}: {readings:?}");
    for &(pos, rpm) in expected {
        assert_eq!(level.motion[&pos].rpm, rpm, "{name} at {pos:?}");
    }
    report["scenarios"][name] = json!(readings);
}

#[test]
#[ignore = "requires a dedicated scratch run via tools/java_bridge/forge1201/run.py --kinetics"]
fn forge1201_gears() {
    assert!(std::env::var_os("HORIZON_FORGE1201").is_some());
    let registry = registry();
    let facts = horizon_client::blocks::BlockFacts {
        states: Vec::new(),
        air: BlockStateId(0),
        woods: Default::default(),
    };
    let fluids = FluidResources::from_registry(&registry, &facts, &Default::default()).unwrap();
    assert!(kinetics::enabled());
    let air = BlockStateId(0);
    let cog = find(&registry, ("cogwheel", "z"));
    let large = find(&registry, ("large_cogwheel", "z"));
    let shaft = find(&registry, ("shaft", "z"));
    let south = find(&registry, ("creative_motor", "south"));
    let north = find(&registry, ("creative_motor", "north"));
    let place = |id: &str, hit, face, sneak| {
        let default = registry.default_state(id).unwrap();
        placement(&registry, default, hit, face, sneak).unwrap()
    };
    assert_eq!(place("create:cogwheel", cog, Direction::East, false), cog);
    assert_eq!(
        place("create:cogwheel", cog, Direction::East, true),
        find(&registry, ("cogwheel", "x"))
    );
    assert_eq!(place("create:shaft", air, Direction::North, false), shaft);
    assert_eq!(
        place("create:creative_motor", shaft, Direction::North, false),
        south
    );
    assert_eq!(
        place("create:creative_motor", shaft, Direction::North, true),
        north
    );
    assert!(placement(&registry, air, cog, Direction::Up, false).is_none());
    let mut world = World::new(air, 0);
    for cx in [-1, 0] {
        world.chunks.insert((cx, 0), Arc::new(Chunk::empty(cx, 0)));
    }
    let mut drives = Drives::default();
    let mut report =
        json!({"mods":horizon_jvm::get().unwrap().mods(), "ticks_per_second":20, "scenarios":{}});
    report["registry"] = json!({
        "host_overlay": std::env::var_os("HORIZON_FORGE1201_TEST_RESOURCES").is_some(),
        "states": registry.len(),
    });
    let tick = |d: &mut Drives, w: &World| d.tick(DIM, w, &registry, &fluids).unwrap();
    for (pos, id) in [
        (MOTOR, south),
        (SHAFT, shaft),
        (INPUT, cog),
        (MIDDLE, cog),
        (OUTPUT, large),
    ] {
        set(&mut world, pos, id);
    }
    for _ in 0..20 {
        tick(&mut drives, &world);
    }
    snapshot(
        &drives,
        &mut report,
        "connected",
        &[
            (MOTOR, 16.),
            (SHAFT, 16.),
            (INPUT, 16.),
            (MIDDLE, -16.),
            (OUTPUT, 8.),
        ],
    );
    for (pos, angle) in [(INPUT, 96.), (MIDDLE, 264.), (OUTPUT, 48.)] {
        assert!((drives.levels[DIM].motion[&pos].degrees - angle).abs() < 0.002);
    }
    drives
        .tick(
            "minecraft:the_nether",
            &World::new(air, 0),
            &registry,
            &fluids,
        )
        .unwrap();
    assert!(drives.levels["minecraft:the_nether"].motion.is_empty());

    set(&mut world, SHAFT, air);
    for _ in 0..20 {
        tick(&mut drives, &world);
    }
    snapshot(
        &drives,
        &mut report,
        "shaft_removed",
        &[(MOTOR, 16.), (INPUT, 0.), (MIDDLE, 0.), (OUTPUT, 0.)],
    );
    assert!((drives.levels[DIM].motion[&INPUT].degrees - 96.).abs() < 0.002);

    set(&mut world, SHAFT, shaft);
    set(&mut world, MIDDLE, find(&registry, ("cogwheel", "x")));
    tick(&mut drives, &world);
    snapshot(
        &drives,
        &mut report,
        "wrong_axis",
        &[(INPUT, 16.), (MIDDLE, 0.), (OUTPUT, 0.)],
    );
    set(&mut world, MIDDLE, air);
    tick(&mut drives, &world);
    snapshot(
        &drives,
        &mut report,
        "gear_removed",
        &[(INPUT, 16.), (OUTPUT, 0.)],
    );
    assert!(!drives.levels[DIM].motion.contains_key(&MIDDLE));

    set(&mut world, MIDDLE, cog);
    tick(&mut drives, &world);
    snapshot(
        &drives,
        &mut report,
        "reconnected",
        &[(INPUT, 16.), (MIDDLE, -16.), (OUTPUT, 8.)],
    );
    let chunk = world.chunks.remove(&(-1, 0)).unwrap();
    tick(&mut drives, &world);
    snapshot(
        &drives,
        &mut report,
        "source_unloaded",
        &[(MIDDLE, 0.), (OUTPUT, 0.)],
    );
    world.chunks.insert((-1, 0), chunk);
    tick(&mut drives, &world);
    snapshot(
        &drives,
        &mut report,
        "source_reloaded",
        &[(MIDDLE, -16.), (OUTPUT, 8.)],
    );

    // Both motors try to turn their respective small cogs in the same direction.
    set(&mut world, [0, 64, 6], south);
    tick(&mut drives, &world);
    snapshot(
        &drives,
        &mut report,
        "opposed_motors",
        &[(INPUT, 0.), (MIDDLE, 0.), (OUTPUT, 0.)],
    );
    assert!(drives.levels[DIM].motion.values().all(|r| r.stalled));
    set(&mut world, [0, 64, 6], air);
    set(&mut world, MOTOR, air);
    set(&mut world, SHAFT, air);
    set(&mut world, [-1, 64, 8], north);
    tick(&mut drives, &world);
    snapshot(
        &drives,
        &mut report,
        "reversed",
        &[(INPUT, -16.), (MIDDLE, 16.), (OUTPUT, -8.)],
    );
    set(&mut world, [-1, 64, 8], air);
    set(&mut world, [1, 65, 6], south);
    tick(&mut drives, &world);
    snapshot(
        &drives,
        &mut report,
        "large_drives_small",
        &[(INPUT, 32.), (MIDDLE, -32.), (OUTPUT, 16.)],
    );
    set(&mut world, [1, 65, 6], air);
    tick(&mut drives, &world);
    snapshot(
        &drives,
        &mut report,
        "stopped",
        &[(INPUT, 0.), (MIDDLE, 0.), (OUTPUT, 0.)],
    );
    world.chunks.clear();
    tick(&mut drives, &world);
    assert!(drives.levels[DIM].drive.is_none());
    line::run(&registry, &fluids, &mut report);
    fs::write("kinetics.json", serde_json::to_vec_pretty(&report).unwrap()).unwrap();
}
