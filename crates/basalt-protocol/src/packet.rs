use bytes::{Bytes, BytesMut};

use crate::codec::{Reader, Wire, WriteExt};
use crate::error::{Error, Result};

/// Implemented by each packet with a known wire format. Dispatch is by `ID`, so a packet
/// the server does not handle costs one integer comparison and is never decoded.
pub trait Packet: Wire {
    const ID: u32;
    const NAME: &'static str;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PacketHeader {
    pub id: u32,
    pub sender_sub_client: u8,
    pub target_sub_client: u8,
}

impl PacketHeader {
    #[inline]
    pub fn decode(r: &mut Reader) -> Result<Self> {
        let value = r.read_var_u32()?;
        Ok(Self {
            id: value & 0x3ff,
            sender_sub_client: ((value >> 10) & 3) as u8,
            target_sub_client: ((value >> 12) & 3) as u8,
        })
    }

    #[inline]
    pub fn encode(self, w: &mut BytesMut) {
        w.write_var_u32(
            self.id
                | u32::from(self.sender_sub_client & 3) << 10
                | u32::from(self.target_sub_client & 3) << 12,
        );
    }
}

/// A packet whose body has not been decoded yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawPacket {
    pub header: PacketHeader,
    pub body: Bytes,
}

impl RawPacket {
    /// Decodes the body as `P`, requiring it to consume every byte. A size mismatch means
    /// the codec disagrees with the peer, which should surface rather than be ignored.
    pub fn decode<P: Packet>(self) -> Result<P> {
        if self.header.id != P::ID {
            return Err(Error::WrongPacket { expected: P::ID, found: self.header.id });
        }
        let mut r = Reader::new(self.body);
        let packet = P::decode(&mut r)?;
        match r.remaining() {
            0 => Ok(packet),
            extra => Err(Error::TrailingBytes(extra)),
        }
    }
}
