//! Straight horizontal belt runs and two-click connector placement.
use super::*;
use std::collections::BTreeSet;

const MAX_SPAN: i32 = 20;

pub(super) fn direction(facing: &str) -> (i32, i32) {
    match facing {
        "east" => (1, 0),
        "west" => (-1, 0),
        "south" => (0, 1),
        "north" => (0, -1),
        _ => unreachable!("horizontal belts have horizontal facings"),
    }
}

/// A missing end, a gap or an unloaded section stops the entire belt. Keep
/// the blocks themselves so that loading the adjacent column repairs the run.
pub(super) fn keep_complete(parts: &mut BTreeMap<Pos, Part>) {
    let mut valid = BTreeSet::new();
    for (&[x, y, z], start) in parts.iter().filter(|(_, p)| p.segment == "start") {
        let (dx, dz) = direction(start.axis);
        let at = |i| [x + dx * i, y, z + dz * i];
        for i in 1..=MAX_SPAN {
            let Some(p) = parts.get(&at(i)) else { break };
            if p.axis != start.axis {
                break;
            }
            match p.segment {
                "end" => {
                    valid.extend((0..=i).map(at));
                    break;
                }
                "middle" | "pulley" => (),
                _ => break,
            }
        }
    }
    parts.retain(|pos, p| p.name != "belt" || valid.contains(pos));
}

#[derive(Clone, Copy)]
pub(super) struct Change {
    pub pos: Pos,
    pub before: BlockStateId,
    pub after: BlockStateId,
}

fn shaft(registry: &BlockRegistry, state: BlockStateId, axis: &str) -> bool {
    registry.state(state).is_some_and(|s| {
        s.name == "create:shaft"
            && s.properties.get("axis").is_some_and(|v| v == axis)
            && s.properties.get("waterlogged").is_none_or(|v| v == "false")
    })
}

/// Validate the entire run before touching the world or the held stack.
pub(super) fn plan(
    world: &World,
    registry: &BlockRegistry,
    [x, y, z]: Pos,
    end: Pos,
    allowed: impl Fn(Pos) -> bool,
) -> Option<Vec<Change>> {
    let (dx, dz) = (end[0] - x, end[2] - z);
    let span = dx.abs().max(dz.abs());
    if end[1] != y || !(1..=MAX_SPAN).contains(&span) {
        return None;
    }
    let (axis, facing) = match (dx.signum(), dz.signum()) {
        (1, 0) => ("z", "east"),
        (-1, 0) => ("z", "west"),
        (0, 1) => ("x", "south"),
        (0, -1) => ("x", "north"),
        _ => return None,
    };
    let air = registry.default_state("minecraft:air")?;
    let mut belt = registry
        .state(registry.default_state("create:belt")?)?
        .clone();
    belt.properties.insert("facing".into(), facing.into());
    belt.properties.insert("slope".into(), "horizontal".into());
    let mut changes = Vec::new();
    for i in 0..=span {
        let (px, pz) = (x + dx.signum() * i, z + dz.signum() * i);
        if !world.loaded(px, pz) || !allowed([px, y, pz]) {
            return None;
        }
        let before = world.block(px, y, pz);
        let pulley = shaft(registry, before, axis);
        let segment = if i == 0 && pulley {
            "start"
        } else if i == span && pulley {
            "end"
        } else if i == 0 || i == span {
            return None;
        } else if pulley {
            "pulley"
        } else if before == air {
            "middle"
        } else {
            return None;
        };
        belt.properties.insert("part".into(), segment.into());
        changes.push(Change {
            pos: [px, y, pz],
            before,
            after: registry.id(&belt)?,
        });
    }
    Some(changes)
}

impl Game<'_> {
    pub(super) fn connect_belt(&mut self, pos: Pos, allowed: impl Fn(&Self, Pos) -> bool) -> bool {
        let player = self.lan_acting_uuid;
        let first = self.mods.java.drives.anchors.remove(&player);
        if !self.may_build() || self.held().is_none_or(|s| s.count == 0) {
            return false;
        }
        let registry = self.pack.assets.registry;
        let state = self.world.block(pos[0], pos[1], pos[2]);
        if !shaft(registry, state, "x") && !shaft(registry, state, "z") {
            return false;
        }
        let dim = self.dim.id();
        let Some((_, start)) = first.filter(|(d, _)| d == dim) else {
            self.mods
                .java
                .drives
                .anchors
                .insert(player, (dim.to_owned(), pos));
            return self.create_message(Text::translate_with_fallback(
                "horizon.create.belt.start",
                "① → ②",
                &[],
            ));
        };
        let Some(changes) = plan(&self.world, registry, start, pos, |p| {
            allowed(self, p) && self.border.contains(f64::from(p[0]), f64::from(p[2]))
        }) else {
            return self.create_message(Text::translate_with_fallback(
                "horizon.create.belt.invalid",
                "① ✕ ②",
                &[],
            ));
        };
        let read = |g: &Self, p: Pos| g.world.block(p[0], p[1], p[2]);
        for (i, c) in changes.iter().enumerate() {
            if read(self, c.pos) != c.before
                || self.level_set(c.pos, c.after).is_err()
                || read(self, c.pos) != c.after
            {
                for old in changes[..=i].iter().rev() {
                    if read(self, old.pos) == old.after {
                        let _ = self.level_set(old.pos, old.before);
                    }
                }
                return false;
            }
        }
        self.consume_held();
        self.create_message(Text::translate_with_fallback(
            "horizon.create.belt.built",
            "① ━ ② ✓",
            &[],
        ));
        true
    }
}
