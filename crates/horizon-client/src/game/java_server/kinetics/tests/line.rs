//! A water-powered press and a horizontal belt across a chunk boundary.
use super::*;
use horizon_client::entities::ItemEntity;
use horizon_world::nbt::Tag;

const WHEEL: Pos = [14, 64, 3];
const DRIVE: Pos = [14, 64, 4];
const FEED: Pos = [14, 64, 6];
const CENTER: Pos = [16, 64, 6];
const END: Pos = [18, 64, 6];
const PRESS: Pos = [16, 66, 6];
const WATER: Pos = [15, 64, 3];
const REVERSE: Pos = [13, 64, 3];
const GEARS: [Pos; 5] = [
    [14, 64, 5],
    [14, 65, 5],
    [15, 65, 5],
    [16, 65, 5],
    [16, 66, 5],
];

fn drop_at(id: u32, name: &str, count: i32, x: f64) -> ItemEntity {
    let pos = [x, 64.8125, 6.5];
    let tag = Tag::compound([
        (
            "Pos",
            Tag::List(pos.into_iter().map(|n| Tag::Double(n.to_bits())).collect()),
        ),
        (
            "Item",
            Tag::compound([("id", Tag::String(name.into())), ("count", Tag::Int(count))]),
        ),
        ("OnGround", Tag::Byte(1)),
    ]);
    horizon_client::entity_nbt::item_entity_from_nbt(&tag, id, 0.0).unwrap()
}

fn water(registry: &BlockRegistry, level: u32) -> BlockStateId {
    let mut state = registry
        .state(registry.default_state("minecraft:water").unwrap())
        .unwrap()
        .clone();
    state.properties.insert("level".into(), level.to_string());
    registry.id(&state).unwrap()
}

pub(super) fn run(registry: &BlockRegistry, fluids: &FluidResources, report: &mut Value) {
    let air = BlockStateId(0);
    let mut world = World::new(air, 0);
    for cx in [0, 1] {
        world.chunks.insert((cx, 0), Arc::new(Chunk::empty(cx, 0)));
    }
    let shaft = find(registry, ("shaft", "z"));
    let gear = find(registry, ("cogwheel", "z"));
    let wheel = find(registry, ("water_wheel", "south"));
    let large = find(registry, ("large_water_wheel", "z"));
    let press = find(registry, ("mechanical_press", "north"));
    let falling = water(registry, 8);
    let still = water(registry, 0);
    assert_eq!(
        placement(registry, press, air, Direction::Up, false),
        Some(press)
    );
    assert_eq!(
        placement(registry, wheel, shaft, Direction::South, false),
        Some(wheel)
    );
    set(&mut world, FEED, shaft);
    set(&mut world, END, find(registry, ("shaft", "x")));
    assert!(belts::plan(&world, registry, FEED, END, |_| true).is_none());
    set(&mut world, END, shaft);
    set(&mut world, CENTER, gear);
    assert!(belts::plan(&world, registry, FEED, END, |_| true).is_none());
    assert_eq!(world.block(14, 64, 6), shaft);
    set(&mut world, CENTER, air);
    assert!(belts::plan(&world, registry, FEED, END, |p| p != CENTER).is_none());
    let belt = belts::plan(&world, registry, FEED, END, |_| true).unwrap();
    assert_eq!(belt.len(), 5);
    for change in &belt {
        set(&mut world, change.pos, change.after);
    }
    for p in GEARS {
        set(&mut world, p, gear);
    }
    for (p, s) in [
        (WHEEL, wheel),
        (DRIVE, shaft),
        (PRESS, press),
        (WATER, still),
    ] {
        set(&mut world, p, s);
    }
    let mut drives = Drives::default();
    let tick = |d: &mut Drives, w: &World| d.tick(DIM, w, registry, fluids).unwrap();
    let advance = |d: &mut Drives, w: &World, items: &mut [ItemEntity], n: u32| {
        for _ in 0..n {
            tick(d, w);
            d.levels.get_mut(DIM).unwrap().convey(
                w,
                items,
                d.recipes.as_ref().unwrap(),
                |_| Some(64),
                |_, _| true,
            );
        }
    };
    tick(&mut drives, &world);
    snapshot(
        &drives,
        report,
        "still_water",
        &[(WHEEL, 0.), (FEED, 0.), (PRESS, 0.)],
    );
    set(&mut world, WATER, falling);
    tick(&mut drives, &world);
    snapshot(
        &drives,
        report,
        "water_drive",
        &[
            (WHEEL, -8.),
            (DRIVE, -8.),
            (FEED, -8.),
            (CENTER, -8.),
            (END, -8.),
            (PRESS, -8.),
        ],
    );
    let level = &drives.levels[DIM];
    let speed = level.motion[&FEED].rate;
    let rate = level.motion[&PRESS].rate;
    let cycle = level.drive.as_ref().unwrap().press_cycle;
    assert!(speed > 0. && rate > 0. && cycle > 0);
    let duration = cycle.div_ceil(rate as u32);
    let recipes = drives.recipes.as_ref().unwrap();
    assert_eq!(recipes["minecraft:iron_ingot"].0, "create:iron_sheet");
    assert_eq!(recipes["minecraft:copper_ingot"].0, "create:copper_sheet");
    assert_eq!(recipes["minecraft:dirt"].0, "minecraft:dirt_path");
    assert!(!recipes.contains_key("aether:aether_dirt"));
    report["line"] = json!({"recipes":recipes,"press_cycle":cycle,"press_rate":rate,
        "duration_ticks":duration,"belt_blocks_per_tick":speed});
    set(&mut world, REVERSE, falling);
    tick(&mut drives, &world);
    snapshot(
        &drives,
        report,
        "opposing_currents",
        &[(WHEEL, 0.), (PRESS, 0.)],
    );
    set(&mut world, WATER, air);
    let mut reversed = drop_at(3, "minecraft:stick", 1, 17.5);
    advance(&mut drives, &world, std::slice::from_mut(&mut reversed), 15);
    assert!(reversed.position.x < 17.3);
    snapshot(
        &drives,
        report,
        "reversed_water",
        &[(WHEEL, 8.), (PRESS, 8.)],
    );
    set(&mut world, REVERSE, air);
    set(&mut world, WHEEL, large);
    set(&mut world, [16, 64, 3], falling);
    tick(&mut drives, &world);
    snapshot(
        &drives,
        report,
        "large_wheel",
        &[(WHEEL, -4.), (PRESS, -4.)],
    );
    set(&mut world, [16, 64, 3], air);
    set(&mut world, WHEEL, wheel);
    set(&mut world, [14, 65, 3], still);
    set(&mut world, [15, 65, 3], water(registry, 2));
    tick(&mut drives, &world);
    snapshot(
        &drives,
        report,
        "horizontal_current",
        &[(WHEEL, -8.), (PRESS, -8.)],
    );
    set(&mut world, [14, 65, 3], air);
    set(&mut world, [15, 65, 3], air);
    set(&mut world, WATER, falling);
    let mut cargo = [drop_at(4, "minecraft:iron_ingot", 3, 14.5)];
    advance(&mut drives, &world, &mut cargo, 30);
    let moving = cargo[0].position.x;
    assert!((14.99..15.01).contains(&moving));
    set(&mut world, DRIVE, air);
    advance(&mut drives, &world, &mut cargo, 60);
    assert_eq!(cargo[0].position.x, moving);
    snapshot(
        &drives,
        report,
        "drive_cut",
        &[(WHEEL, -8.), (CENTER, 0.), (PRESS, 0.)],
    );
    set(&mut world, DRIVE, shaft);
    set(&mut world, GEARS[2], air);
    advance(&mut drives, &world, &mut cargo, duration + 100);
    snapshot(
        &drives,
        report,
        "press_disconnected",
        &[(CENTER, -8.), (PRESS, 0.)],
    );
    assert_eq!(cargo[0].position.x, 16.5);
    assert_eq!(&*cargo[0].stack.item, "minecraft:iron_ingot");
    set(&mut world, GEARS[2], gear);
    advance(&mut drives, &world, &mut cargo, duration - 1);
    assert_eq!(&*cargo[0].stack.item, "minecraft:iron_ingot");
    set(&mut world, WATER, air);
    advance(&mut drives, &world, &mut cargo, 30);
    assert_eq!(&*cargo[0].stack.item, "minecraft:iron_ingot");
    set(&mut world, WATER, falling);
    advance(&mut drives, &world, &mut cargo, 1);
    assert_eq!(&*cargo[0].stack.item, "create:iron_sheet");
    advance(&mut drives, &world, &mut cargo, 120);
    assert!(cargo[0].position.x > 18.49);
    assert_eq!((cargo[0].id, cargo[0].stack.count), (4, 3));
    report["line"]["processed"] = json!({"from":"minecraft:iron_ingot","to":cargo[0].stack.item.as_ref(),
        "count":cargo[0].stack.count,"x":cargo[0].position.x,"entity_id":cargo[0].id});
    snapshot(
        &drives,
        report,
        "press_resumed",
        &[(CENTER, -8.), (PRESS, -8.)],
    );
    set(&mut world, CENTER, air);
    let x = cargo[0].position.x;
    advance(&mut drives, &world, &mut cargo, 60);
    assert_eq!(cargo[0].position.x, x);
    assert!(!drives.levels[DIM].motion.contains_key(&FEED));
    snapshot(&drives, report, "split_belt", &[(WHEEL, -8.), (PRESS, -8.)]);
    set(&mut world, CENTER, belt[2].after);
    let chunk = world.chunks.remove(&(1, 0)).unwrap();
    assert!(belts::plan(&world, registry, FEED, END, |_| true).is_none());
    tick(&mut drives, &world);
    assert!(!drives.levels[DIM].motion.contains_key(&FEED));
    world.chunks.insert((1, 0), chunk);
    tick(&mut drives, &world);
    snapshot(
        &drives,
        report,
        "belt_restored",
        &[(END, -8.), (PRESS, -8.)],
    );
    let mut copper = [drop_at(5, "minecraft:copper_ingot", 1, 16.5)];
    advance(&mut drives, &world, &mut copper, duration - 1);
    advance(&mut drives, &world, &mut [], 1);
    assert!(drives.levels[DIM].jobs.is_empty());
    copper[0].id = 6;
    advance(&mut drives, &world, &mut copper, 1);
    assert_eq!(&*copper[0].stack.item, "minecraft:copper_ingot");
    advance(&mut drives, &world, &mut copper, duration - 1);
    assert_eq!(&*copper[0].stack.item, "create:copper_sheet");
    let mut bypass = [
        drop_at(7, "minecraft:iron_ingot", 1, 16.5),
        drop_at(8, "minecraft:stick", 1, 16.5),
    ];
    bypass[0].stack.damage = 1;
    advance(&mut drives, &world, &mut bypass, duration + 1);
    assert_eq!(&*bypass[0].stack.item, "minecraft:iron_ingot");
    assert_eq!(bypass[0].stack.damage, 1);
    assert_eq!(&*bypass[1].stack.item, "minecraft:stick");
    assert!(bypass.iter().all(|i| i.position.x > 18.));
    report["line"]["checked"] = json!([
        "copper",
        "pickup_cancels_job",
        "unsupported_input",
        "damaged_input",
        "invalid_endpoints",
        "protected_path",
        "blocked_path",
        "unload",
        "pause_resume",
        "cut_and_reconnect"
    ]);
}
