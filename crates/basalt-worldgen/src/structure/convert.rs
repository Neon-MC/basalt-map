//! Java to Bedrock block conversion for templates, as BDS does it when it loads a Java `.nbt`
//! template (1.26.52 sub_D2B9E40): sub_D279E60 strips "minecraft:" and maps the special names,
//! sub_D276010 applies each Java property to the Bedrock block. Written from Helix's
//! structure/convert.go, whose property rules were checked against BDS villages.

use std::collections::BTreeMap;

use basalt_protocol::Tag;
use bytes::Bytes;

use super::HORIZONTAL;
use super::template::TemplateState;
use crate::blocks::{Registry, block_hash};
use crate::overworld::feature::EntityKind;

/// A template state converted to a Bedrock block, and whether it holds water.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Converted {
    pub id: u16,
    pub water: bool,
}

/// A value for a Bedrock block state, converted to the type the state already has.
#[derive(Debug, Clone, Copy)]
pub enum Prop<'a> {
    Bool(bool),
    Int(i32),
    Text(&'a str),
}

/// Sets a block state the block has to `value`; a state it doesn't have is left alone, as BDS's
/// setState does.
pub fn set_prop(states: &mut [(Bytes, Tag)], key: &str, value: Prop) {
    let Some((_, tag)) = states.iter_mut().find(|(name, _)| name == key.as_bytes()) else { return };
    *tag = match (&*tag, value) {
        (Tag::Int(_), Prop::Int(v)) => Tag::Int(v),
        (Tag::Int(_), Prop::Bool(v)) => Tag::Int(i32::from(v)),
        (Tag::Byte(_), Prop::Bool(v)) => Tag::Byte(i8::from(v)),
        (Tag::Byte(_), Prop::Int(v)) => Tag::Byte(v as u8 as i8),
        (Tag::String(_), Prop::Text(v)) => Tag::String(Bytes::copy_from_slice(v.as_bytes())),
        _ => return,
    };
}

/// The state of `name` with `props` set over its default, or the default when no state has that
/// combination.
pub fn block_with(registry: &Registry, name: &str, props: &[(&str, Prop)]) -> Option<u16> {
    let default = registry.default_state(name)?;
    let mut states = registry.state(default)?.states.clone();
    for &(key, value) in props {
        set_prop(&mut states, key, value);
    }
    Some(registry.by_hash(block_hash(name.as_bytes(), &states)).unwrap_or(default))
}

/// `block` with one state changed, or `block` itself when it has no such state.
pub fn with_prop(registry: &Registry, block: u16, key: &str, value: Prop) -> u16 {
    let Some(state) = registry.state(block) else { return block };
    let mut states = state.states.clone();
    set_prop(&mut states, key, value);
    registry.by_hash(block_hash(state.name.as_bytes(), &states)).unwrap_or(block)
}

/// The Bedrock name of a Java block with a special case.
fn java_block_name(name: &str) -> Option<&'static str> {
    Some(match name {
        "torch" | "wall_torch" => "torch",
        "bricks" => "brick_block",
        "terracotta" => "hardened_clay",
        // Java's stone_slab names no Bedrock block (Helix 4bcdeb9); BDS places smooth_stone_slab
        // for it (seed 12345's ruined portal at chunk 24 -23).
        "stone_slab" => "smooth_stone_slab",
        "oak_fence_gate" => "fence_gate",
        "light_gray_glazed_terracotta" => "silver_glazed_terracotta",
        "melon" => "melon_block",
        "oak_door" => "wooden_door",
        "dirt_path" => "grass_path",
        "chain" => "iron_chain",
        "tripwire" => "trip_wire",
        "magma_block" => "magma",
        "attached_melon_stem" => "melon_stem",
        "oak_pressure_plate" => "wooden_pressure_plate",
        "oak_trapdoor" => "trapdoor",
        "cobblestone_stairs" => "stone_stairs",
        "skeleton_skull" => "skeleton_skull",
        "grass" => "short_grass",
        "dead_bush" => "deadbush",
        "snow_block" => "snow",
        "snow" => "snow_layer",
        "stonecutter" => "stonecutter_block",
        "oak_sign" => "standing_sign",
        "blackstone_bricks" => "polished_blackstone_bricks",
        "spawner" => "mob_spawner",
        "note_block" => "noteblock",
        "repeater" => "unpowered_repeater",
        "comparator" => "unpowered_comparator",
        "redstone_torch" | "redstone_wall_torch" => "unlit_redstone_torch",
        "oak_button" => "wooden_button",
        "cobweb" => "web",
        "waxed_copper_block" => "waxed_copper",
        "cave_air" | "piston_head" => "air",
        "water_cauldron" => "cauldron",
        "sugar_cane" => "reeds",
        "lily_pad" => "waterlily",
        _ => return None,
    })
}

/// Checked after the exact names, in this order.
const JAVA_BLOCK_CONTAINS: [(&str, &str); 4] = [
    ("straw_bed", "straw_bed"),
    ("bed", "bed"),
    ("wall_banner", "wall_banner"),
    ("potted", "flower_pot"),
];

/// The Bedrock block entity id of a block that has one.
pub fn entity_id(name: &str) -> Option<&'static str> {
    let id = match name {
        "minecraft:bed" => "Bed",
        "minecraft:bell" => "Bell",
        "minecraft:chest" | "minecraft:trapped_chest" => "Chest",
        "minecraft:barrel" => "Barrel",
        "minecraft:furnace" | "minecraft:lit_furnace" => "Furnace",
        "minecraft:blast_furnace" => "BlastFurnace",
        "minecraft:smoker" => "Smoker",
        "minecraft:flower_pot" => "FlowerPot",
        "minecraft:lectern" => "Lectern",
        "minecraft:brewing_stand" => "BrewingStand",
        "minecraft:cauldron" => "Cauldron",
        "minecraft:jukebox" => "Jukebox",
        "minecraft:hopper" => "Hopper",
        "minecraft:dispenser" => "Dispenser",
        "minecraft:dropper" => "Dropper",
        "minecraft:campfire" | "minecraft:soul_campfire" => "Campfire",
        "minecraft:beehive" | "minecraft:bee_nest" => "Beehive",
        "minecraft:mob_spawner" => "MobSpawner",
        "minecraft:noteblock" => "Music",
        "minecraft:enchanting_table" => "EnchantTable",
        "minecraft:standing_sign" | "minecraft:wall_sign" => "Sign",
        "minecraft:standing_banner" | "minecraft:wall_banner" => "Banner",
        "minecraft:skeleton_skull" => "Skull",
        "minecraft:decorated_pot" => "DecoratedPot",
        "minecraft:chiseled_bookshelf" => "ChiseledBookshelf",
        "minecraft:unpowered_comparator" => "Comparator",
        "minecraft:suspicious_sand" | "minecraft:suspicious_gravel" => "BrushableBlock",
        "minecraft:trial_spawner" => "TrialSpawner",
        "minecraft:vault" => "Vault",
        "minecraft:potent_sulfur" => "PotentSulfurBlock",
        "minecraft:ender_chest" => "EnderChest",
        _ if name.ends_with("_sign") && name.contains("hanging") => "HangingSign",
        _ if name.ends_with("_sign") => "Sign",
        _ if name.ends_with("_banner") => "Banner",
        _ if name.ends_with("_skull") || name.ends_with("_head") => "Skull",
        _ if name.ends_with("shulker_box") => "ShulkerBox",
        _ => return None,
    };
    Some(id)
}

const COLOURS: [&str; 16] = [
    "white",
    "orange",
    "magenta",
    "light_blue",
    "yellow",
    "lime",
    "pink",
    "gray",
    "light_gray",
    "cyan",
    "purple",
    "blue",
    "brown",
    "green",
    "red",
    "black",
];

/// The block entity of a converted block, `None` if it has none. `java_name` is the template's
/// name for it, which gives a bed its colour.
pub fn entity_for(registry: &Registry, id: u16, java_name: &str) -> Option<EntityKind> {
    let name = registry.state(id)?.name.as_str();
    Some(match entity_id(name)? {
        "Bed" => {
            let colour = java_name.strip_prefix("minecraft:").unwrap_or(java_name);
            let colour = colour.strip_suffix("_bed").unwrap_or(colour);
            EntityKind::Bed { colour: COLOURS.iter().position(|c| *c == colour).unwrap_or(0) as u8 }
        }
        "FlowerPot" => EntityKind::FlowerPot { plant: None },
        "Cauldron" => EntityKind::Cauldron { potion: None },
        // Outpost templates name the ominous banner illager_captain_wall_banner, which BDS
        // keeps as banner type 1 on base 0.
        "Banner" if java_name.contains("illager_captain") => EntityKind::Banner { base: None },
        // A plain banner's Base is its colour in dye order, black 0 to white 15, the reverse of
        // the Java order its name is in; without one it shows black (Helix c0be476).
        "Banner" => {
            let colour = java_name.strip_prefix("minecraft:").unwrap_or(java_name);
            let colour = colour.strip_suffix("_wall_banner").or(colour.strip_suffix("_banner"));
            let index = COLOURS.iter().position(|c| Some(*c) == colour).unwrap_or(0);
            EntityKind::Banner { base: Some(15 - index as i32) }
        }
        id => EntityKind::Plain { id },
    })
}

fn java_facing(facing: &str) -> Option<i32> {
    ["down", "up", "north", "south", "west", "east"]
        .iter()
        .position(|f| *f == facing)
        .map(|i| i as i32)
}

fn index_in(order: [&str; 4], facing: &str) -> i32 {
    order.iter().position(|f| *f == facing).unwrap_or(0) as i32
}

/// A Java lever's Bedrock `lever_direction`: on a wall the side it faces, on the floor or
/// ceiling the axis it lies along. Older templates name those up_x, down_z and so on.
fn lever_direction(props: &BTreeMap<String, String>) -> String {
    let facing = props.get("facing").map_or("", String::as_str);
    let old = match facing {
        "up_x" => Some("up_east_west"),
        "up_z" => Some("up_north_south"),
        "down_x" => Some("down_east_west"),
        "down_z" => Some("down_north_south"),
        _ => None,
    };
    if let Some(old) = old {
        return old.to_string();
    }
    let axis = if facing == "east" || facing == "west" { "east_west" } else { "north_south" };
    match props.get("face").map(String::as_str) {
        Some("floor") => format!("up_{axis}"),
        Some("ceiling") => format!("down_{axis}"),
        _ => facing.to_string(),
    }
}

/// Java blocks that always hold water without a waterlogged property. Bedrock keeps it in the
/// block's liquid layer.
fn always_in_water(name: &str) -> bool {
    matches!(name, "seagrass" | "tall_seagrass" | "kelp" | "kelp_plant" | "bubble_column")
}

/// The pre-1.13 Java name of a block whose wood, colour or stone is a property, as the
/// shipwreck and mansion templates still use.
fn flattened(name: &str, props: &mut BTreeMap<String, String>) -> String {
    let mut name = name.to_string();
    if let Some(variant) = props.get("variant").cloned().filter(|v| !v.is_empty()) {
        let v = variant.as_str();
        match name.as_str() {
            "planks" => name = format!("{v}_planks"),
            "wooden_slab" => name = format!("{v}_slab"),
            "double_wooden_slab" => name = format!("{v}_double_slab"),
            "log" | "log2" => name = format!("{v}_log"),
            "leaves" | "leaves2" => {
                name = format!("{v}_leaves");
                if props.get("decayable").map(String::as_str) == Some("false") {
                    props.insert("persistent".into(), "true".into());
                }
            }
            "stone_slab" | "double_stone_slab" => {
                let stone = match v {
                    "smoothstone" | "stone" => "smooth_stone",
                    "cobblestone" => "cobblestone",
                    "sandstone" => "sandstone",
                    "brick" => "brick",
                    "stone_brick" => "stone_brick",
                    "nether_brick" => "nether_brick",
                    "quartz" => "quartz",
                    "wood_old" => "petrified_oak",
                    _ => "",
                };
                if !stone.is_empty() {
                    let double = name == "double_stone_slab";
                    name = format!("{stone}_{}", if double { "double_slab" } else { "slab" });
                }
            }
            // BDS keeps these and leaves other variants plain stone (sub_D276010).
            "stone" => match v {
                "granite" | "diorite" | "andesite" => name = v.to_string(),
                "smooth_andesite" => name = "polished_andesite".into(),
                _ => {}
            },
            "stonebrick" => {
                name = match v {
                    "stonebrick" => "stone_bricks",
                    "mossy_stonebrick" => "mossy_stone_bricks",
                    "cracked_stonebrick" => "cracked_stone_bricks",
                    "chiseled_stonebrick" => "chiseled_stone_bricks",
                    _ => "",
                }
                .into()
            }
            "monster_egg" => {
                name = match v {
                    "stone" => "infested_stone",
                    "cobblestone" => "infested_cobblestone",
                    "stone_brick" => "infested_stone_bricks",
                    "mossy_brick" => "infested_mossy_stone_bricks",
                    "cracked_brick" => "infested_cracked_stone_bricks",
                    "chiseled_brick" => "infested_chiseled_stone_bricks",
                    _ => "",
                }
                .into()
            }
            _ => {}
        }
    }
    let coloured = matches!(
        name.as_str(),
        "wool"
            | "carpet"
            | "stained_glass"
            | "stained_glass_pane"
            | "stained_hardened_clay"
            | "concrete"
    );
    if let Some(colour) = props.get("color").filter(|c| coloured && !c.is_empty()) {
        let colour = if colour == "silver" { "light_gray" } else { colour.as_str() };
        if name == "stained_hardened_clay" {
            name = "terracotta".into();
        }
        name = format!("{colour}_{name}");
    }
    if name == "sapling"
        && let Some(kind) = props.get("type").filter(|t| !t.is_empty())
    {
        name = format!("{kind}_sapling");
    }
    if name == "fence" {
        name = "oak_fence".into();
    }
    name
}

/// The double slab block of a slab, as acacia_double_slab and the copper slabs'
/// double_cut_copper_slab; a slab without one stays a slab.
fn double_slab(registry: &Registry, slab: String) -> String {
    let candidates = [
        format!("{}_double_slab", slab.trim_end_matches("_slab")),
        slab.replacen("cut_copper_slab", "double_cut_copper_slab", 1),
    ];
    candidates
        .into_iter()
        .find(|name| *name != slab && registry.default_state(&format!("minecraft:{name}")).is_some())
        .unwrap_or(slab)
}

/// The DataVersion from which BDS reads a template trapdoor's facing as its newer converter does:
/// the trial chambers' templates (3829 and later, the ones BDS ships in its 1.21 packs) read so,
/// the shipwrecks' (1343) and taiga village's (1930 to 1935) the older way.
pub const NEWER_TRAPDOORS: i32 = 3829;

/// The Bedrock block for a Java template state, `None` for a block Bedrock doesn't have.
/// `newer` is set to the quarter turns `rotate_props` has given the state when it comes from a
/// template of `NEWER_TRAPDOORS` or later.
pub fn convert_java_state(
    registry: &Registry,
    state: &TemplateState,
    newer: Option<u8>,
) -> Option<Converted> {
    let mut props = state.props.clone();
    let short = state.name.strip_prefix("minecraft:").unwrap_or(&state.name);
    let name = flattened(short, &mut props);
    let target = match java_block_name(&name) {
        Some(target) => target.to_string(),
        None => JAVA_BLOCK_CONTAINS
            .iter()
            .find(|(part, _)| name.contains(part))
            .map_or(name.clone(), |(_, to)| to.to_string()),
    };
    // A Java slab of type double is Bedrock's own double slab block; kept as the slab, it was half
    // a block, as the savanna houses' floors were (Helix 4bcdeb9).
    let target = match props.get("type").map(String::as_str) {
        Some("double") if target.ends_with("_slab") => double_slab(registry, target),
        _ => target,
    };
    // Java's liquid level, 0 a source, 1 to 7 flowing and 8 up falling, is Bedrock's liquid depth,
    // which BDS keeps on the still block. Taken for sources, a village fountain's spout flooded
    // the village.
    let level = props.get("level").and_then(|level| level.parse::<i32>().ok()).unwrap_or(0);
    let flowing = matches!(target.as_str(), "water" | "lava") && level > 0;
    let full = format!("minecraft:{target}");
    let default = registry.default_state(&full)?;
    let mut states = registry.state(default)?.states.clone();
    let s = &mut states;
    let mut water = false;
    let door = target.ends_with("_door") && !target.contains("trapdoor");
    for (key, v) in &props {
        let v = v.as_str();
        match key.as_str() {
            "waterlogged" => water = v == "true",
            "facing" => {
                // A door's legacy direction 0 was Java east and became "south" (block upgrade
                // schema 1.21.60), a quarter turn.
                let cardinal = if door { super::rotate_facing(v, 1) } else { v };
                set_prop(s, "minecraft:cardinal_direction", Prop::Text(cardinal));
                set_prop(s, "minecraft:facing_direction", Prop::Text(v));
                if let Some(mut f) = java_facing(v) {
                    // A sideways end rod names the side it points away from.
                    if target == "end_rod" && f >= 2 {
                        f = java_facing(super::opposite(v)).unwrap_or(f);
                    }
                    set_prop(s, "facing_direction", Prop::Int(f));
                }
                // A wall torch's Java facing points away from its wall; Bedrock names the side
                // it hangs on.
                set_prop(s, "torch_facing_direction", Prop::Text(super::opposite(v)));
                let direction = if target.ends_with("_door") {
                    index_in(["east", "south", "west", "north"], v)
                } else if target.ends_with("stairs") {
                    set_prop(
                        s,
                        "weirdo_direction",
                        Prop::Int(index_in(["east", "west", "south", "north"], v)),
                    );
                    continue;
                } else if target.contains("trapdoor") {
                    match newer {
                        // A newer template's trapdoor facing is read in the south, west, north,
                        // east numbering of Direction (sub_D837C20), then the block is turned
                        // as a trapdoor turns, its east, west, south, north direction a quarter
                        // clockwise: seed 12345's chamber at chunk -14 4 has 60 trapdoors from
                        // five templates in all four turns, each so.
                        Some(turns) => {
                            let unturned = super::rotate_facing(v, 4 - (turns & 3));
                            let mut d = index_in(["south", "west", "north", "east"], unturned);
                            for _ in 0..turns & 3 {
                                d = [2, 3, 1, 0][d as usize];
                            }
                            d
                        }
                        // An older one's is turned first and names the trapdoor's direction:
                        // the 132 trapdoors of seed 12345's taiga village at 1368 -184 and
                        // those of its shipwrecks at -216 -88, -72 520 and 568 1080.
                        None => index_in(["east", "west", "south", "north"], v),
                    }
                } else {
                    index_in(["south", "west", "north", "east"], v)
                };
                set_prop(s, "direction", Prop::Int(direction));
            }
            "half" => {
                let top = v == "top" || v == "upper";
                set_prop(s, "upside_down_bit", Prop::Bool(top));
                set_prop(s, "upper_block_bit", Prop::Bool(top));
                if v == "top" || v == "bottom" {
                    set_prop(s, "minecraft:vertical_half", Prop::Text(v));
                }
            }
            "type" => {
                if v == "top" || v == "bottom" {
                    set_prop(s, "minecraft:vertical_half", Prop::Text(v));
                }
            }
            "north" | "east" | "south" | "west" => {
                // Panes, bars and fences (1.26: minecraft:connection_*); walls (low/tall to
                // short/tall).
                set_prop(s, &format!("minecraft:connection_{key}"), Prop::Bool(v == "true"));
                let wall = match v {
                    "low" => Some("short"),
                    "tall" => Some("tall"),
                    "none" => Some("none"),
                    _ => None,
                };
                if let Some(wall) = wall {
                    set_prop(s, &format!("wall_connection_type_{key}"), Prop::Text(wall));
                }
            }
            "persistent" => set_prop(s, "persistent_bit", Prop::Bool(v == "true")),
            "attachment" => {
                let bell = match v {
                    "floor" => "standing",
                    "ceiling" => "hanging",
                    "single_wall" => "side",
                    "double_wall" => "multiple",
                    _ => continue,
                };
                set_prop(s, "attachment", Prop::Text(bell));
            }
            "axis" => set_prop(s, "pillar_axis", Prop::Text(v)),
            "part" => set_prop(s, "head_piece_bit", Prop::Bool(v == "head")),
            "open" => set_prop(s, "open_bit", Prop::Bool(v == "true")),
            "hinge" => set_prop(s, "door_hinge_bit", Prop::Bool(v == "right")),
            "occupied" => set_prop(s, "occupied_bit", Prop::Bool(v == "true")),
            "powered" => set_prop(s, "powered_bit", Prop::Bool(v == "true")),
            "lit" => {
                set_prop(s, "lit", Prop::Bool(v == "true"));
                // A campfire names the opposite: whether it's out.
                set_prop(s, "extinguished", Prop::Bool(v == "false"));
            }
            // A trial chamber's ominous vault stays ominous.
            "ominous" => set_prop(s, "ominous", Prop::Bool(v == "true")),
            "hanging" => set_prop(s, "hanging", Prop::Bool(v == "true")),
            "attached" => set_prop(s, "attached_bit", Prop::Bool(v == "true")),
            "has_bottle_0" => set_prop(s, "brewing_stand_slot_a_bit", Prop::Bool(v == "true")),
            "has_bottle_1" => set_prop(s, "brewing_stand_slot_b_bit", Prop::Bool(v == "true")),
            "has_bottle_2" => set_prop(s, "brewing_stand_slot_c_bit", Prop::Bool(v == "true")),
            "age" | "level" | "layers" | "rotation" | "pickles" | "bites" | "moisture"
            | "candles" => {
                let Ok(n) = v.parse::<i64>() else { continue };
                let Ok(n) = i32::try_from(n) else { continue };
                match key.as_str() {
                    "age" => {
                        set_prop(s, "age", Prop::Int(n));
                        set_prop(s, "growth", Prop::Int(n));
                    }
                    "level" => set_prop(s, "fill_level", Prop::Int(n)),
                    "layers" => set_prop(s, "height", Prop::Int(n - 1)),
                    "rotation" => set_prop(s, "ground_sign_direction", Prop::Int(n)),
                    "pickles" => set_prop(s, "cluster_count", Prop::Int(n - 1)),
                    "bites" => set_prop(s, "bite_counter", Prop::Int(n)),
                    "moisture" => set_prop(s, "moisturized_amount", Prop::Int(n)),
                    _ => set_prop(s, "candles", Prop::Int(n - 1)),
                }
            }
            _ => {}
        }
    }
    if flowing {
        set_prop(s, "liquid_depth", Prop::Int(level));
    }
    if props.get("facing").is_none_or(|f| f == "up") {
        set_prop(s, "torch_facing_direction", Prop::Text("top"));
    }
    // Floor and ceiling buttons point up and down; facing only turns them.
    if target.ends_with("button") {
        match props.get("face").map(String::as_str) {
            Some("floor") => set_prop(s, "facing_direction", Prop::Int(1)),
            Some("ceiling") => set_prop(s, "facing_direction", Prop::Int(0)),
            _ => {}
        }
    }
    if target == "vine" {
        // Java names a vine's sides; Bedrock packs them into bits, south 1, west 2, north 4 and
        // east 8. The ceiling side has no bit.
        let side = |name: &str| props.get(name).is_some_and(|v| v == "true");
        let bits = ["south", "west", "north", "east"].iter().enumerate();
        let bits = bits.fold(0, |bits, (i, name)| bits | i32::from(side(name)) << i);
        set_prop(s, "vine_direction_bits", Prop::Int(bits));
    }
    if target == "lever" {
        set_prop(s, "lever_direction", Prop::Text(&lever_direction(&props)));
        let powered = props.get("powered").map(String::as_str) == Some("true");
        set_prop(s, "open_bit", Prop::Bool(powered));
    }
    let id = registry.by_hash(block_hash(full.as_bytes(), &states)).unwrap_or(default);
    Some(Converted { id, water: water || always_in_water(&name) })
}

/// Turns the direction properties of a Java state `rotation` quarter turns clockwise.
pub fn rotate_props(props: &BTreeMap<String, String>, rotation: u8) -> BTreeMap<String, String> {
    let mut out = props.clone();
    if rotation & 3 == 0 || props.is_empty() {
        return out;
    }
    if let Some(facing) = props.get("facing") {
        let turned = super::rotate_facing(facing, rotation);
        let lever = match facing.as_str() {
            // Older floor and ceiling levers name their axis.
            "up_x" => Some("up_z"),
            "up_z" => Some("up_x"),
            "down_x" => Some("down_z"),
            "down_z" => Some("down_x"),
            _ => None,
        };
        let turned = match lever {
            Some(lever) if rotation & 1 == 1 => lever,
            _ => turned,
        };
        out.insert("facing".into(), turned.to_string());
    }
    if rotation & 1 == 1 {
        match props.get("axis").map(String::as_str) {
            Some("x") => _ = out.insert("axis".into(), "z".into()),
            Some("z") => _ = out.insert("axis".into(), "x".into()),
            _ => {}
        }
    }
    if let Some(steps) = props.get("rotation").and_then(|r| r.parse::<i32>().ok()) {
        out.insert("rotation".into(), ((steps + i32::from(rotation) * 4) & 15).to_string());
    }
    // Fence and pane connections.
    let sides = HORIZONTAL.map(|side| props.get(side).cloned().unwrap_or_default());
    if sides.iter().any(|side| !side.is_empty()) {
        for (i, side) in HORIZONTAL.iter().enumerate() {
            let from = &sides[(i + 4 - usize::from(rotation & 3)) & 3];
            if !from.is_empty() {
                out.insert(side.to_string(), from.clone());
            }
        }
    }
    out
}

/// Mirrors a Java state as Java's Mirror.mirror does: facings and sides `a` and `b` swap, door
/// hinges flip, and a 16-step rotation (0 facing south) becomes `half - r`.
fn mirror_props(
    props: &BTreeMap<String, String>,
    a: &str,
    b: &str,
    half: i32,
) -> BTreeMap<String, String> {
    let mut out = props.clone();
    match props.get("facing").map(String::as_str) {
        Some(f) if f == a => _ = out.insert("facing".into(), b.into()),
        Some(f) if f == b => _ = out.insert("facing".into(), a.into()),
        _ => {}
    }
    if let Some(value) = props.get(a) {
        out.insert(a.into(), props.get(b).cloned().unwrap_or_default());
        out.insert(b.into(), value.clone());
    }
    match props.get("hinge").map(String::as_str) {
        Some("left") => _ = out.insert("hinge".into(), "right".into()),
        Some("right") => _ = out.insert("hinge".into(), "left".into()),
        _ => {}
    }
    if let Some(steps) = props.get("rotation").and_then(|r| r.parse::<i32>().ok()) {
        out.insert("rotation".into(), ((half - steps + 16) & 15).to_string());
    }
    out
}

/// Mirrors a Java state along z (Java's LEFT_RIGHT) or x (FRONT_BACK).
pub fn mirror_state_props(
    props: &BTreeMap<String, String>,
    mirror: super::Mirror,
) -> BTreeMap<String, String> {
    match mirror {
        super::Mirror::None => props.clone(),
        super::Mirror::Z => mirror_props(props, "north", "south", 8),
        super::Mirror::X => mirror_props(props, "east", "west", 0),
    }
}
