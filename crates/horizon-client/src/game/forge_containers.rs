//! Dedicated-side Forge containers using Horizon's existing menu synchronization.
use super::Game;
use horizon_client::{
    containers::{ModBlockEntity, ModContainer},
    items::ItemStack,
    mod_api::NativeScreen,
};
use horizon_jvm::forge1201;
use horizon_world::nbt::Tag;
use std::sync::OnceLock;

pub(super) const POT: &str = "farmersdelight:cooking_pot";
const PROGRESS: &str = "HorizonCook";
const PRODUCT: &str = "HorizonDish";

pub(super) fn layout(name: &str) -> Option<(&'static str, usize)> {
    if !forge1201::active() {
        return None;
    }
    menu_for(name)
}

fn menu_for(name: &str) -> Option<(&'static str, usize)> {
    if name == POT {
        return Some(("minecraft:generic_3x3", 9));
    }
    let kind = name.strip_prefix("ironchest:")?;
    match kind.strip_prefix("trapped_").unwrap_or(kind) {
        "copper_chest" => Some(("minecraft:generic_9x5", 45)),
        "dirt_chest" => Some(("minecraft:generic_9x1", 9)),
        "iron_chest" => Some(("minecraft:generic_9x6", 54)),
        "gold_chest" => Some(("ironchest:gold", 81)),
        "diamond_chest" | "obsidian_chest" | "crystal_chest" => Some(("ironchest:expanded", 108)),
        _ => None,
    }
}

pub(super) fn screen(name: &str) -> Option<NativeScreen> {
    let (_, count) = layout(name)?;
    large_grid(count)
}

fn large_grid(count: usize) -> Option<NativeScreen> {
    let columns = match count {
        81 => 9,
        108 => 12,
        _ => return None,
    };
    let width = 14. + columns as f32 * 18.;
    Some(NativeScreen {
        width,
        height: 276.,
        inventory_x: (width - 160.) / 2.,
        inventory_y: 194.,
        slots: (0..count)
            .map(|i| {
                Some([
                    8. + (i % columns) as f32 * 18.,
                    18. + (i / columns) as f32 * 18.,
                ])
            })
            .collect(),
        ..Default::default()
    })
}

pub(super) fn container(name: &str) -> Option<ModContainer> {
    let (menu, slots) = layout(name)?;
    let all: Vec<_> = (0..slots).collect();
    let (inputs, outputs, faces) = if name == POT {
        (
            (0..6).chain([7]).collect(),
            vec![8],
            std::array::from_fn(|i| match i {
                0 => vec![8],
                1 => (0..6).collect(),
                _ => vec![7],
            }),
        )
    } else {
        (
            all.clone(),
            all.clone(),
            std::array::from_fn(|_| all.clone()),
        )
    };
    Some(ModContainer {
        slots,
        inputs,
        outputs,
        faces,
        menu: Some(menu.into()),
    })
}

#[derive(serde::Deserialize)]
struct Dish {
    slots: Vec<Vec<String>>,
    item: String,
    count: u32,
    ticks: i32,
    vessel: String,
}

type Slot = Option<ItemStack>;

fn plain(s: &ItemStack) -> bool {
    s.count > 0 && s.damage == 0 && s.extra.is_none()
}

// Shapeless recipe matching. Broad tags may overlap narrow tags. Each pot
// slot contributes exactly one unit, even if it holds a whole stack.
fn matches(inputs: &[&ItemStack], choices: &[Vec<String>], taken: u8) -> bool {
    let Some((first, rest)) = choices.split_first() else {
        return true;
    };
    inputs.iter().enumerate().any(|(i, s)| {
        let bit = 1 << i;
        taken & bit == 0
            && first.iter().any(|id| id == &*s.item)
            && matches(inputs, rest, taken | bit)
    })
}

fn consume(slot: &mut Slot) {
    let Some(s) = slot else { return };
    s.count -= 1;
    if s.count == 0 {
        *slot = match &*s.item {
            "minecraft:milk_bucket" | "minecraft:water_bucket" => {
                Some(ItemStack::new("minecraft:bucket", 1))
            }
            "minecraft:honey_bottle" => Some(ItemStack::new("minecraft:glass_bottle", 1)),
            _ => None,
        };
    }
}

fn tick(
    pot: &mut ModBlockEntity,
    hot: bool,
    recipes: &[Dish],
    limit: impl Fn(&str) -> Option<u32>,
) {
    if pot.items.len() != 9 || !hot {
        return;
    }
    let input: Vec<_> = pot.items[..6].iter().flatten().collect();
    let dish = recipes.iter().find(|r| {
        !input.is_empty()
            && input.len() == r.slots.len()
            && input.iter().all(|s| plain(s))
            && matches(&input, &r.slots, 0)
    });
    let Some(r) = dish else {
        pot.nbt.remove(&PROGRESS.into());
        pot.nbt.remove(&PRODUCT.into());
        return;
    };
    if !r.vessel.is_empty()
        && !pot.items[7]
            .as_ref()
            .is_some_and(|s| plain(s) && *s.item == r.vessel)
    {
        return;
    }
    let Some(max) = limit(&r.item) else { return };
    if r.count > max
        || pot.items[8]
            .as_ref()
            .is_some_and(|s| !plain(s) || *s.item != r.item || s.count > max - r.count)
    {
        return;
    }
    let elapsed = match (pot.nbt.get(&PRODUCT.into()), pot.nbt.get(&PROGRESS.into())) {
        (Some(Tag::String(id)), Some(Tag::Int(n)))
            if *id == horizon_world::nbt::JavaString::from(r.item.as_str()) =>
        {
            (*n).max(0)
        }
        _ => 0,
    };
    if elapsed.saturating_add(1) < r.ticks {
        pot.nbt
            .insert(PRODUCT.into(), Tag::String(r.item.as_str().into()));
        pot.nbt.insert(PROGRESS.into(), Tag::Int(elapsed + 1));
        return;
    }
    for slot in &mut pot.items[..6] {
        consume(slot);
    }
    if !r.vessel.is_empty() {
        consume(&mut pot.items[7]);
    }
    if let Some(output) = &mut pot.items[8] {
        output.count += r.count;
    } else {
        pot.items[8] = Some(ItemStack::new(r.item.as_str(), r.count));
    }
    pot.nbt.remove(&PROGRESS.into());
    pot.nbt.remove(&PRODUCT.into());
}

impl Game<'_> {
    pub(super) fn forge_menu(&mut self, p: [i32; 3]) -> bool {
        let name = self
            .res
            .facts()
            .get(self.world.block(p[0], p[1], p[2]))
            .name
            .clone();
        if layout(&name).is_none() {
            return false;
        }
        let pos = (p[0], p[1], p[2]);
        if self.world.block_entities.get(&pos).is_none()
            && let Some(entity) = self.new_block_entity(&name)
        {
            self.world.block_entities.get_or_insert_with(pos, || entity);
        }
        self.mod_menu_at(pos).is_some()
    }

    pub(super) fn cook_forge(&self, p: (i32, i32, i32), pot: &mut ModBlockEntity) {
        static RECIPES: OnceLock<Vec<Dish>> = OnceLock::new();
        let recipes = RECIPES.get_or_init(|| {
            forge1201::kinetics::cooking_recipes()
                .and_then(|s| serde_json::from_str(&s).map_err(|e| e.to_string()))
                .unwrap_or_else(|e| {
                    log::warn!("Failed to read cooking recipes: {e}");
                    Vec::new()
                })
        });
        let Some(below) = self
            .pack
            .assets
            .registry
            .state(self.world.block(p.0, p.1 - 1, p.2))
        else {
            return;
        };
        let hot = match below.name.as_str() {
            "farmersdelight:stove" | "minecraft:campfire" | "minecraft:soul_campfire" => {
                below.properties.get("lit").is_some_and(|v| v == "true")
            }
            "minecraft:fire"
            | "minecraft:soul_fire"
            | "minecraft:lava"
            | "minecraft:magma_block" => true,
            _ => false,
        };
        let items = self
            .world_tables
            .as_ref()
            .map_or_else(|| self.res.items(), |t| &t.items);
        tick(pot, hot, recipes, |id| {
            items.get(id).map(|i| i.max_stack as u32)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iron_chests_have_nine_rows_and_all_slots_reachable() {
        for (kind, columns) in [
            ("gold", 9),
            ("diamond", 12),
            ("crystal", 12),
            ("obsidian", 12),
        ] {
            for prefix in ["", "trapped_"] {
                let (_, size) = menu_for(&format!("ironchest:{prefix}{kind}_chest")).unwrap();
                let grid = large_grid(size).unwrap();
                assert_eq!(size, columns * 9);
                assert_eq!(grid.slots.iter().flatten().count(), size);
                assert_eq!(grid.slots[size - 1], Some([grid.width - 24., 162.]));
                assert!(grid.inventory_y + 74. <= grid.height);
            }
        }
        assert!(large_grid(54).is_none());
    }

    #[test]
    fn overlapping_tags_require_distinct_slots() {
        let rice = ItemStack::new("rice", 3);
        let wheat = ItemStack::new("wheat", 1);
        let choices = vec![vec!["rice".into(), "wheat".into()], vec!["rice".into()]];
        assert!(matches(&[&rice, &wheat], &choices, 0));
        assert!(!matches(&[&rice], &choices, 0));
    }

    #[test]
    fn cooking_waits_for_heat_vessel_and_output_space() {
        let mut pot = ModBlockEntity::default();
        pot.items.resize(9, None);
        pot.items[1] = Some(ItemStack::new("rice", 2));
        let recipes = [Dish {
            slots: vec![vec!["rice".into()]],
            item: "cooked".into(),
            count: 1,
            ticks: 2,
            vessel: "bowl".into(),
        }];
        let step = |pot: &mut ModBlockEntity, hot| tick(pot, hot, &recipes, |_| Some(16));
        step(&mut pot, true);
        pot.items[7] = Some(ItemStack::new("bowl", 1));
        step(&mut pot, false);
        pot.items[8] = Some(ItemStack::new("cooked", 16));
        step(&mut pot, true);
        pot.items[8] = Some(ItemStack::new("other", 1));
        step(&mut pot, true);
        assert!(!pot.nbt.contains_key(&PROGRESS.into()));
        pot.items[8] = None;
        step(&mut pot, true);
        assert!(pot.items[8].is_none());
        assert_eq!(pot.items[1].as_ref().unwrap().count, 2);
        step(&mut pot, true);
        assert_eq!(pot.items[1].as_ref().unwrap().count, 1);
        assert!(pot.items[7].is_none());
        let result = pot.items[8].as_ref().unwrap();
        assert_eq!((&*result.item, result.count), ("cooked", 1));
        assert!(!pot.nbt.contains_key(&PROGRESS.into()));
    }
}
