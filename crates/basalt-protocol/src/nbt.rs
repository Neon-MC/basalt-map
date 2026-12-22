//! NBT in Bedrock's two encodings. The network one uses varints and has no length prefix, so
//! [`Nbt`] walks a value to find its end and keeps the raw bytes. Saved worlds use plain
//! little-endian, which [`Tag`] reads and writes as a tree.

use bytes::{Bytes, BytesMut};

use crate::codec::{Reader, Wire, WriteExt};
use crate::error::{Error, Result};

const MAX_DEPTH: u32 = 64;

const END: u8 = 0;
const BYTE: u8 = 1;
const SHORT: u8 = 2;
const INT: u8 = 3;
const LONG: u8 = 4;
const FLOAT: u8 = 5;
const DOUBLE: u8 = 6;
const BYTE_ARRAY: u8 = 7;
const STRING: u8 = 8;
const LIST: u8 = 9;
const COMPOUND: u8 = 10;
const INT_ARRAY: u8 = 11;
const LONG_ARRAY: u8 = 12;

/// One encoded NBT value, kept as its original bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Nbt(pub Bytes);

impl Nbt {
    /// An unnamed, empty compound.
    pub const EMPTY: Self = Self(Bytes::from_static(&[COMPOUND, 0, 0]));
}

impl Default for Nbt {
    fn default() -> Self {
        Self::EMPTY
    }
}

impl Wire for Nbt {
    fn decode(r: &mut Reader) -> Result<Self> {
        let before = r.remaining();
        let mut walker = Reader::new(r.peek());
        let tag = walker.read_u8()?;
        if tag != END {
            walker.read_string()?;
            skip(&mut walker, tag, 0)?;
        }
        let consumed = before - walker.remaining();
        Ok(Self(r.read_bytes(consumed)?))
    }

    fn encode(&self, w: &mut BytesMut) {
        w.extend_from_slice(&self.0);
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Tag {
    Byte(i8),
    Short(i16),
    Int(i32),
    Long(i64),
    Float(f32),
    Double(f64),
    ByteArray(Bytes),
    String(Bytes),
    List(u8, Vec<Tag>),
    Compound(Vec<(Bytes, Tag)>),
    IntArray(Vec<i32>),
    LongArray(Vec<i64>),
}

#[derive(Clone, Copy)]
enum Encoding {
    LittleEndian,
    Network,
}

impl Tag {
    /// Reads one named tag as stored on disk, returning its name and value.
    pub fn read_le(r: &mut Reader) -> Result<(Bytes, Self)> {
        Self::read(r, Encoding::LittleEndian)
    }

    /// Reads a network-encoded tag, as the client sends block entities (var-int lengths).
    pub fn read_network(r: &mut Reader) -> Result<(Bytes, Self)> {
        Self::read(r, Encoding::Network)
    }

    fn read(r: &mut Reader, encoding: Encoding) -> Result<(Bytes, Self)> {
        let id = r.read_u8()?;
        let name = read_string_at(r, encoding)?;
        Ok((name, Self::read_payload(r, id, 0, encoding)?))
    }

    fn read_payload(r: &mut Reader, id: u8, depth: u32, encoding: Encoding) -> Result<Self> {
        if depth > MAX_DEPTH {
            return Err(Error::InvalidNbt("nesting too deep"));
        }
        Ok(match id {
            BYTE => Self::Byte(r.read_i8()?),
            SHORT => Self::Short(r.read_i16_le()?),
            INT => Self::Int(read_int_at(r, encoding)?),
            LONG => Self::Long(read_long_at(r, encoding)?),
            FLOAT => Self::Float(r.read_f32()?),
            DOUBLE => Self::Double(r.read_f64()?),
            BYTE_ARRAY => {
                let len = read_length_at(r, encoding)?;
                Self::ByteArray(r.read_bytes(len)?)
            }
            STRING => Self::String(read_string_at(r, encoding)?),
            LIST => {
                let element = r.read_u8()?;
                let count = read_length_at(r, encoding)?;
                let items =
                    r.read_vec(count, |r| Self::read_payload(r, element, depth + 1, encoding))?;
                Self::List(element, items)
            }
            COMPOUND => {
                let mut entries = Vec::new();
                loop {
                    let child = r.read_u8()?;
                    if child == END {
                        break Self::Compound(entries);
                    }
                    let name = read_string_at(r, encoding)?;
                    entries.push((name, Self::read_payload(r, child, depth + 1, encoding)?));
                }
            }
            INT_ARRAY => {
                let count = read_length_at(r, encoding)?;
                Self::IntArray(r.read_vec(count, |r| read_int_at(r, encoding))?)
            }
            LONG_ARRAY => {
                let count = read_length_at(r, encoding)?;
                Self::LongArray(r.read_vec(count, |r| read_long_at(r, encoding))?)
            }
            _ => return Err(Error::InvalidNbt("unknown tag")),
        })
    }

    pub fn write_le(&self, name: &[u8], w: &mut BytesMut) {
        self.write_named(name, w, Encoding::LittleEndian);
    }

    pub fn write_network(&self, name: &[u8], w: &mut BytesMut) {
        self.write_named(name, w, Encoding::Network);
    }

    /// Looks up a child of a compound.
    pub fn get(&self, key: &str) -> Option<&Self> {
        match self {
            Self::Compound(entries) => {
                entries.iter().find(|(name, _)| name == key.as_bytes()).map(|(_, tag)| tag)
            }
            _ => None,
        }
    }

    pub fn as_int(&self) -> Option<i64> {
        match *self {
            Self::Byte(v) => Some(i64::from(v)),
            Self::Short(v) => Some(i64::from(v)),
            Self::Int(v) => Some(i64::from(v)),
            Self::Long(v) => Some(v),
            _ => None,
        }
    }

    pub fn as_bytes(&self) -> Option<&Bytes> {
        match self {
            Self::String(v) => Some(v),
            _ => None,
        }
    }

    fn id(&self) -> u8 {
        match self {
            Self::Byte(_) => BYTE,
            Self::Short(_) => SHORT,
            Self::Int(_) => INT,
            Self::Long(_) => LONG,
            Self::Float(_) => FLOAT,
            Self::Double(_) => DOUBLE,
            Self::ByteArray(_) => BYTE_ARRAY,
            Self::String(_) => STRING,
            Self::List(..) => LIST,
            Self::Compound(_) => COMPOUND,
            Self::IntArray(_) => INT_ARRAY,
            Self::LongArray(_) => LONG_ARRAY,
        }
    }

    fn write_named(&self, name: &[u8], w: &mut BytesMut, encoding: Encoding) {
        w.write_u8(self.id());
        write_string(name, w, encoding);
        self.write_payload(w, encoding);
    }

    fn write_payload(&self, w: &mut BytesMut, encoding: Encoding) {
        use Encoding::{LittleEndian, Network};

        match self {
            Self::Byte(v) => w.write_i8(*v),
            Self::Short(v) => w.write_i16_le(*v),
            Self::Int(v) => write_int(*v, w, encoding),
            Self::Long(v) => match encoding {
                LittleEndian => w.write_i64_le(*v),
                Network => w.write_var_i64(*v),
            },
            Self::Float(v) => w.write_f32(*v),
            Self::Double(v) => w.write_f64(*v),
            Self::ByteArray(v) => {
                write_int(v.len() as i32, w, encoding);
                w.extend_from_slice(v);
            }
            Self::String(v) => write_string(v, w, encoding),
            Self::List(element, items) => {
                w.write_u8(*element);
                write_int(items.len() as i32, w, encoding);
                items.iter().for_each(|item| item.write_payload(w, encoding));
            }
            Self::Compound(entries) => {
                for (name, tag) in entries {
                    tag.write_named(name, w, encoding);
                }
                w.write_u8(END);
            }
            Self::IntArray(v) => {
                write_int(v.len() as i32, w, encoding);
                v.iter().for_each(|&item| write_int(item, w, encoding));
            }
            Self::LongArray(v) => {
                write_int(v.len() as i32, w, encoding);
                for &item in v {
                    match encoding {
                        LittleEndian => w.write_i64_le(item),
                        Network => w.write_var_i64(item),
                    }
                }
            }
        }
    }
}

fn read_string_at(r: &mut Reader, encoding: Encoding) -> Result<Bytes> {
    match encoding {
        Encoding::LittleEndian => {
            let len = r.read_u16_le()?;
            r.read_bytes(usize::from(len))
        }
        Encoding::Network => r.read_string(),
    }
}

fn read_length_at(r: &mut Reader, encoding: Encoding) -> Result<usize> {
    let raw = read_int_at(r, encoding)?;
    usize::try_from(raw).map_err(|_| Error::InvalidNbt("negative length"))
}

fn read_int_at(r: &mut Reader, encoding: Encoding) -> Result<i32> {
    match encoding {
        Encoding::LittleEndian => r.read_i32_le(),
        Encoding::Network => r.read_var_i32(),
    }
}

fn read_long_at(r: &mut Reader, encoding: Encoding) -> Result<i64> {
    match encoding {
        Encoding::LittleEndian => r.read_i64_le(),
        Encoding::Network => r.read_var_i64(),
    }
}

fn write_int(v: i32, w: &mut BytesMut, encoding: Encoding) {
    match encoding {
        Encoding::LittleEndian => w.write_i32_le(v),
        Encoding::Network => w.write_var_i32(v),
    }
}

fn write_string(v: &[u8], w: &mut BytesMut, encoding: Encoding) {
    match encoding {
        Encoding::LittleEndian => {
            w.write_u16_le(v.len() as u16);
            w.extend_from_slice(v);
        }
        Encoding::Network => w.write_string(v),
    }
}

fn length(r: &mut Reader) -> Result<usize> {
    usize::try_from(r.read_var_i32()?).map_err(|_| Error::InvalidNbt("negative length"))
}

fn skip(r: &mut Reader, tag: u8, depth: u32) -> Result<()> {
    if depth > MAX_DEPTH {
        return Err(Error::InvalidNbt("nesting too deep"));
    }
    match tag {
        BYTE => drop(r.read_u8()?),
        SHORT => drop(r.read_i16_le()?),
        INT => drop(r.read_var_i32()?),
        LONG => drop(r.read_var_i64()?),
        FLOAT => drop(r.read_f32()?),
        DOUBLE => drop(r.read_f64()?),
        BYTE_ARRAY => {
            let len = length(r)?;
            r.read_bytes(len)?;
        }
        STRING => drop(r.read_string()?),
        LIST => {
            let element = r.read_u8()?;
            let count = length(r)?;
            if element == END && count != 0 {
                return Err(Error::InvalidNbt("non-empty list of end tags"));
            }
            // Every element takes at least a byte, which caps this loop at the packet
            // size. A compound element can be just its end tag.
            if count > r.remaining() {
                return Err(Error::InvalidNbt("list longer than packet"));
            }
            for _ in 0..count {
                skip(r, element, depth + 1)?;
            }
        }
        COMPOUND => loop {
            let child = r.read_u8()?;
            if child == END {
                break;
            }
            r.read_string()?;
            skip(r, child, depth + 1)?;
        },
        INT_ARRAY => {
            for _ in 0..length(r)? {
                r.read_var_i32()?;
            }
        }
        LONG_ARRAY => {
            for _ in 0..length(r)? {
                r.read_var_i64()?;
            }
        }
        _ => return Err(Error::InvalidNbt("unknown tag")),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(bytes: &'static [u8]) -> Result<(Nbt, usize)> {
        let mut r = Reader::new(Bytes::from_static(bytes));
        let nbt = Nbt::decode(&mut r)?;
        Ok((nbt, r.remaining()))
    }

    fn sample() -> Tag {
        Tag::Compound(vec![
            (Bytes::from_static(b"n"), Tag::Int(-5)),
            (Bytes::from_static(b"s"), Tag::String(Bytes::from_static(b"hi"))),
            (Bytes::from_static(b"l"), Tag::List(BYTE, vec![Tag::Byte(1), Tag::Byte(2)])),
            (Bytes::from_static(b"a"), Tag::IntArray(vec![1, -1])),
        ])
    }

    #[test]
    fn little_endian_round_trips() {
        let mut w = BytesMut::new();
        sample().write_le(b"root", &mut w);
        let (name, tag) = Tag::read_le(&mut Reader::new(w.freeze())).unwrap();
        assert_eq!(&name[..], b"root");
        assert_eq!(tag, sample());
    }

    #[test]
    fn network_output_is_valid_network_nbt() {
        let mut w = BytesMut::new();
        sample().write_network(b"", &mut w);
        let bytes = w.freeze();
        let mut r = Reader::new(bytes.clone());
        assert_eq!(Nbt::decode(&mut r).unwrap().0, bytes);
        assert_eq!(r.remaining(), 0);
    }

    #[test]
    fn network_round_trips() {
        let mut w = BytesMut::new();
        sample().write_network(b"root", &mut w);
        let (name, tag) = Tag::read_network(&mut Reader::new(w.freeze())).unwrap();
        assert_eq!(&name[..], b"root");
        assert_eq!(tag, sample());
    }

    #[test]
    fn stops_exactly_at_the_end_of_the_value() {
        // {"a": byte 7, "s": "hi"} followed by two unrelated bytes.
        let bytes: &[u8] = &[10, 0, 1, 1, b'a', 7, 8, 1, b's', 2, b'h', b'i', 0, 0xAA, 0xBB];
        let (nbt, rest) = decode(bytes).unwrap();
        assert_eq!(rest, 2);
        assert_eq!(nbt.0.len(), bytes.len() - 2);
    }

    #[test]
    fn empty_compound_round_trips() {
        let (nbt, rest) = decode(&[10, 0, 0]).unwrap();
        assert_eq!((nbt, rest), (Nbt::EMPTY, 0));
    }

    #[test]
    fn truncated_value_is_an_error() {
        assert_eq!(decode(&[10, 0, 1, 1, b'a']), Err(Error::UnexpectedEof));
    }

    #[test]
    fn deep_nesting_is_rejected_without_overflowing_the_stack() {
        let mut bytes = vec![10, 0];
        for _ in 0..100_000 {
            bytes.extend_from_slice(&[10, 0]);
        }
        let mut r = Reader::new(Bytes::from(bytes));
        assert_eq!(Nbt::decode(&mut r), Err(Error::InvalidNbt("nesting too deep")));
    }

    #[test]
    fn hostile_list_count_is_rejected() {
        // List of compounds claiming i32::MAX elements.
        let bytes: &[u8] = &[9, 0, 10, 0xfe, 0xff, 0xff, 0xff, 0x0f];
        assert_eq!(decode(bytes), Err(Error::InvalidNbt("list longer than packet")));
    }
}
