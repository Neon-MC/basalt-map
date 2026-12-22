//! Reading the template files: Java Edition's gzipped big-endian NBT (`.nbt`) and Bedrock's
//! little-endian NBT (`.mcstructure`).

use std::io::Read;

use basalt_protocol::{Reader, Tag};
use bytes::Bytes;
use flate2::read::{GzDecoder, ZlibDecoder};

const MAX_DEPTH: u32 = 64;
/// The most a compressed structure may inflate to, so a small file can't grow without bound.
const MAX_INFLATED: u64 = 64 << 20;

fn inflate(reader: impl Read) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    reader.take(MAX_INFLATED + 1).read_to_end(&mut out).map_err(|e| e.to_string())?;
    if out.len() as u64 > MAX_INFLATED {
        return Err(format!("inflates past {MAX_INFLATED} bytes"));
    }
    Ok(out)
}

/// The root compound of a gzipped Java NBT file.
pub fn read_gzip_java(raw: &[u8]) -> Result<Tag, String> {
    let bytes = inflate(GzDecoder::new(raw))?;
    let mut java = Java { bytes: &bytes, at: 0 };
    let id = java.u8()?;
    if id != 10 {
        return Err("root is not a compound".into());
    }
    java.string()?;
    java.payload(id, 0)
}

/// The root compound of a little-endian NBT file.
pub fn read_little(raw: &[u8]) -> Result<Tag, String> {
    let mut reader = Reader::new(Bytes::copy_from_slice(raw));
    let (_, tag) = Tag::read_le(&mut reader).map_err(|e| e.to_string())?;
    Ok(tag)
}

/// The compound zlib-compressed little-endian NBT holds, as an `.mcstructure` with
/// `compression` 1 stores its structure since 1.26.60.
pub fn read_zlib_little(raw: &[u8]) -> Result<Tag, String> {
    read_little(&inflate(ZlibDecoder::new(raw))?)
}

struct Java<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Java<'_> {
    fn take(&mut self, n: usize) -> Result<&[u8], String> {
        let end = self.at.checked_add(n).filter(|&end| end <= self.bytes.len());
        let end = end.ok_or("truncated NBT")?;
        let out = &self.bytes[self.at..end];
        self.at = end;
        Ok(out)
    }

    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], String> {
        Ok(self.take(N)?.try_into().expect("took N bytes"))
    }

    fn i32(&mut self) -> Result<i32, String> {
        Ok(i32::from_be_bytes(self.array()?))
    }

    fn i64(&mut self) -> Result<i64, String> {
        Ok(i64::from_be_bytes(self.array()?))
    }

    fn length(&mut self) -> Result<usize, String> {
        usize::try_from(self.i32()?).map_err(|_| "negative NBT length".to_string())
    }

    fn string(&mut self) -> Result<Bytes, String> {
        let len = u16::from_be_bytes(self.array()?) as usize;
        Ok(Bytes::copy_from_slice(self.take(len)?))
    }

    fn payload(&mut self, id: u8, depth: u32) -> Result<Tag, String> {
        if depth > MAX_DEPTH {
            return Err("NBT nests too deep".into());
        }
        Ok(match id {
            1 => Tag::Byte(self.u8()? as i8),
            2 => Tag::Short(i16::from_be_bytes(self.array()?)),
            3 => Tag::Int(self.i32()?),
            4 => Tag::Long(self.i64()?),
            5 => Tag::Float(f32::from_be_bytes(self.array()?)),
            6 => Tag::Double(f64::from_be_bytes(self.array()?)),
            7 => {
                let len = self.length()?;
                Tag::ByteArray(Bytes::copy_from_slice(self.take(len)?))
            }
            8 => Tag::String(self.string()?),
            9 => {
                let element = self.u8()?;
                let len = self.length()?;
                let mut items = Vec::with_capacity(len.min(1 << 16));
                for _ in 0..len {
                    items.push(self.payload(element, depth + 1)?);
                }
                Tag::List(element, items)
            }
            10 => {
                let mut entries = Vec::new();
                loop {
                    let child = self.u8()?;
                    if child == 0 {
                        break Tag::Compound(entries);
                    }
                    let name = self.string()?;
                    entries.push((name, self.payload(child, depth + 1)?));
                }
            }
            11 => {
                let len = self.length()?;
                Tag::IntArray((0..len).map(|_| self.i32()).collect::<Result<_, _>>()?)
            }
            12 => {
                let len = self.length()?;
                Tag::LongArray((0..len).map(|_| self.i64()).collect::<Result<_, _>>()?)
            }
            _ => return Err(format!("unknown NBT tag {id}")),
        })
    }
}

/// The text of a string tag.
pub fn text(tag: Option<&Tag>) -> Option<&str> {
    std::str::from_utf8(tag?.as_bytes()?).ok()
}

/// A list of `n` ints, as template sizes and positions are.
pub fn ints<const N: usize>(tag: Option<&Tag>) -> Option<[i32; N]> {
    let Some(Tag::List(_, items)) = tag else { return None };
    if items.len() != N {
        return None;
    }
    let mut out = [0; N];
    for (slot, item) in out.iter_mut().zip(items) {
        let Tag::Int(value) = item else { return None };
        *slot = *value;
    }
    Some(out)
}
