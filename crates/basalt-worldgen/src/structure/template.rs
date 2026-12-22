//! Structure templates as the game ships them: Java Edition `.nbt` files, the form BDS keeps
//! most structure pieces in (it converts their Java block states when it loads them, 1.26.52
//! sub_D2B9E40), and Bedrock `.mcstructure` files.

use std::collections::BTreeMap;

use basalt_protocol::Tag;

use super::nbt::{ints, read_gzip_java, read_little, read_zlib_little, text};
use crate::blocks::Registry;

/// One template block state: its name ("minecraft:oak_stairs") and properties, as Java names
/// them. A Bedrock template's states keep their Bedrock names.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TemplateState {
    pub name: String,
    pub props: BTreeMap<String, String>,
}

/// A block of a template: where it is inside it, its palette index and its block entity data.
#[derive(Debug, Clone)]
pub struct TemplateBlock {
    pub pos: [i32; 3],
    pub state: usize,
    pub nbt: Option<Tag>,
}

impl TemplateBlock {
    /// A text field of the block entity data, as a data marker's `metadata`.
    pub fn text(&self, key: &str) -> Option<&str> {
        text(self.nbt.as_ref()?.get(key))
    }
}

/// An entity of a template, as villagers and animals are.
#[derive(Debug, Clone)]
pub struct TemplateEntity {
    pub pos: [f64; 3],
    pub block_pos: [i32; 3],
    pub nbt: Option<Tag>,
}

#[derive(Debug, Clone, Default)]
pub struct Template {
    pub size: [i32; 3],
    pub palette: Vec<TemplateState>,
    pub blocks: Vec<TemplateBlock>,
    pub entities: Vec<TemplateEntity>,
    /// An `.mcstructure` template, whose jigsaws name their final states by Bedrock names.
    pub bedrock: bool,
    /// A Java template's DataVersion, the Java release it was saved by.
    pub data_version: i32,
}

impl Template {
    /// Reads a gzipped Java template.
    pub fn from_nbt(raw: &[u8]) -> Result<Self, String> {
        let root = read_gzip_java(raw)?;
        let size = ints(root.get("size")).ok_or("bad size")?;
        let data_version = root.get("DataVersion").and_then(Tag::as_int).unwrap_or(0) as i32;
        let mut template = Self { size, data_version, ..Self::default() };
        for entry in list(root.get("palette")) {
            let name = text(entry.get("Name")).unwrap_or("").to_string();
            let mut props = BTreeMap::new();
            if let Some(Tag::Compound(fields)) = entry.get("Properties") {
                for (key, value) in fields {
                    if let Some(value) = value.as_bytes() {
                        let key = String::from_utf8_lossy(key).into_owned();
                        props.insert(key, String::from_utf8_lossy(value).into_owned());
                    }
                }
            }
            template.palette.push(TemplateState { name, props });
        }
        for (i, block) in list(root.get("blocks")).enumerate() {
            let pos = ints(block.get("pos")).ok_or_else(|| format!("block {i} has a bad pos"))?;
            let state = block.get("state").and_then(Tag::as_int).map(|state| state as usize);
            let state = state.filter(|&state| state < template.palette.len());
            let state = state.ok_or_else(|| format!("block {i} has a bad state"))?;
            let nbt = block.get("nbt").filter(|tag| matches!(tag, Tag::Compound(_))).cloned();
            template.blocks.push(TemplateBlock { pos, state, nbt });
        }
        for entity in list(root.get("entities")) {
            let mut pos = [0.0; 3];
            if let Some(Tag::List(_, values)) = entity.get("pos") {
                for (slot, value) in pos.iter_mut().zip(values) {
                    if let Tag::Double(value) = value {
                        *slot = *value;
                    }
                }
            }
            let block_pos = ints(entity.get("blockPos")).unwrap_or_default();
            template.entities.push(TemplateEntity {
                pos,
                block_pos,
                nbt: entity.get("nbt").cloned(),
            });
        }
        Ok(template)
    }

    /// Reads an `.mcstructure` file as a template with its block names, block entity data and
    /// entities, for pieces BDS keeps in that format. An entity's position is kept relative to
    /// the template, from its saved `Pos` less `structure_world_origin`.
    pub fn from_mcstructure(raw: &[u8]) -> Result<Self, String> {
        let root = read_little(raw)?;
        let size = ints(root.get("size")).ok_or("bad size")?;
        let body = body(&root)?;
        let indices = first_layer(&body, size)?;
        let mut template = Self { size, bedrock: true, ..Self::default() };
        let default = body.get("palette").and_then(|palette| palette.get("default"));
        for entry in list(default.and_then(|d| d.get("block_palette"))) {
            let name = text(entry.get("name")).unwrap_or("").to_string();
            // A block's own states aren't kept, so it's placed in its default state, as Helix's
            // mcstructure.go does. The only vanilla .mcstructure pieces, the bastion mob pieces,
            // hold a jigsaw and air.
            let mut props = BTreeMap::new();
            if name == "minecraft:jigsaw" {
                // The rotation state is the jigsaw's top in Bedrock's direction order, south
                // first: with it, the bastion mob pieces that join aligned jigsaws turn as all
                // 140 piglins, brutes and hoglins of seed 12345's four bastions do on BDS.
                let state =
                    |key| entry.get("states").and_then(|s| s.get(key)).and_then(Tag::as_int);
                let facing = state("facing_direction").unwrap_or(0);
                let rotation = state("rotation").unwrap_or(0);
                const FACINGS: [&str; 6] = ["down", "up", "north", "south", "west", "east"];
                if let Some(front) = usize::try_from(facing).ok().and_then(|f| FACINGS.get(f)) {
                    let top = ["south", "west", "north", "east"][(rotation & 3) as usize];
                    props.insert("orientation".to_string(), format!("{front}_{top}"));
                }
            }
            template.palette.push(TemplateState { name, props });
        }
        let positions = default.and_then(|d| d.get("block_position_data"));
        let [_, sy, sz] = size;
        for (i, index) in indices.iter().enumerate() {
            let Some(state) = index.as_int().map(|state| state as usize) else { continue };
            if state >= template.palette.len() {
                continue;
            }
            let i32_index = i as i32;
            let pos = [i32_index / (sy * sz), i32_index / sz % sy, i32_index % sz];
            let nbt = positions
                .and_then(|p| p.get(&i.to_string()))
                .and_then(|d| d.get("block_entity_data"))
                .cloned();
            template.blocks.push(TemplateBlock { pos, state, nbt });
        }
        let origin: [i32; 3] = ints(root.get("structure_world_origin")).unwrap_or_default();
        for entity in list(body.get("entities")) {
            let mut pos = [0.0; 3];
            if let Some(Tag::List(_, values)) = entity.get("Pos") {
                for ((slot, value), origin) in pos.iter_mut().zip(values).zip(origin) {
                    if let Tag::Float(value) = value {
                        *slot = f64::from(*value) - f64::from(origin);
                    }
                }
            }
            let block_pos = pos.map(|v| v.floor() as i32);
            template.entities.push(TemplateEntity { pos, block_pos, nbt: Some(entity.clone()) });
        }
        Ok(template)
    }
}

/// An `.mcstructure` template resolved to block states, cell by cell, for features that place
/// it as it is (the sulfur springs). Cells the template leaves alone are `None`.
#[derive(Debug, Clone, Default)]
pub struct McStructure {
    pub size: [i32; 3],
    /// Index `z + size_z * (y + size_y * x)`.
    cells: Vec<Option<u16>>,
    /// The cells whose second layer is water: a block placed holding water, as the springs'
    /// spikes are. Empty when no cell is.
    wet: Vec<bool>,
    /// The cells with a block entity, as the springs' potent sulfur, and its id.
    pub entities: Vec<([i32; 3], &'static str)>,
}

impl McStructure {
    /// Reads an `.mcstructure` file. Palette states the registry doesn't know leave their cells
    /// alone.
    pub fn read(raw: &[u8], registry: &Registry) -> Result<Self, String> {
        let root = read_little(raw)?;
        let size = ints(root.get("size")).ok_or("bad size")?;
        let body = body(&root)?;
        let indices = first_layer(&body, size)?;
        let default = body.get("palette").and_then(|palette| palette.get("default"));
        let states: Vec<Option<u16>> = list(default.and_then(|d| d.get("block_palette")))
            .map(|entry| {
                let name = entry.get("name").and_then(Tag::as_bytes)?;
                let states = match entry.get("states") {
                    Some(Tag::Compound(states)) => states.as_slice(),
                    _ => &[],
                };
                registry.by_hash(crate::blocks::block_hash(name, states))
            })
            .collect();
        let cells = indices
            .iter()
            .map(|index| {
                let index = usize::try_from(index.as_int()?).ok()?;
                states.get(index).copied().flatten()
            })
            .collect();
        let palette: Vec<&Tag> = list(default.and_then(|d| d.get("block_palette"))).collect();
        let water = |index: &Tag| {
            let at = usize::try_from(index.as_int().unwrap_or(-1)).ok();
            let entry = at.and_then(|at| palette.get(at));
            let name = entry.and_then(|entry| entry.get("name")).and_then(Tag::as_bytes);
            name.is_some_and(|name| {
                matches!(name.as_ref(), b"minecraft:water" | b"minecraft:flowing_water")
            })
        };
        let wet: Vec<bool> = match list(body.get("block_indices")).nth(1) {
            Some(Tag::List(_, layer)) if layer.len() == indices.len() => {
                layer.iter().map(water).collect()
            }
            _ => Vec::new(),
        };
        let wet = if wet.contains(&true) { wet } else { Vec::new() };
        let mut entities = Vec::new();
        if let Some(Tag::Compound(positions)) = default.and_then(|d| d.get("block_position_data")) {
            for (key, data) in positions {
                let index = std::str::from_utf8(key).ok().and_then(|key| key.parse::<i32>().ok());
                let id = data.get("block_entity_data").and_then(|entity| entity.get("id"));
                let (Some(index), Some(id)) = (index, id.and_then(Tag::as_bytes)) else { continue };
                if index < 0 || index as usize >= indices.len() {
                    continue;
                }
                let Some(id) = entity_name(id) else { continue };
                let [_, sy, sz] = size;
                entities.push(([index / (sy * sz), index / sz % sy, index % sz], id));
            }
        }
        // The compound's order is the file's; a fixed one keeps placement the same.
        entities.sort_unstable();
        Ok(Self { size, cells, wet, entities })
    }

    /// Whether a template cell's block holds water.
    pub fn wet(&self, x: i32, y: i32, z: i32) -> bool {
        let [sx, sy, sz] = self.size;
        if x < 0 || y < 0 || z < 0 || x >= sx || y >= sy || z >= sz {
            return false;
        }
        self.wet.get((z + sz * (y + sy * x)) as usize).copied().unwrap_or(false)
    }

    /// The block at a template position.
    pub fn cell(&self, x: i32, y: i32, z: i32) -> Option<u16> {
        let [sx, sy, sz] = self.size;
        if x < 0 || y < 0 || z < 0 || x >= sx || y >= sy || z >= sz {
            return None;
        }
        self.cells[(z + sz * (y + sy * x)) as usize]
    }
}

/// The block entity ids `.mcstructure` templates placed by features carry.
fn entity_name(id: &[u8]) -> Option<&'static str> {
    match id {
        b"PotentSulfurBlock" => Some("PotentSulfurBlock"),
        _ => None,
    }
}

fn list(tag: Option<&Tag>) -> impl Iterator<Item = &Tag> {
    let items = match tag {
        Some(Tag::List(_, items)) => items.as_slice(),
        _ => &[],
    };
    items.iter()
}

/// The structure compound of an `.mcstructure` root. A `compression` of 1 stores it as
/// zlib-compressed little-endian NBT in a byte array (BDS 1.26.60 sub_D8306C0).
fn body(root: &Tag) -> Result<Tag, String> {
    let compression = match root.get("compression") {
        None => 0,
        Some(Tag::Int(level)) => *level,
        Some(_) => return Err("compression must be 0 (none) or 1 (zlib)".into()),
    };
    match (compression, root.get("structure")) {
        (0, Some(tag @ Tag::Compound(_))) => Ok(tag.clone()),
        (0, _) => Err("no structure compound".into()),
        (1, Some(Tag::ByteArray(raw))) if !raw.is_empty() => read_zlib_little(raw),
        (1, _) => Err("invalid zlib-compressed structure".into()),
        (level, _) => Err(format!("compression must be 0 (none) or 1 (zlib), not {level}")),
    }
}

/// The palette indices of an `.mcstructure`'s first block layer.
fn first_layer(body: &Tag, [sx, sy, sz]: [i32; 3]) -> Result<Vec<Tag>, String> {
    let layer = list(body.get("block_indices")).next().ok_or("no block indices")?;
    let Tag::List(_, indices) = layer else { return Err("no block indices".into()) };
    let cells = sx as i64 * sy as i64 * sz as i64;
    if indices.len() as i64 != cells {
        return Err(format!("{} block indices for {cells} cells", indices.len()));
    }
    Ok(indices.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use bytes::{Bytes, BytesMut};

    fn compound(entries: Vec<(&'static str, Tag)>) -> Tag {
        Tag::Compound(
            entries.into_iter().map(|(k, v)| (Bytes::from_static(k.as_bytes()), v)).collect(),
        )
    }

    #[test]
    fn mcstructure_bodies_may_be_zlib_compressed() {
        let marker = compound(vec![("marker", Tag::Int(42))]);
        let plain = compound(vec![("structure", marker.clone())]);
        assert_eq!(body(&plain).unwrap(), marker);

        let mut nbt = BytesMut::new();
        marker.write_le(b"", &mut nbt);
        let mut packed = Vec::new();
        let mut encoder = flate2::write::ZlibEncoder::new(&mut packed, flate2::Compression::fast());
        std::io::Write::write_all(&mut encoder, &nbt).unwrap();
        encoder.finish().unwrap();
        let root = compound(vec![
            ("compression", Tag::Int(1)),
            ("structure", Tag::ByteArray(Bytes::from(packed))),
        ]);
        assert_eq!(body(&root).unwrap(), marker);

        for bad in [
            compound(vec![("compression", Tag::Int(2)), ("structure", marker.clone())]),
            compound(vec![("compression", Tag::String(Bytes::from_static(b"1")))]),
            compound(vec![
                ("compression", Tag::Int(1)),
                ("structure", Tag::ByteArray(Bytes::from_static(&[1, 2, 3]))),
            ]),
            compound(vec![("compression", Tag::Int(1)), ("structure", marker.clone())]),
            compound(vec![]),
        ] {
            assert!(body(&bad).is_err(), "{bad:?}");
        }
    }
}
