//! Static fallbacks for parts normally drawn by a Forge block entity renderer.
//! Work only on the local carry tree. Resource packs and the original jars stay intact.
use super::super::write;
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, path::Path};

pub(in crate::carry) fn install(
    id: &str,
    inside: &Path,
    states: &BTreeMap<String, Value>,
) -> Result<(), String> {
    let root = inside.join("assets").join(id);
    match id {
        "create" => {
            let animate = std::env::var("HORIZON_FORGE1201_ANIMATE").as_deref() == Ok("1");
            if animate {
                for part in ["cogwheel", "large_cogwheel", "shaft"] {
                    if let Some(state) = states.get(part)
                        && state["variants"].as_object().is_some_and(|variants| {
                            !variants.is_empty()
                                && variants
                                    .values()
                                    .all(|v| v["model"] == format!("create:block/{part}"))
                        })
                        && root.join(format!("models/block/{part}.json")).is_file()
                    {
                        let placeholder = format!("horizon_static_{part}");
                        save(
                            &root,
                            &format!("models/block/{placeholder}.json"),
                            &json!({"parent":format!("create:block/{part}"),"elements":[]}),
                        )?;
                        save(
                            &root,
                            &format!("blockstates/{part}.json"),
                            &json!({"variants":{"":{"model":format!("create:block/{placeholder}")}}}),
                        )?;
                    }
                }
            }
            for name in ["belt", "mechanical_press"] {
                if let Some(state) = states
                    .get(name)
                    .and_then(|v| create_parts(&root, name, v, animate))
                {
                    save(&root, &format!("blockstates/{name}.json"), &state)?;
                }
            }
        }
        "ironchest" => {
            // These inventories do not fit any vanilla menu. Give them real
            // registry entries, so both sides agree on the player slot offset.
            for (menu, slots) in [("gold", 81), ("expanded", 108)] {
                save(
                    inside,
                    &format!("data/ironchest/horizon/menu/{menu}.json"),
                    &json!({"slots": slots}),
                )?;
            }
            for material in [
                "iron", "gold", "diamond", "copper", "dirt", "crystal", "obsidian",
            ] {
                for prefix in ["", "trapped_"] {
                    let name = format!("{prefix}{material}_chest");
                    if let Some(state) = states.get(&name) {
                        chest(&root, &name, material, state)?;
                    }
                }
            }
        }
        _ => {}
    }
    Ok(())
}

fn save(root: &Path, rel: &str, v: &Value) -> Result<(), String> {
    write(
        &root.join(rel),
        &serde_json::to_vec(v).map_err(|e| e.to_string())?,
    )
}

// Retain each selector, including waterlogging and casing, and its original rotation.
// Refer to the installed mod's own partial models instead of baking copies of their geometry.
fn create_parts(root: &Path, name: &str, v: &Value, animate: bool) -> Option<Value> {
    let mut parts = Vec::new();
    let mut changed = false;
    for (selector, model) in v.get("variants")?.as_object()? {
        let when: BTreeMap<_, _> = selector
            .split(',')
            .map(|s| s.split_once('='))
            .collect::<Option<_>>()?;
        let mut add = |apply: &Value| parts.push(json!({"when": when, "apply": apply}));
        add(model);
        let mut extra = model.clone();
        let mut attach = |path: &str| {
            if root.join(format!("models/block/{path}.json")).is_file() {
                extra["model"] = json!(format!("create:block/{path}"));
                add(&extra);
                changed = true;
            }
        };
        match (name, model["model"].as_str()) {
            ("mechanical_press", Some("create:block/mechanical_press/block")) if !animate => {
                attach("mechanical_press/head")
            }
            ("belt", Some("create:block/belt/particle"))
                if when.get("slope") == Some(&"horizontal") =>
            {
                let part = match *when.get("part")? {
                    "start" => "start",
                    "end" => "end",
                    "middle" | "pulley" => "middle",
                    _ => continue,
                };
                if animate
                    && root
                        .join(format!("models/block/belt/{part}.json"))
                        .is_file()
                    && root
                        .join(format!("models/block/belt/{part}_bottom.json"))
                        .is_file()
                {
                    // The client submits both faces with the server's signed belt travel.
                    changed = true;
                    continue;
                }
                attach(&format!("belt/{part}"));
                attach(&format!("belt/{part}_bottom"));
                if !animate && when["part"] != "middle" {
                    extra["x"] = json!(90);
                    extra["y"] = json!((model["y"].as_u64().unwrap_or(0) + 90) % 360);
                    if root.join("models/block/belt_pulley.json").is_file() {
                        extra["model"] = json!("create:block/belt_pulley");
                        add(&extra);
                        changed = true;
                    }
                }
            }
            _ => {}
        }
    }
    changed.then(|| json!({"multipart": parts}))
}

fn chest(root: &Path, name: &str, material: &str, state: &Value) -> Result<(), String> {
    let base = format!("{material}_chest");
    let load = |rel: &str| {
        fs::read(root.join(rel))
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
    };
    let Some(block) = load(&format!("models/block/{base}.json")) else {
        return Ok(());
    };
    if state["variants"][""]["model"] != format!("ironchest:block/{base}")
        || block.get("elements").is_some()
        || block.get("parent").is_some()
    {
        return Ok(());
    }
    let Ok(texture) = fs::read(root.join(format!("textures/model/{name}.png"))) else {
        return Ok(());
    };
    // Entity textures have to be on the block atlas to be usable on block models.
    write(
        &root.join(format!("textures/block/horizon_{name}.png")),
        &texture,
    )?;
    let model = format!("ironchest:block/horizon_{name}");
    let body = json!({
        "textures": {"skin":format!("ironchest:block/horizon_{name}"),"particle":block["textures"]["particle"]},
        "elements":[
            chest_box([1,0,1],[15,10,15],0,19),
            chest_box([1,10,1],[15,14,15],0,0),
            chest_box([7,8,0],[9,12,1],0,0)
        ]
    });
    save(root, &format!("models/block/horizon_{name}.json"), &body)?;
    let mut variants = json!({});
    for (dir, y) in [("north", 0), ("east", 90), ("south", 180), ("west", 270)] {
        variants[format!("facing={dir}")] = json!({"model":model,"y":y});
    }
    save(
        root,
        &format!("blockstates/{name}.json"),
        &json!({"variants":variants}),
    )?;
    let item_path = format!("models/item/{name}.json");
    if let Some(mut item) = load(&item_path)
        && (item["parent"] == "builtin/entity"
            || item["parent"] == format!("ironchest:item/{base}"))
    {
        item["parent"] = json!(model);
        save(root, &item_path, &item)?;
    }
    Ok(())
}

// The chest skin is laid out in 64 units, while model UVs use 16.
fn chest_box(from: [u8; 3], to: [u8; 3], u: u8, v: u8) -> Value {
    let [w, h, d] = std::array::from_fn(|i| to[i] - from[i]);
    let face = |x: u8, y: u8, width: u8, height: u8| {
        let uv = [x, y, x + width, y + height].map(|n| f32::from(n) / 4.0);
        json!({"texture":"#skin","uv":uv})
    };
    json!({"from":from,"to":to,"faces":{
        "up":face(u+d,v,w,d), "down":face(u+d+w,v,w,d),
        "west":face(u,v+d,d,h), "north":face(u+d,v+d,w,h),
        "east":face(u+d+w,v+d,d,h), "south":face(u+2*d+w,v+d,w,h)
    }})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch() -> std::path::PathBuf {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "horizon-forge-models-{}-{nonce}",
            std::process::id()
        ));
        fs::create_dir(&dir).unwrap();
        dir
    }

    #[test]
    fn only_add_available_parts_to_horizontal_belts_and_keep_rotations() {
        let root = scratch();
        let selector = "casing=false,facing=east,part=start,slope=horizontal,waterlogged=false";
        let placeholder = json!({"model":"create:block/belt/particle","y":270});
        let state = json!({"variants":{
            (selector):placeholder,
            "part=start,slope=downward":placeholder,
            "part=start,slope=horizontal,casing=true":{"model":"create:block/belt_casing/horizontal_start"}
        }});
        assert!(create_parts(&root, "belt", &state, false).is_none());
        for path in ["belt/start", "belt/start_bottom", "belt_pulley"] {
            save(&root, &format!("models/block/{path}.json"), &json!({})).unwrap();
        }
        let result = create_parts(&root, "belt", &state, false).unwrap();
        let animated = create_parts(&root, "belt", &state, true).unwrap();
        assert_eq!(animated["multipart"].as_array().unwrap().len(), 3);
        let parts = result["multipart"].as_array().unwrap();
        assert_eq!(parts.len(), 6);
        for (i, p) in parts
            .iter()
            .filter(|p| p["when"]["facing"] == "east")
            .enumerate()
        {
            assert_eq!(p["when"]["waterlogged"], "false");
            assert_eq!(p["apply"]["y"], if i == 3 { 0 } else { 270 });
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn chest_uses_local_skin_and_leaves_existing_geometry_alone() {
        let root = scratch();
        let state = json!({"variants":{"":{"model":"ironchest:block/iron_chest"}}});
        let dest = root.join("models/block/horizon_iron_chest.json");
        let block = "models/block/iron_chest.json";
        save(
            &root,
            block,
            &json!({"textures":{"particle":"ironchest:block/iron_break"}}),
        )
        .unwrap();
        chest(&root, "iron_chest", "iron", &state).unwrap();
        assert!(!dest.exists());
        write(&root.join("textures/model/iron_chest.png"), b"local skin").unwrap();
        save(
            &root,
            "models/item/iron_chest.json",
            &json!({"parent":"builtin/entity"}),
        )
        .unwrap();
        chest(&root, "iron_chest", "iron", &state).unwrap();
        let read = |file: &str| {
            serde_json::from_slice::<Value>(&fs::read(root.join(file)).unwrap()).unwrap()
        };
        assert_eq!(
            read("models/block/horizon_iron_chest.json")["elements"]
                .as_array()
                .unwrap()
                .len(),
            3
        );
        assert_eq!(
            read("blockstates/iron_chest.json")["variants"]["facing=south"]["y"],
            180
        );
        assert_eq!(
            read("models/item/iron_chest.json")["parent"],
            "ironchest:block/horizon_iron_chest"
        );
        save(&root, block, &json!({"elements":[]})).unwrap();
        write(
            &root.join("textures/model/trapped_iron_chest.png"),
            b"local skin",
        )
        .unwrap();
        chest(&root, "trapped_iron_chest", "iron", &state).unwrap();
        assert!(
            !root
                .join("models/block/horizon_trapped_iron_chest.json")
                .exists()
        );
        fs::remove_dir_all(root).unwrap();
    }
}
