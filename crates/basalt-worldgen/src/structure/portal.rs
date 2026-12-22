//! Ruined portals, written from Helix's structure/ruinedportal.go (BDS 1.26.52
//! RuinedPortalFeature, sub_4E87930 to sub_4E87BE0, and RuinedPortalPiece's postProcess
//! sub_4E88070 with its helpers sub_4E8A680 to sub_4E8AC30). Bedrock builds the whole portal
//! from its start chunk, all from that chunk's random:
//!
//! - the underground roll, the turn, the z mirror, then the template (a giant one 1 time in 20);
//! - the height: buried on the underground roll (no lower than 70 in mountains, else 15 above
//!   the bottom), partly buried in deserts, else on the surface; then lowered until three of
//!   the box's bottom corners stand on something;
//! - a spread of netherrack (magma 1 time in 20) around the box, each spot dripping a short
//!   column down;
//! - the template, keeping its air on the underground roll and half the other times outside
//!   deserts, waterlogged when a box corner is in water;
//! - more drips under the netherrack of the template's bottom layer;
//! - an aging pass over the box, terrain included: stone bricks crack or turn to stairs,
//!   stairs to slabs, slabs and walls go mossy, netherrack turns to magma outside cold biomes,
//!   obsidian cries, lava hardens and gold blocks vanish.
//!
//! Bedrock's box is one block larger than the template on each axis, so aging reaches a row of
//! terrain past it. In the Nether the portal sits 15 to 99 above the bottom, keeps no air below
//! sea level, gets no moss, and ages into polished blackstone.

use std::collections::HashMap;

use super::convert::{Prop, block_with, entity_for};
use super::{BlockBox, Grid, Mirror, Prepared, Templates, intern, mirror_pos, rotate_pos};
use crate::overworld::feature::EntityKind;
use crate::rand::Mt;

/// The Overworld's grid; the Nether uses the same salt with 25 and 10.
pub const OVERWORLD_GRID: Grid = Grid { spacing: 40, separation: 15, salt: 40_552_231 };
pub const NETHER_GRID: Grid = Grid { spacing: 25, separation: 10, salt: 40_552_231 };

const SMALL: [&str; 10] = [
    "portal_1",
    "portal_2",
    "portal_3",
    "portal_4",
    "portal_5",
    "portal_6",
    "portal_7",
    "portal_8",
    "portal_9",
    "portal_10",
];
const GIANT: [&str; 3] = ["giant_portal_1", "giant_portal_2", "giant_portal_3"];
/// The netherrack chance by distance (qword_1523CB8).
const SPREAD: [f32; 14] = [1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 0.9, 0.9, 0.8, 0.7, 0.6, 0.4, 0.2];
/// How far above the bottom a buried portal, and the lowering, stops.
const LOWEST: i32 = 15;

fn full_stone(name: &str) -> bool {
    matches!(
        name,
        "minecraft:stone_bricks"
            | "minecraft:mossy_stone_bricks"
            | "minecraft:cracked_stone_bricks"
            | "minecraft:chiseled_stone_bricks"
            | "minecraft:smooth_stone_double_slab"
            | "minecraft:sandstone_double_slab"
            | "minecraft:petrified_oak_double_slab"
            | "minecraft:cobblestone_double_slab"
            | "minecraft:brick_double_slab"
            | "minecraft:stone_brick_double_slab"
            | "minecraft:quartz_double_slab"
            | "minecraft:nether_brick_double_slab"
            | "minecraft:oak_double_slab"
            | "minecraft:stone"
    )
}

fn slab(name: &str) -> bool {
    matches!(
        name,
        "minecraft:smooth_stone_slab"
            | "minecraft:sandstone_slab"
            | "minecraft:petrified_oak_slab"
            | "minecraft:cobblestone_slab"
            | "minecraft:brick_slab"
            | "minecraft:stone_brick_slab"
            | "minecraft:quartz_slab"
            | "minecraft:nether_brick_slab"
            | "minecraft:oak_slab"
    )
}

fn wall(name: &str) -> bool {
    matches!(
        name,
        "minecraft:cobblestone_wall"
            | "minecraft:mossy_cobblestone_wall"
            | "minecraft:granite_wall"
            | "minecraft:diorite_wall"
            | "minecraft:andesite_wall"
            | "minecraft:sandstone_wall"
            | "minecraft:brick_wall"
            | "minecraft:stone_brick_wall"
            | "minecraft:mossy_stone_brick_wall"
            | "minecraft:nether_brick_wall"
            | "minecraft:end_stone_brick_wall"
            | "minecraft:prismarine_wall"
            | "minecraft:red_sandstone_wall"
            | "minecraft:red_nether_brick_wall"
    )
}

/// The world a portal is built into, as it is before the portal.
pub trait PortalWorld {
    /// The block at a position inside the world's height.
    fn block(&mut self, x: i32, y: i32, z: i32) -> u16;
    /// The solid material test of the height and corner checks.
    fn solid(&self, block: u16) -> bool;
    fn leaves(&self, block: u16) -> bool;
    /// Whether the biome at a position has a tag. No Nether biome has one the portal reads.
    fn biome_has(&mut self, x: i32, y: i32, z: i32, tag: &str) -> bool;
}

/// Where a portal is built.
#[derive(Debug, Clone, Copy)]
pub struct PortalPlace {
    pub min_y: i32,
    pub max_y: i32,
    pub sea: i32,
    pub nether: bool,
    /// The height the start chunk's biome is read at.
    pub start_y: i32,
}

/// One block a portal leaves.
#[derive(Debug, Clone, Copy)]
pub struct PortalBlock {
    pub pos: [i32; 3],
    pub id: u16,
    pub water: bool,
    pub entity: Option<EntityKind>,
}

/// A built ruined portal.
#[derive(Debug, Clone)]
pub struct RuinedPortal {
    pub path: &'static str,
    pub rotation: u8,
    pub mirror: bool,
    /// The underground roll: a buried portal keeps its air.
    pub under: bool,
    pub bounds: BlockBox,
    /// The blocks it leaves, by chunk.
    pub blocks: HashMap<(i32, i32), Vec<PortalBlock>>,
}

struct Ids {
    air: u16,
    water: u16,
    flowing_water: u16,
    lava: u16,
    flowing_lava: u16,
    bedrock: u16,
    netherrack: u16,
    magma: u16,
    cracked: u16,
    mossy_bricks: u16,
    crying: u16,
    slab_mossy: u16,
    wall_mossy: u16,
    stone_slab: u16,
    brick_slab: u16,
    blackstone: u16,
    chiseled_blackstone: u16,
    black_bricks: u16,
    cracked_black_bricks: u16,
    black_slab: u16,
    black_wall: u16,
    chain: u16,
}

/// The world with the portal's own blocks on top.
struct Sim<'a> {
    templates: &'a Templates,
    world: &'a mut dyn PortalWorld,
    place: PortalPlace,
    ids: Ids,
    set: HashMap<[i32; 3], PortalBlock>,
}

impl Sim<'_> {
    fn get(&mut self, x: i32, y: i32, z: i32) -> u16 {
        if y < self.place.min_y || y >= self.place.max_y {
            return self.ids.air;
        }
        match self.set.get(&[x, y, z]) {
            Some(block) => block.id,
            None => self.world.block(x, y, z),
        }
    }

    /// setBlock; the bottom bedrock is never replaced.
    fn put(&mut self, pos: [i32; 3], id: u16, water: bool, entity: Option<EntityKind>) {
        let [x, y, z] = pos;
        let place = self.place;
        if y < place.min_y
            || y >= place.max_y
            || (y < place.min_y + 5 && self.get(x, y, z) == self.ids.bedrock)
        {
            return;
        }
        self.set.insert(pos, PortalBlock { pos, id, water, entity });
    }

    fn place(&mut self, x: i32, y: i32, z: i32, id: u16) {
        self.put([x, y, z], id, false, None);
    }

    fn is_water(&self, block: u16) -> bool {
        block == self.ids.water || block == self.ids.flowing_water
    }

    fn is_lava(&self, block: u16) -> bool {
        block == self.ids.lava || block == self.ids.flowing_lava
    }

    /// One above the top solid block of a column, or of water when `water` is set, looking
    /// through leaves (sub_C9F7970).
    fn height(&mut self, x: i32, z: i32, water: bool) -> i32 {
        let mut y = self.place.max_y - 1;
        if self.place.nether {
            // Under a roof BDS first goes down through the solid roof (sub_C8D5D50), so it
            // finds the floor under it.
            while y >= self.place.min_y {
                let block = self.get(x, y, z);
                if block == self.ids.air
                    || !(water && self.is_water(block)) && !self.world.solid(block)
                {
                    break;
                }
                y -= 1;
            }
        }
        while y >= self.place.min_y {
            let block = self.get(x, y, z);
            if block != self.ids.air
                && !self.world.leaves(block)
                && (water && self.is_water(block) || self.world.solid(block))
            {
                return y + 1;
            }
            y -= 1;
        }
        self.place.min_y
    }

    fn start_has(&mut self, chunk: (i32, i32), tag: &str) -> bool {
        let y = self.place.start_y;
        self.world.biome_has(chunk.0 * 16 + 8, y, chunk.1 * 16 + 8, tag)
    }

    /// Whether the block below holds the portal up: solid, or water outside oceans, never
    /// leaves.
    fn standing(&mut self, x: i32, y: i32, z: i32, ocean: bool) -> bool {
        let block = self.get(x, y - 1, z);
        if self.world.leaves(block) {
            return false;
        }
        (!ocean && self.is_water(block)) || self.world.solid(block)
    }

    fn netherrack(&mut self, random: &mut Mt, x: i32, y: i32, z: i32) {
        let id = if random.float() < 0.05 { self.ids.magma } else { self.ids.netherrack };
        self.place(x, y, z, id);
    }

    /// Netherrack at a spot and a random run below it.
    fn drip(&mut self, random: &mut Mt, x: i32, y: i32, z: i32) {
        self.netherrack(random, x, y, z);
        let mut i = 1;
        while i <= 8 && random.float() < 0.5 {
            self.netherrack(random, x, y - i, z);
            i += 1;
        }
    }

    /// A stair with a drawn facing and half (sub_4E8A9F0).
    fn stairs(&self, random: &mut Mt, name: &str) -> u16 {
        let direction = random.int_n(4);
        let up = random.float() < 0.5;
        let props =
            [("weirdo_direction", Prop::Int(direction)), ("upside_down_bit", Prop::Bool(up))];
        block_with(self.templates.registry(), name, &props).unwrap_or(self.ids.air)
    }

    /// A stair of `name` facing the way `like` does.
    fn stairs_like(&self, like: u16, name: &str) -> u16 {
        let registry = self.templates.registry();
        let state = |key: &str| {
            let state = registry.state(like)?;
            let (_, tag) = state.states.iter().find(|(k, _)| k == key.as_bytes())?;
            tag.as_int().map(|v| v as i32)
        };
        let direction = state("weirdo_direction").unwrap_or(0);
        let up = state("upside_down_bit").unwrap_or(0);
        let props =
            [("weirdo_direction", Prop::Int(direction)), ("upside_down_bit", Prop::Int(up))];
        block_with(registry, name, &props).unwrap_or(self.ids.air)
    }
}

/// One of `normal`, or with chance `moss` one of `mossy`.
fn pick(random: &mut Mt, moss: f32, normal: [u16; 2], mossy: [u16; 2]) -> u16 {
    let f = random.float();
    let i = random.int_n(2) as usize;
    if moss <= f { normal[i] } else { mossy[i] }
}

/// The middle of a0..=a1, rounded up.
fn midpoint(a0: i32, a1: i32) -> i32 {
    a0 + (a1 - a0 + 1) / 2
}

impl Templates {
    /// Builds the ruined portal starting in a chunk: RuinedPortalPiece's postProcess in the
    /// start chunk. `None` if its template is missing.
    pub fn ruined_portal(
        &self,
        seed: i64,
        chunk: (i32, i32),
        place: PortalPlace,
        world: &mut dyn PortalWorld,
    ) -> Option<RuinedPortal> {
        let registry = self.registry();
        let id = |name: &str| registry.default_state(&format!("minecraft:{name}")).unwrap_or(0);
        let ids = Ids {
            air: id("air"),
            water: id("water"),
            flowing_water: id("flowing_water"),
            lava: id("lava"),
            flowing_lava: id("flowing_lava"),
            bedrock: id("bedrock"),
            netherrack: id("netherrack"),
            magma: id("magma"),
            cracked: id("cracked_stone_bricks"),
            mossy_bricks: id("mossy_stone_bricks"),
            crying: id("crying_obsidian"),
            slab_mossy: id("mossy_stone_brick_slab"),
            wall_mossy: id("mossy_stone_brick_wall"),
            stone_slab: id("normal_stone_slab"),
            brick_slab: id("stone_brick_slab"),
            blackstone: id("polished_blackstone"),
            chiseled_blackstone: id("chiseled_polished_blackstone"),
            black_bricks: id("polished_blackstone_bricks"),
            cracked_black_bricks: id("cracked_polished_blackstone_bricks"),
            black_slab: id("polished_blackstone_brick_slab"),
            black_wall: id("polished_blackstone_brick_wall"),
            chain: id("iron_chain"),
        };
        let mut s = Sim { templates: self, world, place, ids, set: HashMap::new() };
        let ocean = s.start_has(chunk, "ocean") || s.start_has(chunk, "swamp");
        let desert = s.start_has(chunk, "desert");
        let cold = s.start_has(chunk, "ice");

        let mut random = Mt::new(super::population_seed(seed, chunk.0, chunk.1));
        let under = random.float() < 0.5;
        let rotation = random.int_n(4) as u8;
        let mirror = random.float() >= 0.5;
        let (ox, oz) = (chunk.0 * 16, chunk.1 * 16);
        let h = s.height(ox, oz, !ocean);
        let path = if random.float() >= 0.05 {
            SMALL[random.int_n(SMALL.len() as i32) as usize]
        } else {
            GIANT[random.int_n(GIANT.len() as i32) as usize]
        };
        let prepared = self.get(&format!("ruined_portal/{path}"))?;
        let size = prepared.template.size;

        // The box spans the template's size, not size - 1, from the origin.
        let far = rotate_pos([size[0], 0, if mirror { -size[2] } else { size[2] }], rotation);
        let y = h - 1;
        let mut bounds = BlockBox::new([ox, y, oz], [ox + far[0], y + size[1], oz + far[2]]);
        let surface = s.height(
            midpoint(bounds.min[0], bounds.max[0]),
            midpoint(bounds.min[2], bounds.max[2]),
            !ocean,
        );
        let mut y = surface - 1;
        if place.nether {
            y = place.min_y + LOWEST + random.int_n(85);
        } else if !under {
            if desert {
                y = surface - (bounds.max[1] - bounds.min[1]) + random.int_n(6);
            }
        } else {
            let middle = [0, 1, 2].map(|i| midpoint(bounds.min[i], bounds.max[i]));
            let [bx, by, bz] = middle;
            let mut low = place.min_y + LOWEST;
            if s.world.biome_has(bx, by, bz, "extreme_hills")
                || s.world.biome_has(bx, by, bz, "mountain")
            {
                low = place.sea + 7;
            }
            y += bounds.min[1] - bounds.max[1] - 1;
            if y > low {
                y = low + random.int_n(y - low + 1);
            }
        }
        bounds = bounds.raise(y - bounds.min[1]);

        // Lower the box until three of its bottom corners stand on something.
        while bounds.min[1] > place.min_y + LOWEST {
            let ([x0, y0, z0], [x1, _, z1]) = (bounds.min, bounds.max);
            let corners = [(x0, z0), (x0, z1), (x1, z0), (x1, z1)];
            let standing = corners.iter().filter(|&&(x, z)| s.standing(x, y0, z, ocean)).count();
            if standing >= 3 {
                break;
            }
            bounds = bounds.raise(-1);
        }

        let buried = desert || under;
        let (width, depth) = (bounds.max[0] - bounds.min[0], bounds.max[2] - bounds.min[2]);
        let spread = random.int_n((8 - (width + depth + 2) / 4).max(1));
        let (mx, mz) =
            (midpoint(bounds.min[0], bounds.max[0]), midpoint(bounds.min[2], bounds.max[2]));
        for x in mx - 14..=mx + 14 {
            for dz in -14i32..=14 {
                let d = spread + (mx - x).abs() + dz.abs();
                if d < 0
                    || d >= SPREAD.len() as i32
                    || f64::from(SPREAD[d as usize]) <= random.double()
                {
                    continue;
                }
                let z = mz + dz;
                let mut hy = s.height(x, z, !ocean) - 1;
                if buried {
                    hy = hy.min(bounds.min[1]);
                }
                if (bounds.min[1] - hy).abs() <= 3 {
                    s.netherrack(&mut random, x, hy, z);
                    s.drip(&mut random, x, hy - 1, z);
                }
            }
        }

        let keep_air = if place.nether && bounds.min[1] < place.sea {
            false
        } else if !under && !desert {
            random.float() < 0.5
        } else {
            under
        };
        let ([x0, y0, z0], [x1, y1, z1]) = (bounds.min, bounds.max);
        let corners = [
            [x0, y1, z0],
            [x0, y1, z1],
            [x1, y1, z0],
            [x1, y1, z1],
            [x0, y0, z0],
            [x0, y0, z1],
            [x1, y0, z0],
            [x1, y0, z1],
        ];
        let wet = corners.iter().any(|&[x, y, z]| s.get(x, y, z) == s.ids.water);
        self.portal_template(
            &mut s,
            &mut random,
            &prepared,
            [ox, y0, oz],
            rotation,
            mirror,
            keep_air,
            wet,
        );

        for x in x0 + 1..x1 {
            for z in z0 + 1..z1 {
                if s.get(x, y0, z) == s.ids.netherrack {
                    s.drip(&mut random, x, y0 - 1, z);
                }
            }
        }

        let moss = if place.nether {
            0.0
        } else if wet {
            0.8
        } else if desert {
            0.0
        } else if s.start_has(chunk, "jungle") {
            0.8
        } else if s.start_has(chunk, "swamp") {
            0.5
        } else {
            0.2
        };
        self.age(&mut s, &mut random, bounds, moss, ocean, cold);

        let mut blocks: HashMap<(i32, i32), Vec<PortalBlock>> = HashMap::new();
        for block in s.set.into_values() {
            blocks.entry((block.pos[0] >> 4, block.pos[2] >> 4)).or_default().push(block);
        }
        Some(RuinedPortal { path, rotation, mirror, under, bounds, blocks })
    }

    /// The template at the origin, mirrored along z then turned. Air is skipped unless
    /// `keep_air`; `wet` waterlogs below sea level. Like every legacy template placement, a chest
    /// draws a loot seed.
    fn portal_template(
        &self,
        s: &mut Sim<'_>,
        random: &mut Mt,
        prepared: &Prepared,
        origin: [i32; 3],
        rotation: u8,
        mirror: bool,
        keep_air: bool,
        wet: bool,
    ) {
        let registry = self.registry();
        let mirror = if mirror { Mirror::Z } else { Mirror::None };
        let states = self.states(prepared, rotation, mirror);
        let template = &prepared.template;
        for block in &template.blocks {
            let state = &template.palette[block.state];
            if matches!(
                state.name.as_str(),
                "minecraft:structure_block" | "minecraft:jigsaw" | "minecraft:structure_void"
            ) {
                continue;
            }
            let Some(converted) = states[block.state] else { continue };
            if !keep_air && converted.id == s.ids.air {
                continue;
            }
            let p = rotate_pos(mirror_pos(block.pos, mirror), rotation);
            let pos = [origin[0] + p[0], origin[1] + p[1], origin[2] + p[2]];
            let below = wet && pos[1] < s.place.sea;
            let id = if converted.id == s.ids.air && below { s.ids.water } else { converted.id };
            let water = registry.holds_liquid(id) && (below || converted.water);
            let mut entity = entity_for(registry, id, &state.name);
            if let Some(EntityKind::Plain { id: "Chest" }) = entity {
                let loot_seed = (random.next_u32() >> 1) as i32;
                // The chest takes the template's own loot table (chests/ruined_portal), as
                // BDS's do.
                if let Some(table) = block.text("LootTable") {
                    let table = table.strip_prefix("minecraft:").unwrap_or(table);
                    let loot_table = intern(&format!("loot_tables/{table}.json"));
                    entity = Some(EntityKind::Chest { loot_table, loot_seed });
                }
            }
            s.put(pos, id, water, entity);
        }
    }

    /// The aging pass over the box: x, then y, then z.
    fn age(
        &self,
        s: &mut Sim<'_>,
        random: &mut Mt,
        bounds: BlockBox,
        moss: f32,
        ocean: bool,
        cold: bool,
    ) {
        let registry = self.registry();
        let nether = s.place.nether;
        for x in bounds.min[0]..=bounds.max[0] {
            for y in bounds.min[1]..=bounds.max[1] {
                for z in bounds.min[2]..=bounds.max[2] {
                    let block = s.get(x, y, z);
                    let name = registry.state(block).map_or("", |state| state.name.as_str());
                    if nether && full_stone(name) {
                        let id = match name {
                            "minecraft:stone" => {
                                let stairs =
                                    s.stairs(random, "minecraft:polished_blackstone_stairs");
                                [s.ids.blackstone, stairs][random.int_n(2) as usize]
                            }
                            "minecraft:chiseled_stone_bricks" => s.ids.chiseled_blackstone,
                            _ => {
                                let stairs =
                                    s.stairs(random, "minecraft:polished_blackstone_brick_stairs");
                                let bricks =
                                    [s.ids.black_bricks, s.ids.cracked_black_bricks, stairs];
                                bricks[random.int_n(3) as usize]
                            }
                        };
                        s.place(x, y, z, id);
                    } else if full_stone(name) {
                        if random.float() >= 0.5 {
                            let normal =
                                [s.ids.cracked, s.stairs(random, "minecraft:stone_brick_stairs")];
                            let mossy = [
                                s.ids.mossy_bricks,
                                s.stairs(random, "minecraft:mossy_stone_brick_stairs"),
                            ];
                            let id = pick(random, moss, normal, mossy);
                            s.place(x, y, z, id);
                        }
                    } else if name == "minecraft:stone_brick_stairs" {
                        let f = random.float();
                        if nether && f < 0.5 {
                            let id =
                                s.stairs_like(block, "minecraft:polished_blackstone_brick_stairs");
                            s.place(x, y, z, id);
                        } else if nether {
                            s.place(x, y, z, s.ids.black_slab);
                        } else if f >= 0.5 {
                            let mossy = s.stairs_like(block, "minecraft:mossy_stone_brick_stairs");
                            let id = pick(
                                random,
                                moss,
                                [s.ids.stone_slab, s.ids.brick_slab],
                                [mossy, s.ids.slab_mossy],
                            );
                            s.place(x, y, z, id);
                        }
                    } else if slab(name) {
                        if nether {
                            s.place(x, y, z, s.ids.black_slab);
                        } else if moss > random.float() {
                            s.place(x, y, z, s.ids.slab_mossy);
                        }
                    } else if wall(name) {
                        if nether {
                            s.place(x, y, z, s.ids.black_wall);
                        } else if moss > random.float() {
                            s.place(x, y, z, s.ids.wall_mossy);
                        }
                    } else if name == "minecraft:iron_bars" {
                        if nether {
                            s.place(x, y, z, s.ids.chain);
                        }
                    } else if block == s.ids.netherrack {
                        if !cold && random.float() < 0.1 {
                            s.place(x, y, z, s.ids.magma);
                        }
                    } else if name == "minecraft:obsidian" {
                        if random.float() < 0.2 {
                            s.place(x, y, z, s.ids.crying);
                        }
                    } else if s.is_lava(block) {
                        if ocean {
                            s.place(x, y, z, s.ids.magma);
                        } else if cold {
                            s.place(x, y, z, s.ids.netherrack);
                        } else if random.float() < 0.2 {
                            s.place(x, y, z, s.ids.magma);
                        }
                    } else if name == "minecraft:gold_block" && random.float() < 0.3 {
                        let around = [
                            [x - 1, y, z],
                            [x + 1, y, z],
                            [x, y, z - 1],
                            [x, y, z + 1],
                            [x, y + 1, z],
                        ];
                        let lava = around.iter().any(|&[ax, ay, az]| {
                            let near = s.get(ax, ay, az);
                            s.is_lava(near)
                        });
                        s.place(x, y, z, if lava { s.ids.lava } else { s.ids.air });
                    }
                }
            }
        }
    }
}
