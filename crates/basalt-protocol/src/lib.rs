//! Bedrock Edition packets and batch framing.
//!
//! This crate does no IO and knows nothing about the transport. Packet types live in
//! [`generated`], produced from Mojang's schemas by `tools/gen_protocol.py`.
//! [`generated::UNRESOLVED_PACKETS`] lists packets that still need hand-written codecs.

pub mod batch;
pub mod camera;
pub mod chat;
pub mod codec;
pub mod display;
pub mod error;
pub mod forms;
pub mod generated;
pub mod inventory;
pub mod lang;
pub mod manual;
pub mod mobs;
pub mod nbt;
pub mod packet;
pub mod players;
pub mod recipes;
pub mod scoreboard;
pub mod world;

#[cfg(test)]
mod bench;
#[cfg(test)]
mod fuzz;

pub use batch::{BatchBuilder, BatchCodec};
pub use codec::{Reader, Wire, WriteExt};
pub use error::{Error, Result};
pub use generated::{PROTOCOL_VERSION, packet_name};
pub use nbt::{Nbt, Tag};
pub use packet::{Packet, PacketHeader, RawPacket};
