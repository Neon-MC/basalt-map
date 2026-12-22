//! `minecraft:structure_template_feature`: an `.mcstructure` template placed as it is, which the
//! sulfur springs are (BDS's StructureTemplateFeature, written from Helix's
//! overworld/structuretemplate.go). The template gets a random quarter turn, around its centre
//! when `rotate_around_center` is set, with its layer `ground_level` at the origin's height. The
//! origin, or a spot on a spiral out to `adjustment_radius`, must pass every constraint, which
//! test their cells from the origin itself and not lowered by the ground level as the blocks are.

use std::sync::{Arc, OnceLock};

use serde_json::Value;

use super::feature::{BlockEntity, EntityKind, Feature, FeatureWorld};
use super::features::Matcher;
use crate::rand::Mt;
use crate::structure::Templates;
use crate::structure::template::McStructure;

type Cell = [i32; 3];

/// How far the ground under a template may lie from the layer below its ground level.
const TOLERANCE: i32 = 2;

pub struct StructureTemplate {
    templates: Arc<Templates>,
    path: String,
    radius: i32,
    ground: i32,
    centred: bool,
    leveled: bool,
    unburied: bool,
    /// The blocks the template may take the place of, and whether only its solid cells ask.
    intersects: Option<(Matcher, bool)>,
    loaded: OnceLock<Option<Loaded>>,
}

/// A template with the cells its constraints test.
struct Loaded {
    template: McStructure,
    ground: i32,
    level: Vec<Cell>,
    open: Vec<Cell>,
    solid: Vec<Cell>,
    other: Vec<Cell>,
}

/// A spot the template is tried at: the origin, the quarter turns and the pivot.
#[derive(Clone, Copy)]
struct Spot {
    origin: Cell,
    turns: i32,
    pivot: [i32; 2],
}

impl Spot {
    /// Where a template cell lands, turned as BDS turns it: a quarter takes (x, z) to (-z, x).
    fn at(&self, [cx, cy, cz]: Cell) -> Cell {
        let (x, z) = (cx + self.pivot[0], cz + self.pivot[1]);
        let (x, z) = match self.turns {
            1 => (-z, x),
            2 => (-x, -z),
            3 => (z, -x),
            _ => (x, z),
        };
        [self.origin[0] + x, self.origin[1] + cy, self.origin[2] + z]
    }
}

impl StructureTemplate {
    pub fn parse(raw: &Value, templates: &Arc<Templates>) -> Option<Self> {
        let name = raw.get("structure_name")?.as_str()?.strip_prefix("minecraft:")?;
        let int = |key: &str| raw.get(key).and_then(Value::as_i64).unwrap_or(0) as i32;
        let constraints = raw.get("constraints");
        let constraint = |key: &str| constraints.and_then(|all| all.get(key));
        let intersects = constraint("block_intersection").map(|rule| {
            let allowed = rule.get("block_allowlist").and_then(Value::as_array);
            let only_solid = rule
                .get("only_check_intersection_for_motion_blocking_blocks")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            (Matcher::parse(allowed.map_or(&[], Vec::as_slice)), only_solid)
        });
        Some(Self {
            templates: templates.clone(),
            path: format!("minecraft/{name}"),
            radius: int("adjustment_radius"),
            ground: int("ground_level"),
            centred: raw.get("rotate_around_center").and_then(Value::as_bool).unwrap_or(false),
            leveled: constraint("leveled").is_some(),
            unburied: constraint("unburied").is_some(),
            intersects,
            loaded: OnceLock::new(),
        })
    }

    /// Reads the template and lists the cells each constraint tests. A template that can't be
    /// read leaves the feature placing nothing.
    fn load(&self, w: &FeatureWorld<'_>) -> Option<Loaded> {
        let registry = w.registry();
        let template = self.templates.mcstructure(&self.path).ok()?;
        let [sx, sy, sz] = template.size;
        let air = registry.default_state("minecraft:air");
        let filled = |cell: Option<u16>| cell.is_some() && cell != air;
        let ground = if self.ground < 0 { 0 } else { self.ground.min(sy.max(2) - 1) };
        let (mut level, mut open) = (Vec::new(), Vec::new());
        let (mut solid, mut other) = (Vec::new(), Vec::new());
        for x in 0..sx {
            for z in 0..sz {
                // The ground under every filled cell of the ground layer, and the open air over
                // every filled cell of the top.
                if filled(template.cell(x, ground, z)) {
                    level.push([x, -1, z]);
                }
                if filled(template.cell(x, sy - 1, z)) {
                    open.push([x, sy, z]);
                }
            }
        }
        for x in 0..sx {
            for y in 0..sy {
                for z in 0..sz {
                    match template.cell(x, y, z) {
                        None => {}
                        Some(block) if w.solid_material(block) => solid.push([x, y, z]),
                        Some(_) => other.push([x, y, z]),
                    }
                }
            }
        }
        Some(Loaded { template, ground, level, open, solid, other })
    }

    fn fits(&self, w: &mut FeatureWorld<'_>, loaded: &Loaded, spot: Spot) -> bool {
        if self.leveled && !loaded.level.iter().all(|&cell| Self::on_ground(w, spot.at(cell))) {
            return false;
        }
        if self.unburied {
            let air = Some(w.blocks.air);
            if !loaded.open.iter().all(|&cell| block_at(w, spot.at(cell)) == air) {
                return false;
            }
        }
        let Some((allowed, only_solid)) = &self.intersects else { return true };
        let registry = w.registry();
        let mut free = |cells: &[Cell]| {
            cells.iter().all(|&cell| {
                block_at(w, spot.at(cell)).is_some_and(|block| allowed.matches(registry, block))
            })
        };
        free(&loaded.solid) && (*only_solid || free(&loaded.other))
    }

    /// Whether the top of the ground, a solid block with none above it, is within two blocks of
    /// a cell.
    fn on_ground(w: &mut FeatureWorld<'_>, [x, y, z]: Cell) -> bool {
        let mut solid = solid_at(w, [x, y - TOLERANCE, z]);
        for dy in 1 - TOLERANCE..=TOLERANCE + 1 {
            let above = solid_at(w, [x, y + dy, z]);
            if solid && !above {
                return true;
            }
            solid = above;
        }
        false
    }

    /// Places the template's blocks, its ground layer at the origin's height. Cells the
    /// template leaves alone keep the world's block.
    fn build(&self, w: &mut FeatureWorld<'_>, loaded: &Loaded, spot: Spot) {
        let template = &loaded.template;
        let [sx, sy, sz] = template.size;
        for tx in 0..sx {
            for ty in 0..sy {
                for tz in 0..sz {
                    let Some(block) = template.cell(tx, ty, tz) else { continue };
                    let [x, y, z] = spot.at([tx, ty - loaded.ground, tz]);
                    w.set(x, y, z, block);
                    if template.wet(tx, ty, tz) {
                        w.set_wet(x, y, z);
                    }
                }
            }
        }
        for &([tx, ty, tz], id) in &template.entities {
            if template.cell(tx, ty, tz).is_some() {
                let position = spot.at([tx, ty - loaded.ground, tz]);
                w.set_entity(BlockEntity { position, kind: EntityKind::Plain { id } });
            }
        }
    }
}

fn block_at(w: &mut FeatureWorld<'_>, [x, y, z]: Cell) -> Option<u16> {
    w.block(x, y, z)
}

fn solid_at(w: &mut FeatureWorld<'_>, cell: Cell) -> bool {
    block_at(w, cell).is_some_and(|block| w.solid_material(block))
}

impl Feature for StructureTemplate {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) -> Option<Cell> {
        let loaded = self.loaded.get_or_init(|| self.load(w)).as_ref()?;
        let turns = r.int_n(4);
        let [sx, _, sz] = loaded.template.size;
        let pivot = if self.centred { [-(sx / 2), -(sz / 2)] } else { [0, 0] };
        // The spiral of spots: runs of 1, 1, 2, 2, 3, 3 steps, a quarter turn after each.
        let spots = (2 * self.radius + 1) * (2 * self.radius + 1);
        let (mut dx, mut dz) = (0, 0);
        let (mut step_x, mut step_z) = (1, 0);
        let (mut run, mut tried) = (1, 0);
        while tried < spots {
            let steps = run;
            for _ in 0..steps {
                let spot = Spot { origin: [x + dx, y, z + dz], turns, pivot };
                if self.fits(w, loaded, spot) {
                    self.build(w, loaded, spot);
                    return Some(spot.origin);
                }
                (dx, dz) = (dx + step_x, dz + step_z);
            }
            if step_z != 0 {
                run += 1;
            }
            (step_x, step_z) = (-step_z, step_x);
            tried += steps;
        }
        None
    }
}
