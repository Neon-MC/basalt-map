//! Chunk arrays kept small: a block or biome id per position, stored by 16 x 16 x 16 section
//! as one value, a palette of up to 16 ids with half a byte each, one of up to 256 with a byte
//! each, or the ids as they are. A chunk made from another shares the sections it left alone.

use std::sync::Arc;

const SECTION: usize = 4096;

/// The most ids four bits can index. Most sections of terrain hold no more: stone, deepslate,
/// a few ores, dirt, gravel, air and water.
const SMALL: usize = 16;

enum Section {
    Uniform(u16),
    Small(Box<Small>),
    Paletted(Box<Paletted>),
    Dense(Box<[u16; SECTION]>),
}

/// Two indices a byte, the even position's in the low half.
struct Small {
    palette: Vec<u16>,
    indices: [u8; SECTION / 2],
}

impl Small {
    fn at(&self, index: usize) -> u16 {
        self.palette[usize::from(self.indices[index >> 1] >> ((index & 1) << 2) & 15)]
    }
}

struct Paletted {
    palette: Vec<u16>,
    indices: [u8; SECTION],
}

impl Section {
    fn pack(values: &[u16]) -> Self {
        let first = values[0];
        if values.iter().all(|&value| value == first) {
            return Self::Uniform(first);
        }
        let mut palette = vec![first];
        let mut indices = [0u8; SECTION];
        let (mut last, mut last_index) = (first, 0u8);
        // A row of 16 is mostly one id, the one before it, and is checked at once.
        for (slots, row) in indices.chunks_exact_mut(16).zip(values.chunks_exact(16)) {
            if row.iter().all(|&value| value == last) {
                slots.fill(last_index);
                continue;
            }
            for (slot, &value) in slots.iter_mut().zip(row) {
                if value != last {
                    let found = match palette.iter().position(|&known| known == value) {
                        Some(found) => found,
                        None if palette.len() < 256 => {
                            palette.push(value);
                            palette.len() - 1
                        }
                        None => return Self::Dense(Box::new(values.try_into().expect("a section"))),
                    };
                    (last, last_index) = (value, found as u8);
                }
                *slot = last_index;
            }
        }
        palette.shrink_to_fit();
        if palette.len() <= SMALL {
            let mut halves = [0u8; SECTION / 2];
            for (half, pair) in halves.iter_mut().zip(indices.chunks_exact(2)) {
                *half = pair[0] | pair[1] << 4;
            }
            return Self::Small(Box::new(Small { palette, indices: halves }));
        }
        Self::Paletted(Box::new(Paletted { palette, indices }))
    }

    fn at(&self, index: usize) -> u16 {
        match self {
            Self::Uniform(value) => *value,
            Self::Small(small) => small.at(index),
            Self::Paletted(paletted) => paletted.palette[usize::from(paletted.indices[index])],
            Self::Dense(values) => values[index],
        }
    }

    fn unpack(&self, out: &mut [u16]) {
        match self {
            Self::Uniform(value) => out.fill(*value),
            Self::Small(small) => {
                for (pair, &half) in out.chunks_exact_mut(2).zip(&small.indices) {
                    pair[0] = small.palette[usize::from(half & 15)];
                    pair[1] = small.palette[usize::from(half >> 4)];
                }
            }
            Self::Paletted(paletted) => {
                for (slot, &index) in out.iter_mut().zip(&paletted.indices) {
                    *slot = paletted.palette[usize::from(index)];
                }
            }
            Self::Dense(values) => out.copy_from_slice(&values[..]),
        }
    }
}

/// A whole chunk's ids, indexed `(y - MIN_Y) << 8 | z << 4 | x`.
pub struct Packed(Vec<Arc<Section>>);

impl Packed {
    pub fn new(values: &[u16]) -> Self {
        Self(values.chunks_exact(SECTION).map(|section| Arc::new(Section::pack(section))).collect())
    }

    /// The chunk to change a few ids of, sharing its sections until they change.
    pub fn patch(&self) -> Patch {
        Patch { sections: self.0.clone(), open: self.0.iter().map(|_| None).collect() }
    }

    /// The bytes it holds on the heap, leaving out sections `seen` already counted: a chunk
    /// shares the sections it left alone with the one it was made from.
    pub fn heap(&self, seen: &mut std::collections::HashSet<usize>) -> usize {
        let mut bytes = self.0.capacity() * size_of::<Arc<Section>>();
        for section in &self.0 {
            if !seen.insert(Arc::as_ptr(section) as usize) {
                continue;
            }
            bytes += 2 * size_of::<usize>() + size_of::<Section>();
            bytes += match &**section {
                Section::Uniform(_) => 0,
                Section::Small(small) => size_of::<Small>() + small.palette.capacity() * 2,
                Section::Paletted(paletted) => size_of::<Paletted>() + paletted.palette.capacity() * 2,
                Section::Dense(_) => SECTION * 2,
            };
        }
        bytes
    }

    /// How many sections there are.
    pub fn sections(&self) -> usize {
        self.0.len()
    }

    /// One section's ids.
    pub fn section(&self, section: usize) -> [u16; SECTION] {
        let mut out = [0; SECTION];
        self.0[section].unpack(&mut out);
        out
    }

    /// One section's id, if it holds only one.
    pub fn uniform(&self, section: usize) -> Option<u16> {
        match *self.0[section] {
            Section::Uniform(value) => Some(value),
            _ => None,
        }
    }

    pub fn at(&self, index: usize) -> u16 {
        self.0[index / SECTION].at(index % SECTION)
    }

    pub fn len(&self) -> usize {
        self.0.len() * SECTION
    }

    pub fn unpack(&self) -> Vec<u16> {
        let mut out = vec![0; self.len()];
        for (section, out) in self.0.iter().zip(out.chunks_exact_mut(SECTION)) {
            section.unpack(out);
        }
        out
    }
}

impl Default for Packed {
    fn default() -> Self {
        Self(Vec::new())
    }
}

/// A `Packed` chunk being changed: the sections written to are opened as plain ids and packed
/// again at the end, and the rest stay the ones the chunk it came from has.
pub struct Patch {
    sections: Vec<Arc<Section>>,
    open: Vec<Option<Box<[u16; SECTION]>>>,
}

impl Patch {
    pub fn at(&self, index: usize) -> u16 {
        match &self.open[index / SECTION] {
            Some(values) => values[index % SECTION],
            None => self.sections[index / SECTION].at(index % SECTION),
        }
    }

    pub fn set(&mut self, index: usize, value: u16) {
        let section = &self.sections[index / SECTION];
        let values = self.open[index / SECTION].get_or_insert_with(|| {
            let mut values = Box::new([0; SECTION]);
            section.unpack(&mut values[..]);
            values
        });
        values[index % SECTION] = value;
    }

    /// By world height.
    pub fn block(&self, x: usize, y: i32, z: usize) -> u16 {
        self.at(((y - crate::overworld::MIN_Y) as usize) << 8 | z << 4 | x)
    }

    /// By world height.
    pub fn set_block(&mut self, x: usize, y: i32, z: usize, value: u16) {
        self.set(((y - crate::overworld::MIN_Y) as usize) << 8 | z << 4 | x, value);
    }

    pub fn finish(self) -> Packed {
        let sections = self.sections.into_iter().zip(self.open).map(|(kept, open)| match open {
            Some(values) => Arc::new(Section::pack(&values[..])),
            None => kept,
        });
        Packed(sections.collect())
    }
}

/// One flag per position, set for few.
#[derive(Default, Clone)]
pub struct Bits(Vec<u64>);

impl Bits {
    pub fn new(flags: &[bool]) -> Self {
        if !flags.contains(&true) {
            return Self(Vec::new());
        }
        let mut words = vec![0u64; flags.len().div_ceil(64)];
        for (index, _) in flags.iter().enumerate().filter(|(_, flag)| **flag) {
            words[index / 64] |= 1 << (index % 64);
        }
        Self(words)
    }

    /// Whether no flag is set.
    pub fn heap(&self) -> usize {
        self.0.capacity() * 8
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn get(&self, index: usize) -> bool {
        self.0.get(index / 64).is_some_and(|word| word >> (index % 64) & 1 == 1)
    }

    /// Sets a flag among `len`.
    pub fn set(&mut self, index: usize, len: usize) {
        if self.0.is_empty() {
            self.0 = vec![0; len.div_ceil(64)];
        }
        self.0[index / 64] |= 1 << (index % 64);
    }

    pub fn unpack(&self, len: usize) -> Vec<bool> {
        if self.0.is_empty() {
            return Vec::new();
        }
        (0..len).map(|index| self.get(index)).collect()
    }
}

impl Packed {
    /// By world height.
    pub fn block(&self, x: usize, y: i32, z: usize) -> u16 {
        self.local(x, y - crate::overworld::MIN_Y, z)
    }

    /// By local height, `y - MIN_Y`.
    pub fn local(&self, x: usize, y: i32, z: usize) -> u16 {
        self.at((y as usize) << 8 | z << 4 | x)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_packing_reads_back() {
        // One id, 16, 17, 256 and 257 of them, a section each.
        let mut values = Vec::new();
        for ids in [1usize, 16, 17, 256, 257] {
            values.extend((0..SECTION).map(|i| ((i * 7 + i / 16) % ids) as u16 + 3));
        }
        let packed = Packed::new(&values);
        let kinds: Vec<_> = (packed.0.iter())
            .map(|section| match **section {
                Section::Uniform(_) => "uniform",
                Section::Small(_) => "small",
                Section::Paletted(_) => "paletted",
                Section::Dense(_) => "dense",
            })
            .collect();
        assert_eq!(kinds, ["uniform", "small", "paletted", "paletted", "dense"]);
        assert_eq!(packed.unpack(), values);
        assert!(values.iter().enumerate().all(|(i, &value)| packed.at(i) == value));

        let mut patch = packed.patch();
        patch.set(SECTION + 5, 999);
        let patched = patch.finish();
        assert_eq!(patched.at(SECTION + 5), 999);
        assert_eq!(patched.at(SECTION + 4), values[SECTION + 4]);
    }
}
