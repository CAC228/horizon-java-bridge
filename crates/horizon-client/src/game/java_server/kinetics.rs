//! The Forge 1.20.1 prototype's Create drives. Each level owns its own layout.
//! Chunk revisions catch direct writes, bulk edits, unloads and chunks read from a save.
//! Only a changed kinetic layout or wheel torque crosses JNI.
use super::Game;
use horizon_client::{chunk::Chunk, motion::FluidResources, text::Text, world::World};
use horizon_core::geometry::Direction;
use horizon_jvm::forge1201::kinetics::{self, Transmission};
use horizon_world::{
    fluid::FluidKind,
    registry::{BlockRegistry, BlockStateId},
};
use std::collections::{BTreeMap, HashMap};

mod belts;
#[cfg(test)]
mod tests;
mod transport;
pub(in crate::game) mod visuals;

type Pos = [i32; 3];
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Part {
    name: &'static str,
    axis: &'static str,
    segment: &'static str,
}
type Column = (u64, Vec<(Pos, Part)>);

#[derive(Default)]
pub(super) struct Drives {
    states: Vec<Option<Part>>,
    levels: HashMap<String, Level>,
    recipes: Option<kinetics::PressRecipes>,
    anchors: HashMap<Option<u128>, (String, Pos)>,
}

#[derive(Default)]
struct Level {
    columns: HashMap<(i32, i32), Column>,
    motion: BTreeMap<Pos, Rotation>,
    drive: Option<Transmission>,
    jobs: HashMap<Pos, transport::Job>,
}

struct Rotation {
    part: Part,
    rpm: f32,
    degrees: f32,
    travel: f32,
    stalled: bool,
    flow: i32,
    rate: f32,
}

fn part(registry: &BlockRegistry, state: u32) -> Option<Part> {
    let block = registry.state(BlockStateId(state))?;
    let name = match block.name.as_str() {
        "create:cogwheel" => "cogwheel",
        "create:large_cogwheel" => "large_cogwheel",
        "create:shaft" => "shaft",
        "create:creative_motor" => "creative_motor",
        "create:water_wheel" => "water_wheel",
        "create:large_water_wheel" if block.properties.get("extension")? == "false" => {
            "large_water_wheel"
        }
        "create:mechanical_press" => "mechanical_press",
        "create:belt" if block.properties.get("slope")? == "horizontal" => "belt",
        _ => return None,
    };
    let (key, values): (_, &[&'static str]) = match name {
        "creative_motor" | "water_wheel" => {
            ("facing", &["up", "down", "north", "south", "east", "west"])
        }
        "mechanical_press" | "belt" => ("facing", &["north", "south", "east", "west"]),
        _ => ("axis", &["x", "y", "z"]),
    };
    let value = block.properties.get(key)?;
    let axis = values.iter().copied().find(|&v| v == value)?;
    let segment = if name == "belt" {
        let part = block.properties.get("part")?;
        ["start", "middle", "pulley", "end"]
            .into_iter()
            .find(|s| *s == part)?
    } else {
        ""
    };
    Some(Part {
        name,
        axis,
        segment,
    })
}

/// Orient by the clicked face. A cog beside a cog inherits its axis, and
/// a motor placed against a relay faces into it. Sneaking forces the face.
pub(in crate::game) fn placement(
    registry: &BlockRegistry,
    state: BlockStateId,
    hit: BlockStateId,
    face: Direction,
    sneaking: bool,
) -> Option<BlockStateId> {
    let kind = part(registry, state.0)?.name;
    if kind == "belt" {
        return None;
    }
    let neighbour = if sneaking {
        None
    } else {
        part(registry, hit.0).map(|p| (p.name, p.axis))
    };
    let (key, value) = if matches!(kind, "creative_motor" | "water_wheel" | "mechanical_press") {
        let facing = match (kind, neighbour, face) {
            ("creative_motor", Some(_), _) => face.opposite(),
            ("mechanical_press", _, Direction::Up | Direction::Down) => Direction::North,
            _ => face,
        };
        (
            "facing",
            ["down", "up", "north", "south", "west", "east"][facing as usize],
        )
    } else {
        let axis = match (kind, neighbour) {
            ("cogwheel" | "large_cogwheel", Some(("cogwheel" | "large_cogwheel", axis))) => axis,
            _ => match face {
                Direction::Down | Direction::Up => "y",
                Direction::North | Direction::South => "z",
                Direction::West | Direction::East => "x",
            },
        };
        ("axis", axis)
    };
    let mut block = registry.state(state)?.clone();
    block.properties.insert(key.into(), value.into());
    registry.id(&block)
}

/// Sum tangential currents along the positive rotation axis. Still water
/// contributes nothing and equally opposed currents cancel.
fn wheel_flow(world: &World, fluids: &FluidResources, pos: Pos, part: Part) -> i32 {
    let radius = match part.name {
        "water_wheel" => 1,
        "large_water_wheel" => 2,
        _ => return 0,
    };
    let (a, b) = match part.axis {
        "east" | "west" | "x" => (1, 2),
        "up" | "down" | "y" => (2, 0),
        _ => (0, 1),
    };
    let mut score = 0;
    for (radial, tangent, sign) in [(a, b, 1), (b, a, -1)] {
        for side in [-1, 1] {
            let mut p = pos;
            p[radial] += side * radius;
            let water = fluids.fluid(world.block(p[0], p[1], p[2]));
            if !water.kind().same_family(FluidKind::Water) {
                continue;
            }
            let current = if tangent == 1 && water.falling() {
                -1.0
            } else {
                horizon_client::entities::fluid_flow(world, fluids, p)[tangent]
            };
            if current.abs() > 0.0001 {
                score += sign * side * current.signum() as i32;
            }
        }
    }
    score
}

fn scan(chunk: &Chunk, states: &[Option<Part>]) -> Vec<(Pos, Part)> {
    let kinetic = |id: u32| states.get(id as usize).copied().flatten();
    let mut parts = Vec::new();
    for (sy, section) in chunk.sections.iter().enumerate() {
        if !section.blocks.maybe_has(|id| kinetic(id).is_some()) {
            continue;
        }
        let mut ids = [0; 4096];
        section.unpack(&mut ids);
        for (i, id) in ids.into_iter().enumerate() {
            if let Some(part) = kinetic(id) {
                let i = i as i32;
                let x = chunk.x * 16 + (i & 15);
                let y = chunk.min_y() + sy as i32 * 16 + (i >> 8);
                let z = chunk.z * 16 + ((i >> 4) & 15);
                parts.push(([x, y, z], part));
            }
        }
    }
    parts
}

impl Level {
    fn tick(
        &mut self,
        world: &World,
        states: &[Option<Part>],
        fluids: &FluidResources,
    ) -> Result<(), String> {
        let mut changed = false;
        self.columns.retain(|key, (_, parts)| {
            let present = world.chunks.contains_key(key);
            changed |= !present && !parts.is_empty();
            present
        });
        for (&key, chunk) in &world.chunks {
            let rev = chunk.block_revision.get();
            let (last, old) = self.columns.entry(key).or_default();
            if *last == rev {
                continue;
            }
            *last = rev;
            let new = scan(chunk, states);
            if *old != new {
                *old = new;
                changed = true;
            }
        }
        // A current can change on either side of a chunk boundary without
        // adding or removing kinetic devices.
        if changed
            || self
                .motion
                .iter()
                .any(|(&pos, r)| r.flow != wheel_flow(world, fluids, pos, r.part))
        {
            let mut parts: BTreeMap<_, _> = self
                .columns
                .values()
                .flat_map(|(_, column)| column.iter().copied())
                .collect();
            belts::keep_complete(&mut parts);
            let previous = std::mem::take(&mut self.motion);
            self.drive = None;
            if parts.is_empty() {
                self.jobs.clear();
                return Ok(());
            }
            let rows: Vec<_> = parts
                .iter()
                .map(|(&pos, &p)| {
                    (
                        pos,
                        p.name,
                        p.axis,
                        p.segment,
                        wheel_flow(world, fluids, pos, p),
                    )
                })
                .collect();
            let drive = Transmission::build(&rows).inspect_err(|_| {
                self.jobs.clear();
                self.columns.clear();
            })?;
            for (i, (pos, part)) in parts.into_iter().enumerate() {
                let prev = previous.get(&pos).filter(|r| r.part == part);
                self.motion.insert(
                    pos,
                    Rotation {
                        part,
                        rpm: drive.rpm[i],
                        degrees: prev.map_or(0., |r| r.degrees),
                        travel: prev.map_or(0., |r| r.travel),
                        stalled: drive.stalled[i],
                        flow: rows[i].4,
                        rate: drive.rates[i],
                    },
                );
            }
            self.drive = Some(drive);
        }
        // 360 degrees per turn and 20 game ticks per second.
        for r in self.motion.values_mut() {
            r.degrees = (r.degrees + r.rpm * (360. / (60. * 20.))).rem_euclid(360.);
            if r.part.name == "belt" {
                r.travel = (r.travel + r.rate.clamp(-0.5, 0.5)).rem_euclid(1.);
            }
        }
        Ok(())
    }
}

impl Drives {
    fn tick(
        &mut self,
        dim: &str,
        world: &World,
        registry: &BlockRegistry,
        fluids: &FluidResources,
    ) -> Result<(), String> {
        if self.states.is_empty() {
            self.states = (0..registry.len() as u32)
                .map(|id| part(registry, id))
                .collect();
        }
        if self.recipes.is_none() {
            self.recipes = Some(kinetics::press_recipes()?);
        }
        if !self.levels.contains_key(dim) {
            self.levels.insert(dim.to_owned(), Level::default());
        }
        self.levels
            .get_mut(dim)
            .unwrap()
            .tick(world, &self.states, fluids)
    }
}

impl Game<'_> {
    pub(super) fn tick_create_drives(&mut self) {
        let dim = self.dim.id();
        let ticking = self.entity_ticking_area();
        let drives = &mut self.mods.java.drives;
        if let Err(e) = drives.tick(
            dim,
            &self.world,
            self.pack.assets.registry,
            &self.res.motion().fluids,
        ) {
            log::warn!("Create transmission update failed: {e}");
            return;
        }
        let items = self
            .world_tables
            .as_ref()
            .map_or_else(|| self.res.items(), |t| &t.items);
        drives.levels.get_mut(dim).unwrap().convey(
            &self.world,
            &mut self.dropped,
            drives.recipes.as_ref().unwrap(),
            |id| items.get(id).map(|i| i.max_stack as u32),
            ticking,
        );
        if visuals::enabled() {
            visuals::publish(dim, &drives.levels[dim]);
        }
    }

    /// Handle a main-hand interaction on the player's authoritative server.
    pub(in crate::game) fn use_create(
        &mut self,
        pos: Pos,
        allowed: impl Fn(&Self, Pos) -> bool,
    ) -> bool {
        if self.remote.is_some() || !kinetics::enabled() || self.spectator() {
            return false;
        }
        if let Some(held) = self.held() {
            if &*held.item == "create:belt_connector" {
                return self.connect_belt(pos, allowed);
            }
            return self.feed_belt(pos);
        }
        let Some(r) = self
            .mods
            .java
            .drives
            .levels
            .get(self.dim.id())
            .and_then(|level| level.motion.get(&pos))
        else {
            return false;
        };
        let message = if r.stalled {
            Text::translate_with_fallback("horizon.create.stalled", "0 RPM ⚠", &[])
        } else {
            Text::translate_with_fallback(
                "horizon.create.rpm",
                "%s RPM",
                &[Text::literal(format!("{:+}", r.rpm))],
            )
        };
        self.create_message(message)
    }

    fn create_message(&mut self, message: Text) -> bool {
        if let Some(uuid) = self.lan_acting_uuid {
            self.native_action_bar(uuid, message)
        } else if self.options.dedicated.is_none() {
            self.titles.set_overlay(message, false);
            true
        } else {
            false
        }
    }
}
