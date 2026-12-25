//! Forge 1.20.1 content adapters for the shared porter.
pub(super) mod models;

use serde_json::{Value, json};
use std::collections::BTreeMap;

pub(super) fn recipe_path(name: &str) -> Option<String> {
    let ("data", ns, rest) = super::split(name)? else {
        return None;
    };
    let path = rest.strip_prefix("recipes/")?;
    path.ends_with(".json")
        .then(|| format!("data/{ns}/recipe/{path}"))
}

pub(super) fn crafting(bytes: &[u8], tags: &BTreeMap<String, Vec<String>>) -> Option<Vec<u8>> {
    let mut recipe: Value = serde_json::from_slice(bytes).ok()?;
    // Allow only known vanilla fields. Dropping Forge conditions would change pack progression.
    let fields = match recipe["type"].as_str()? {
        "minecraft:crafting_shaped" => {
            let pattern = recipe["pattern"].as_array()?;
            if !(1..=3).contains(&pattern.len()) || !pattern.iter().all(Value::is_string) {
                return None;
            }
            recipe["key"]
                .as_object_mut()?
                .values_mut()
                .collect::<Vec<_>>()
        }
        "minecraft:crafting_shapeless" => {
            recipe["ingredients"].as_array_mut()?.iter_mut().collect()
        }
        _ => return None,
    };
    if !(1..=9).contains(&fields.len()) {
        return None;
    }
    for field in fields {
        super::ingredient(field)?;
        // Freeze the old pack's tag membership. The new game has different
        // vanilla tags and no Forge tags. Missing or empty tags cannot match.
        if let Some(tag) = field.get("tag").and_then(Value::as_str) {
            let ids = tags.get(tag).filter(|ids| !ids.is_empty())?;
            *field = Value::Array(ids.iter().map(|id| json!({"item": id})).collect());
        }
    }
    if recipe.as_object()?.keys().any(|k| {
        !matches!(
            k.as_str(),
            "type"
                | "category"
                | "group"
                | "show_notification"
                | "pattern"
                | "key"
                | "ingredients"
                | "result"
        )
    }) {
        return None;
    }
    let result = recipe.get_mut("result")?.as_object_mut()?;
    if result
        .keys()
        .any(|k| !matches!(k.as_str(), "item" | "count"))
        || result
            .get("count")
            .is_some_and(|c| !matches!(c.as_u64(), Some(1..=99)))
    {
        return None;
    }
    let item = result.remove("item")?;
    item.as_str().filter(|s| !s.is_empty())?;
    result.insert("id".into(), item);
    // The existing carry path converts the ingredients, records tags and applies vanilla id renames.
    serde_json::to_vec(&recipe).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_legacy_data_recipes_move() {
        assert_eq!(
            recipe_path("data/m/recipes/tools/pick.json").as_deref(),
            Some("data/m/recipe/tools/pick.json")
        );
        for name in [
            "assets/m/recipes/a.json",
            "data/m/recipe/a.json",
            "data/m/recipes/x.txt",
        ] {
            assert!(recipe_path(name).is_none());
        }
    }

    #[test]
    fn shaped_and_shapeless_keep_counts_and_ingredient_semantics() {
        let mut shaped = json!({"type":"minecraft:crafting_shaped","pattern":["AB"],
            "key":{"A":{"tag":"minecraft:planks"},"B":{"item":"minecraft:chain"}}});
        let mut shapeless = json!({"type":"minecraft:crafting_shapeless",
            "ingredients":[[{"item":"m:one"},{"item":"m:two"}]]});
        let tags = BTreeMap::from([(
            "minecraft:planks".into(),
            vec!["minecraft:oak_planks".into(), "m:planks".into()],
        )]);
        for r in [&mut shaped, &mut shapeless] {
            r["result"] = json!({"item":"m:gear","count":3});
            *r = serde_json::from_slice(&crafting(r.to_string().as_bytes(), &tags).unwrap())
                .unwrap();
            super::super::renamed_ids(r);
            assert!(super::super::upgrade_recipe(r));
            assert_eq!(r["result"], json!({"id":"m:gear","count":3}));
        }
        assert_eq!(
            shaped["key"],
            json!({"A":["minecraft:oak_planks","m:planks"],"B":"minecraft:iron_chain"})
        );
        assert_eq!(shapeless["ingredients"], json!([["m:one", "m:two"]]));
    }

    #[test]
    fn never_drop_forge_conditions_custom_ingredients_or_nbt() {
        let base = json!({"type":"minecraft:crafting_shapeless",
            "ingredients":[{"item":"m:one"}],"result":{"item":"m:two"}});
        for (field, value) in [
            ("type", json!("m:special")),
            (
                "conditions",
                json!([{"type":"forge:mod_loaded","modid":"m"}]),
            ),
            ("forge:conditions", json!([])),
            ("ingredients", json!([{"type":"forge:nbt","item":"m:one"}])),
            ("ingredients", json!([{"tag":"forge:unknown"}])),
            ("result", json!({"item":"m:two","nbt":"{}"})),
            ("result", json!({"item":"m:two","count":0})),
        ] {
            let mut r = base.clone();
            r[field] = value;
            assert!(crafting(r.to_string().as_bytes(), &BTreeMap::new()).is_none());
        }
    }
}
