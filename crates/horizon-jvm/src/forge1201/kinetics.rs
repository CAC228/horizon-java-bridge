//! A batch of Create devices from one resident level. Recompute when the
//! topology changes or a water wheel's flow changes.

use crate::{Bridge, Loader, describe};
use jni::objects::{GlobalRef, JFloatArray, JString, JValue};
use std::collections::{BTreeMap, VecDeque};

const CLASS: &str = "dev/horizonlab/forge1201/Kinetics";
type Link = (usize, usize, f32);

/// Position, registry path, axis or facing, belt segment and signed flow score.
pub type Device<'a> = ([i32; 3], &'a str, &'a str, &'a str, i32);

/// Input item to (output item, recipe ID). The static table is populated
/// alongside the Forge content export, before the first level tick.
pub type PressRecipes = BTreeMap<String, (String, String)>;

pub fn press_recipes() -> Result<PressRecipes, String> {
    let bridge = bridge().ok_or("missing Forge bridge")?;
    let json = recipe_json(bridge, "dev/horizonlab/forge1201/Pressing")?;
    serde_json::from_str(&json).map_err(|e| format!("Create pressing recipes: {e}"))
}

pub fn cooking_recipes() -> Result<String, String> {
    let bridge = crate::get()
        .filter(|b| matches!(b.loader, Loader::Forge1201))
        .ok_or("missing Forge bridge")?;
    recipe_json(bridge, "dev/horizonlab/forge1201/Cooking")
}

fn recipe_json(bridge: &Bridge, name: &str) -> Result<String, String> {
    let mut env = bridge
        .vm()
        .attach_current_thread_permanently()
        .map_err(|e| format!("attach: {e}"))?;
    let json = env
        .with_local_frame(8, |env| -> jni::errors::Result<String> {
            let class = bridge.find_class(env, name)?;
            let table = JString::from(
                env.call_static_method(class, "recipes", "()Ljava/lang/String;", &[])?
                    .l()?,
            );
            Ok(env.get_string(&table)?.into())
        })
        .map_err(|e| describe(&mut env, e))?;
    Ok(json)
}

/// True only for the Forge JVM with Create loaded.
pub fn enabled() -> bool {
    bridge().is_some()
}

fn bridge() -> Option<&'static Bridge> {
    crate::get().filter(|b| {
        matches!(b.loader, Loader::Forge1201) && b.mods().iter().any(|id| id.starts_with("create "))
    })
}

/// One connected component must have a consistent speed at every shaft.
/// In this prototype an incompatible loop or opposed motors stall that component.
fn solve(drivers: &[f32], links: &[Link]) -> Result<(Vec<f32>, Vec<bool>), String> {
    let n = drivers.len();
    let mut edges = vec![Vec::new(); n];
    for &(a, b, ratio) in links {
        if a >= n || b >= n || !ratio.is_finite() || ratio == 0.0 {
            return Err("invalid Create kinetic link".into());
        }
        edges[a].push((b, ratio));
        edges[b].push((a, ratio.recip()));
    }
    let mut rpm = vec![0.0; n];
    let mut stalled = vec![false; n];
    let mut visited = vec![false; n];
    let mut queue = VecDeque::new();
    let mut component = Vec::new();
    for (root, &speed) in drivers.iter().enumerate() {
        if speed == 0.0 || visited[root] {
            continue;
        }
        queue.push_back(root);
        visited[root] = true;
        rpm[root] = speed;
        component.clear();
        let mut conflict = false;
        while let Some(i) = queue.pop_front() {
            component.push(i);
            if drivers[i] != 0.0 && drivers[i] != rpm[i] {
                conflict = true;
            }
            for &(j, ratio) in &edges[i] {
                let next = rpm[i] * ratio;
                conflict |= !next.is_finite() || next == 0.0;
                if visited[j] {
                    conflict |= rpm[j] != next;
                } else {
                    visited[j] = true;
                    rpm[j] = next;
                    queue.push_back(j);
                }
            }
        }
        if conflict {
            for &i in &component {
                rpm[i] = 0.0;
                stalled[i] = true;
            }
        }
    }
    Ok((rpm, stalled))
}

/// Holds the mod's actual KineticBlockEntities for this layout. A new layout
/// replaces this handle so removed and unloaded blocks cannot keep powering it.
pub struct Transmission {
    entities: GlobalRef,
    /// Values read back with Create's getSpeed, in the order of the input.
    pub rpm: Vec<f32>,
    pub stalled: Vec<bool>,
    /// Blocks per tick along a belt's facing, or cycle units per press tick.
    pub rates: Vec<f32>,
    /// Full cycle from the installed mod, zero for layouts with no presses.
    pub press_cycle: u32,
}

impl Transmission {
    pub fn build(parts: &[Device<'_>]) -> Result<Self, String> {
        let bridge = bridge().ok_or("Forge 1.20.1 with Create is not running")?;
        let mut env = bridge
            .vm()
            .attach_current_thread_permanently()
            .map_err(|e| format!("attach: {e}"))?;
        let input = serde_json::to_string(parts).map_err(|e| e.to_string())?;
        let (entities, json) = env
            .with_local_frame(16, |env| -> jni::errors::Result<(GlobalRef, String)> {
                let class = bridge.find_class(env, CLASS)?;
                let input = env.new_string(input)?;
                let obj = env
                    .call_static_method(
                        class,
                        "build",
                        "(Ljava/lang/String;)Ldev/horizonlab/forge1201/Kinetics;",
                        &[JValue::Object(&input)],
                    )?
                    .l()?;
                let layout = JString::from(
                    env.call_method(&obj, "layout", "()Ljava/lang/String;", &[])?
                        .l()?,
                );
                Ok((env.new_global_ref(obj)?, env.get_string(&layout)?.into()))
            })
            .map_err(|e| describe(&mut env, e))?;
        let (drivers, links, press_cycle): (Vec<f32>, Vec<Link>, u32) =
            serde_json::from_str(&json).map_err(|e| format!("Create drive layout: {e}"))?;
        if drivers.len() != parts.len() {
            return Err("Create returned the wrong number of parts".into());
        }
        let (target, stalled) = solve(&drivers, &links)?;
        let mut drive = Self {
            entities,
            rpm: Vec::new(),
            stalled,
            rates: Vec::new(),
            press_cycle,
        };
        drive.rpm = drive.exchange(Some(&target))?;
        if drive.rpm.len() != 2 * target.len() || !drive.rpm.iter().all(|n| n.is_finite()) {
            return Err("Invalid speeds or rates returned by Create".into());
        }
        drive.rates = drive.rpm.split_off(target.len());
        if drive.rpm != target {
            return Err("Create did not accept the requested speeds".into());
        }
        Ok(drive)
    }

    /// Re-read the live entities independently of the cached values.
    pub fn read_back(&self) -> Result<Vec<f32>, String> {
        self.exchange(None)
    }

    fn exchange(&self, speeds: Option<&[f32]>) -> Result<Vec<f32>, String> {
        let bridge = bridge().ok_or("missing Forge bridge")?;
        let mut env = bridge
            .vm()
            .attach_current_thread_permanently()
            .map_err(|e| format!("attach: {e}"))?;
        env.with_local_frame(8, |env| -> jni::errors::Result<_> {
            let obj = self.entities.as_obj();
            let result = if let Some(values) = speeds {
                let array = env.new_float_array(values.len() as i32)?;
                env.set_float_array_region(&array, 0, values)?;
                env.call_method(obj, "apply", "([F)[F", &[JValue::Object(&array)])?
            } else {
                env.call_method(obj, "speeds", "()[F", &[])?
            };
            let array = JFloatArray::from(result.l()?);
            let mut rpm = vec![0.0; env.get_array_length(&array)? as usize];
            env.get_float_array_region(&array, 0, &mut rpm)?;
            Ok(rpm)
        })
        .map_err(|e| describe(&mut env, e))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signs_and_ratios_propagate_in_both_directions() {
        let links = [(0, 1, 1.0), (1, 2, -1.0), (2, 3, -0.5)];
        let (rpm, blocked) = solve(&[16.0, 0.0, 0.0, 0.0], &links).unwrap();
        assert_eq!(rpm, [16.0, 16.0, -16.0, 8.0]);
        assert!(!blocked.contains(&true));
        let (rpm, _) = solve(&[0.0, 0.0, 0.0, -8.0], &links).unwrap();
        assert_eq!(rpm, [-16.0, -16.0, 16.0, -8.0]);
        let (rpm, _) = solve(&[16.0, 0.0, 0.0, 0.0], &links[1..]).unwrap();
        assert_eq!(rpm, [16.0, 0.0, 0.0, 0.0]);
    }

    #[test]
    fn a_conflicting_cycle_stalls_only_its_component() {
        let (rpm, blocked) = solve(
            &[16.0, 0.0, 0.0, 4.0, 0.0],
            &[(0, 1, -1.0), (1, 2, -1.0), (2, 0, -1.0), (3, 4, 2.0)],
        )
        .unwrap();
        assert_eq!(rpm, [0.0, 0.0, 0.0, 4.0, 8.0]);
        assert_eq!(blocked, [true, true, true, false, false]);
    }

    #[test]
    fn motors_must_agree_and_invalid_edges_are_errors() {
        let edge = [(0, 1, -1.0)];
        assert_eq!(solve(&[8., -8.], &edge).unwrap().0, [8., -8.]);
        assert_eq!(solve(&[8., 8.], &edge).unwrap().1, [true, true]);
        assert!(solve(&[8.], &edge).is_err());
        assert!(solve(&[8., 0.], &[(0, 1, 0.)]).is_err());
    }
}
