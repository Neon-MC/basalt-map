//! A floor spot for an extra chest inside a village house template, written from Helix's
//! structure/jigsaw.go for its WithHouseChests option. Vanilla places no such chest; this is
//! for servers that want one.

use std::collections::HashMap;

use super::template::Template;

/// Where a chest goes in a house template, in template space.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChestSpot {
    pub pos: [i32; 3],
    pub facing: &'static str,
}

/// The four horizontal steps in the order chests try them, with the facing that looks along
/// each.
const CHEST_DIRS: [([i32; 2], &str); 4] =
    [([0, -1], "north"), ([0, 1], "south"), ([-1, 0], "west"), ([1, 0], "east")];
const WALL_DIRS: [[i32; 2]; 4] = [[1, 0], [-1, 0], [0, 1], [0, -1]];
/// Name parts of blocks a chest may not stand on or against.
const NOT_SOLID: [&str; 23] = [
    "door",
    "pane",
    "glass",
    "torch",
    "bed",
    "carpet",
    "flower",
    "wheat",
    "carrots",
    "potatoes",
    "beetroots",
    "short_grass",
    "tall_grass",
    "fern",
    "sapling",
    "fence",
    "wall",
    "stairs",
    "slab",
    "trapdoor",
    "lantern",
    "bell",
    "path",
];

struct Scan<'a> {
    names: HashMap<[i32; 3], &'a str>,
    size: [i32; 3],
}

impl Scan<'_> {
    fn name(&self, p: [i32; 3]) -> &str {
        self.names.get(&p).copied().unwrap_or("minecraft:air")
    }

    fn air(&self, p: [i32; 3]) -> bool {
        matches!(self.name(p), "minecraft:air" | "minecraft:structure_void" | "minecraft:cave_air")
    }

    fn solid(&self, p: [i32; 3]) -> bool {
        let name = self.name(p);
        if self.air(p)
            || matches!(
                name,
                "minecraft:jigsaw" | "minecraft:structure_block" | "minecraft:farmland"
            )
        {
            return false;
        }
        !NOT_SOLID.iter().any(|part| name.contains(part))
    }

    /// A wall in all four directions and a roof.
    fn inside(&self, p: [i32; 3]) -> bool {
        for [dx, dz] in WALL_DIRS {
            let mut q = p;
            let hit = loop {
                q = [q[0] + dx, q[1], q[2] + dz];
                if q[0] < 0 || q[2] < 0 || q[0] >= self.size[0] || q[2] >= self.size[2] {
                    break false;
                }
                let name = self.name(q);
                if self.solid(q) || name.contains("glass") || name.contains("door") {
                    break true;
                }
            };
            if !hit {
                return false;
            }
        }
        (p[1] + 1..self.size[1]).any(|y| !self.air([p[0], y, p[2]]))
    }

    fn door_near(&self, p: [i32; 3]) -> bool {
        (-1..=1)
            .any(|dx| (-1..=1).any(|dz| self.name([p[0] + dx, p[1], p[2] + dz]).contains("door")))
    }

    fn beside_door(&self, p: [i32; 3]) -> bool {
        CHEST_DIRS
            .iter()
            .any(|([dx, dz], _)| self.name([p[0] + dx, p[1], p[2] + dz]).contains("door"))
    }

    fn standing(&self, p: [i32; 3]) -> bool {
        self.air(p)
            && self.air([p[0], p[1] + 1, p[2]])
            && self.solid([p[0], p[1] - 1, p[2]])
            && self.inside(p)
    }

    fn against_wall(&self, p: [i32; 3]) -> bool {
        CHEST_DIRS.iter().any(|([dx, dz], _)| self.solid([p[0] + dx, p[1], p[2] + dz]))
    }

    /// The side with open air, the one away from a wall first.
    fn face(&self, p: [i32; 3]) -> &'static str {
        let open = |[dx, dz]: [i32; 2]| self.air([p[0] + dx, p[1], p[2] + dz]);
        let backed = CHEST_DIRS
            .iter()
            .find(|(d, _)| open(*d) && !self.air([p[0] - d[0], p[1], p[2] - d[1]]));
        let any = CHEST_DIRS.iter().find(|(d, _)| open(*d));
        backed.or(any).map_or("north", |(_, facing)| facing)
    }
}

/// A floor spot inside a house: air with air above, a solid floor, walls all round and a roof,
/// not next to a door. In a house with a bed the spot is beside the bed first. `None` when the
/// house has a chest or no room for one.
pub fn chest_spot(template: &Template) -> Option<ChestSpot> {
    let mut scan = Scan { names: HashMap::new(), size: template.size };
    let mut beds = Vec::new();
    for block in &template.blocks {
        let name = template.palette[block.state].name.as_str();
        if name.contains("chest") {
            return None;
        }
        scan.names.insert(block.pos, name);
        if name.ends_with("_bed") {
            beds.push(block.pos);
        }
    }
    let beside_bed: Vec<[i32; 3]> = beds
        .iter()
        .flat_map(|b| CHEST_DIRS.iter().map(move |([dx, dz], _)| [b[0] + dx, b[1], b[2] + dz]))
        .collect();
    let [sx, sy, sz] = template.size;
    let floor: Vec<[i32; 3]> = (1..sy - 1)
        .flat_map(|y| (1..sz - 1).flat_map(move |z| (1..sx - 1).map(move |x| [x, y, z])))
        .collect();
    // Beside a bed; any floor spot against a wall; any floor spot; then one diagonal to a door.
    let passes: [(&[[i32; 3]], bool, bool); 4] = [
        (&beside_bed, false, false),
        (&floor, true, false),
        (&floor, false, false),
        (&floor, false, true),
    ];
    for (candidates, wall, near_door) in passes {
        for &p in candidates {
            let clear = if near_door { !scan.beside_door(p) } else { !scan.door_near(p) };
            if scan.standing(p) && clear && (!wall || scan.against_wall(p)) {
                return Some(ChestSpot { pos: p, facing: scan.face(p) });
            }
        }
    }
    None
}
