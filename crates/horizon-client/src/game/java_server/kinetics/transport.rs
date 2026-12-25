//! Live item entities stay in Horizon. Never duplicate a stack into a second
//! inventory. The press keeps only the identity and progress of its current job.
use super::*;
use horizon_client::{entities::ItemEntity, items::ItemStack};
use std::sync::Arc;

pub(super) struct Job {
    id: u32,
    input: Arc<str>,
    count: u32,
    pub(super) elapsed: u32,
    present: bool,
}

fn output<'a>(recipes: &'a kinetics::PressRecipes, stack: &ItemStack) -> Option<&'a str> {
    if stack.extra.is_some() || stack.damage != 0 || stack.count == 0 {
        return None;
    }
    let (result, _) = recipes.get(&*stack.item)?;
    (result != &*stack.item).then_some(result)
}

impl Level {
    pub(super) fn convey(
        &mut self,
        world: &World,
        items: &mut [ItemEntity],
        recipes: &kinetics::PressRecipes,
        max_stack: impl Fn(&str) -> Option<u32>,
        ticking: impl Fn(i32, i32) -> bool,
    ) {
        let Some(drive) = self.drive.as_ref() else {
            return;
        };
        for job in self.jobs.values_mut() {
            job.present = false;
        }
        for item in items {
            if !item.on_ground || item.health <= 0 || item.stack.count == 0 {
                continue;
            }
            let x = item.position.x.floor() as i32;
            let y = (item.position.y - 0.125).floor() as i32;
            let z = item.position.z.floor() as i32;
            if !ticking(x, z) || item.position.y < f64::from(y) + 0.4 {
                continue;
            }
            let Some(belt) = self
                .motion
                .get(&[x, y, z])
                .filter(|r| r.part.name == "belt")
            else {
                continue;
            };
            let (dx, dz) = belts::direction(belt.part.axis);
            let (cx, cz) = (f64::from(x) + 0.5, f64::from(z) + 0.5);
            let offset =
                (item.position.x - cx) * f64::from(dx) + (item.position.z - cz) * f64::from(dz);
            let mut step = f64::from(belt.rate).clamp(-0.5, 0.5);
            // Capture at the center even if a fast belt crosses it in one tick.
            let crossing =
                offset.abs() < 1e-6 || (step != 0.0 && offset.signum() != (offset + step).signum());
            let press_pos = [x, y + 2, z];
            if crossing
                && let Some(press) = self
                    .motion
                    .get(&press_pos)
                    .filter(|r| r.part.name == "mechanical_press")
                && world.block(x, y + 1, z) == world.air
                && let Some(result) = output(recipes, &item.stack)
                && max_stack(result).is_some_and(|max| item.stack.count <= max)
            {
                let job = self.jobs.entry(press_pos).or_insert_with(|| Job {
                    id: item.id,
                    input: item.stack.item.clone(),
                    count: item.stack.count,
                    elapsed: 0,
                    present: false,
                });
                let mut finished = false;
                if job.id == item.id {
                    if job.input != item.stack.item || job.count != item.stack.count {
                        job.input = item.stack.item.clone();
                        job.count = item.stack.count;
                        job.elapsed = 0;
                    }
                    job.present = true;
                    if step != 0.0 && press.rate > 0.0 {
                        job.elapsed = job.elapsed.saturating_add(press.rate as u32);
                        if job.elapsed >= drive.press_cycle {
                            // One atomic 1:1 replacement. Preserve entity ID,
                            // pickup timer, ownership and the exact stack count.
                            item.stack.item = result.into();
                            item.needs_sync = true;
                            finished = true;
                            job.present = false;
                        }
                    }
                }
                if !finished {
                    step = -offset;
                }
            }
            // Let vanilla physics handle falling off an end, collisions,
            // pickups and merging. Do not push into a wall or an absent column.
            let ahead = offset + step + 0.125 * step.signum();
            if step != 0.0 && ahead.abs() >= 0.5 {
                let sign = ahead.signum() as i32;
                let (nx, nz) = (x + dx * sign, z + dz * sign);
                let next_belt = self
                    .motion
                    .get(&[nx, y, nz])
                    .is_some_and(|r| r.part.name == "belt");
                if !world.loaded(nx, nz)
                    || !ticking(nx, nz)
                    || world.block(nx, y + 1, nz) != world.air
                    || (!next_belt && world.block(nx, y, nz) != world.air)
                {
                    step = 0.0;
                }
            }
            let center = |d: f64| d.clamp(-step.abs(), step.abs());
            item.position.x += if dx == 0 {
                center(cx - item.position.x)
            } else {
                step * f64::from(dx)
            };
            item.position.z += if dz == 0 {
                center(cz - item.position.z)
            } else {
                step * f64::from(dz)
            };
            item.needs_sync |= step != 0.0 || item.velocity.x != 0.0 || item.velocity.z != 0.0;
            item.velocity.x = 0.0;
            item.velocity.z = 0.0;
        }
        // Removed, merged or picked up entities cannot finish a stale job.
        self.jobs.retain(|_, job| job.present);
    }
}

impl Game<'_> {
    /// Feed one plain ingredient with the main hand. Other items can also
    /// be dropped normally onto the belt and pass under the press unchanged.
    pub(super) fn feed_belt(&mut self, [x, y, z]: Pos) -> bool {
        let Some(stack) = self.held() else {
            return false;
        };
        let drives = &self.mods.java.drives;
        if !self.may_build()
            || !drives
                .levels
                .get(self.dim.id())
                .and_then(|l| l.motion.get(&[x, y, z]))
                .is_some_and(|r| r.part.name == "belt")
            || !part(self.pack.assets.registry, self.world.block(x, y, z).0)
                .is_some_and(|p| p.name == "belt")
            || drives
                .recipes
                .as_ref()
                .and_then(|r| output(r, stack))
                .is_none()
            || self.world.block(x, y + 1, z) != self.world.air
        {
            return false;
        }
        let mut input = stack.clone();
        input.count = 1;
        self.spawn_item(
            input,
            [f64::from(x) + 0.5, f64::from(y) + 1.05, f64::from(z) + 0.5],
            [0.0; 3],
            40,
        );
        if self.just_spawned_item().is_some() {
            self.consume_held();
        }
        true
    }
}
