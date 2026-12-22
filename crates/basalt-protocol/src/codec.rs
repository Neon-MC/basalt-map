//! Primitive wire encoding. Reads are zero-copy: strings and NBT are slices of the
//! received batch. Strings stay as `Bytes` because the protocol also uses them for
//! binary payloads such as sub-chunks.

use bytes::{Buf, BufMut, Bytes, BytesMut};

use crate::error::{Error, Result};

pub trait Wire: Sized {
    fn decode(r: &mut Reader) -> Result<Self>;
    fn encode(&self, w: &mut BytesMut);
}

pub struct Reader {
    buf: Bytes,
}

macro_rules! read_fixed {
    ($($name:ident: $ty:ty = $get:ident;)*) => {$(
        #[inline]
        pub fn $name(&mut self) -> Result<$ty> {
            if self.buf.remaining() < size_of::<$ty>() {
                return Err(Error::UnexpectedEof);
            }
            Ok(self.buf.$get())
        }
    )*};
}

impl Reader {
    #[inline]
    pub fn new(buf: Bytes) -> Self {
        Self { buf }
    }

    #[inline]
    pub fn remaining(&self) -> usize {
        self.buf.remaining()
    }

    read_fixed! {
        read_u8: u8 = get_u8;
        read_i8: i8 = get_i8;
        read_u16_le: u16 = get_u16_le;
        read_i16_le: i16 = get_i16_le;
        read_u32_le: u32 = get_u32_le;
        read_i32_le: i32 = get_i32_le;
        read_u64_le: u64 = get_u64_le;
        read_i64_le: i64 = get_i64_le;
        read_u16_be: u16 = get_u16;
        read_i16_be: i16 = get_i16;
        read_u32_be: u32 = get_u32;
        read_i32_be: i32 = get_i32;
        read_u64_be: u64 = get_u64;
        read_i64_be: i64 = get_i64;
        read_f32: f32 = get_f32_le;
        read_f64: f64 = get_f64_le;
    }

    #[inline]
    pub fn read_bool(&mut self) -> Result<bool> {
        Ok(self.read_u8()? != 0)
    }

    #[inline]
    fn read_varint(&mut self, max_bytes: u32) -> Result<u64> {
        let mut value = 0u64;
        for i in 0..max_bytes {
            let byte = self.read_u8()?;
            value |= u64::from(byte & 0x7f) << (i * 7);
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err(Error::VarIntTooLong)
    }

    #[inline]
    pub fn read_var_u32(&mut self) -> Result<u32> {
        Ok(self.read_varint(5)? as u32)
    }

    #[inline]
    pub fn read_var_u64(&mut self) -> Result<u64> {
        self.read_varint(10)
    }

    #[inline]
    pub fn read_var_i32(&mut self) -> Result<i32> {
        let v = self.read_var_u32()?;
        Ok((v >> 1) as i32 ^ -((v & 1) as i32))
    }

    #[inline]
    pub fn read_var_i64(&mut self) -> Result<i64> {
        let v = self.read_var_u64()?;
        Ok((v >> 1) as i64 ^ -((v & 1) as i64))
    }

    #[inline]
    pub fn read_bytes(&mut self, len: usize) -> Result<Bytes> {
        if self.buf.remaining() < len {
            return Err(Error::UnexpectedEof);
        }
        Ok(self.buf.split_to(len))
    }

    #[inline]
    pub fn read_string(&mut self) -> Result<Bytes> {
        let len = self.read_var_u32()? as usize;
        self.read_bytes(len)
    }

    /// Consumes everything left, for callers that delimit the payload themselves.
    #[inline]
    pub fn take_rest(&mut self) -> Bytes {
        std::mem::take(&mut self.buf)
    }

    /// Reads `count` items. The count comes from the peer, so it is checked against the
    /// bytes actually present, and what is reserved up front is no more than those bytes: an
    /// item can be many times the size of its bytes on the wire, so the rest grows only as
    /// items are really read.
    #[inline]
    pub fn read_vec<T>(
        &mut self,
        count: usize,
        mut item: impl FnMut(&mut Self) -> Result<T>,
    ) -> Result<Vec<T>> {
        let remaining = self.remaining();
        if count > remaining {
            return Err(Error::ListTooLong { count, remaining });
        }
        let mut out = Vec::with_capacity(count.min(remaining / size_of::<T>().max(1)));
        for _ in 0..count {
            out.push(item(self)?);
        }
        Ok(out)
    }

    /// A view of the unread bytes that does not advance this reader.
    #[inline]
    pub(crate) fn peek(&self) -> Bytes {
        self.buf.clone()
    }
}

pub trait WriteExt {
    fn write_u8(&mut self, v: u8);
    fn write_i8(&mut self, v: i8);
    fn write_u16_le(&mut self, v: u16);
    fn write_i16_le(&mut self, v: i16);
    fn write_u32_le(&mut self, v: u32);
    fn write_i32_le(&mut self, v: i32);
    fn write_u64_le(&mut self, v: u64);
    fn write_i64_le(&mut self, v: i64);
    fn write_u16_be(&mut self, v: u16);
    fn write_i16_be(&mut self, v: i16);
    fn write_u32_be(&mut self, v: u32);
    fn write_i32_be(&mut self, v: i32);
    fn write_u64_be(&mut self, v: u64);
    fn write_i64_be(&mut self, v: i64);
    fn write_f32(&mut self, v: f32);
    fn write_f64(&mut self, v: f64);
    fn write_bool(&mut self, v: bool);
    fn write_var_u32(&mut self, v: u32);
    fn write_var_u64(&mut self, v: u64);
    fn write_var_i32(&mut self, v: i32);
    fn write_var_i64(&mut self, v: i64);
    fn write_string(&mut self, v: &[u8]);
}

macro_rules! write_fixed {
    ($($name:ident: $ty:ty = $put:ident;)*) => {$(
        #[inline]
        fn $name(&mut self, v: $ty) {
            self.$put(v);
        }
    )*};
}

impl WriteExt for BytesMut {
    write_fixed! {
        write_u8: u8 = put_u8;
        write_i8: i8 = put_i8;
        write_u16_le: u16 = put_u16_le;
        write_i16_le: i16 = put_i16_le;
        write_u32_le: u32 = put_u32_le;
        write_i32_le: i32 = put_i32_le;
        write_u64_le: u64 = put_u64_le;
        write_i64_le: i64 = put_i64_le;
        write_u16_be: u16 = put_u16;
        write_i16_be: i16 = put_i16;
        write_u32_be: u32 = put_u32;
        write_i32_be: i32 = put_i32;
        write_u64_be: u64 = put_u64;
        write_i64_be: i64 = put_i64;
        write_f32: f32 = put_f32_le;
        write_f64: f64 = put_f64_le;
    }

    #[inline]
    fn write_bool(&mut self, v: bool) {
        self.put_u8(u8::from(v));
    }

    #[inline]
    fn write_var_u32(&mut self, v: u32) {
        self.write_var_u64(u64::from(v));
    }

    #[inline]
    fn write_var_u64(&mut self, mut v: u64) {
        while v >= 0x80 {
            self.put_u8((v as u8) | 0x80);
            v >>= 7;
        }
        self.put_u8(v as u8);
    }

    #[inline]
    fn write_var_i32(&mut self, v: i32) {
        self.write_var_u32(((v << 1) ^ (v >> 31)) as u32);
    }

    #[inline]
    fn write_var_i64(&mut self, v: i64) {
        self.write_var_u64(((v << 1) ^ (v >> 63)) as u64);
    }

    #[inline]
    fn write_string(&mut self, v: &[u8]) {
        self.write_var_u32(v.len() as u32);
        self.extend_from_slice(v);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn written(f: impl FnOnce(&mut BytesMut)) -> Reader {
        let mut w = BytesMut::new();
        f(&mut w);
        Reader::new(w.freeze())
    }

    /// A peer's count reserves no more than the bytes it sent: a million 64 KiB items asked for
    /// with a megabyte of input once tried to reserve 64 GiB, which aborts the process.
    #[test]
    fn a_list_count_reserves_no_more_than_the_input() {
        let mut reader = Reader::new(Bytes::from(vec![0; 1 << 20]));
        let failed = reader.read_vec(1 << 20, |_| Err::<[u8; 1 << 16], _>(Error::UnexpectedEof));
        assert_eq!(failed, Err(Error::UnexpectedEof));

        let mut reader = Reader::new(Bytes::from(vec![0; 64]));
        let read = reader.read_vec(64, |r| r.read_u8().map(|_| [0u8; 1024])).unwrap();
        assert_eq!(read.len(), 64);
    }

    #[test]
    fn varint_boundaries_round_trip() {
        for v in [0, 1, 127, 128, 16_383, 16_384, u32::MAX] {
            assert_eq!(written(|w| w.write_var_u32(v)).read_var_u32(), Ok(v));
        }
        for v in [0, 1, u64::from(u32::MAX) + 1, u64::MAX] {
            assert_eq!(written(|w| w.write_var_u64(v)).read_var_u64(), Ok(v));
        }
        for v in [0, 1, -1, i32::MAX, i32::MIN] {
            assert_eq!(written(|w| w.write_var_i32(v)).read_var_i32(), Ok(v));
        }
        for v in [0, 1, -1, i64::MAX, i64::MIN] {
            assert_eq!(written(|w| w.write_var_i64(v)).read_var_i64(), Ok(v));
        }
    }

    #[test]
    fn known_varint_bytes() {
        let mut w = BytesMut::new();
        w.write_var_u32(300);
        assert_eq!(&w[..], [0xac, 0x02]);
        w.clear();
        w.write_var_i32(-1);
        assert_eq!(&w[..], [0x01]);
    }

    #[test]
    fn overlong_varint_is_rejected() {
        let mut r = Reader::new(Bytes::from_static(&[0x80; 11]));
        assert_eq!(r.read_var_u32(), Err(Error::VarIntTooLong));
    }

    #[test]
    fn hostile_list_count_does_not_allocate() {
        let mut r = Reader::new(Bytes::from_static(&[1, 2]));
        let result = r.read_vec(usize::MAX, Reader::read_u8);
        assert!(matches!(result, Err(Error::ListTooLong { .. })));
    }

    #[test]
    fn hostile_string_length_fails_cleanly() {
        let mut r = written(|w| w.write_var_u32(u32::MAX));
        assert_eq!(r.read_string(), Err(Error::UnexpectedEof));
    }
}
