//! What players see of each other: the player list, adding and moving players, what they hold
//! and wear, and their arm swings. Written by hand from Helix's protocol for 1.26.60.

use bytes::{BufMut, Bytes, BytesMut};

use crate::codec::{Reader, Wire, WriteExt};
use crate::error::Result;
use crate::generated::SerializedAbilitiesData;
use crate::inventory::NetItem;
use crate::manual::{ActorValue, write_spawn_data};
use crate::packet::Packet;

macro_rules! encode_only {
    () => {
        fn decode(_: &mut Reader) -> Result<Self> {
            Err(crate::error::Error::EncodeOnly(Self::NAME))
        }
    };
}

/// One player in the player list. `uuid` is already written as the protocol writes UUIDs, and
/// `skin` as the protocol writes skins.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ListedPlayer {
    pub uuid: [u8; 16],
    pub unique_id: i64,
    pub name: Bytes,
    pub xuid: Bytes,
    pub play_fab_id: Bytes,
    pub build_platform: i32,
    pub skin: Bytes,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PlayerListPacket {
    Add(Vec<ListedPlayer>),
    Remove(Vec<[u8; 16]>),
}

impl Wire for PlayerListPacket {
    encode_only!();

    fn encode(&self, w: &mut BytesMut) {
        const ADD: u8 = 0;
        const REMOVE: u8 = 1;
        match self {
            Self::Add(players) => {
                w.write_var_u32(players.len() as u32);
                for player in players {
                    w.write_var_u32(1); // the add variant
                    w.put_u8(ADD);
                    w.put_slice(&player.uuid);
                    w.write_var_i64(player.unique_id);
                    w.write_string(&player.name);
                    w.write_string(&player.xuid);
                    w.write_string(&player.play_fab_id);
                    w.write_string(b""); // platform chat id
                    w.write_i32_le(player.build_platform);
                    w.put_slice(&player.skin);
                    w.write_bool(false); // teacher
                    w.write_bool(false); // host
                    w.write_bool(false); // sub client
                    w.put_slice(&[0, 0, 0, 0xff]); // player colour
                }
            }
            Self::Remove(uuids) => {
                w.write_var_u32(uuids.len() as u32);
                for uuid in uuids {
                    w.write_var_u32(0); // the remove variant
                    w.put_u8(REMOVE);
                    w.put_slice(uuid);
                }
            }
        }
    }
}

impl Packet for PlayerListPacket {
    const ID: u32 = 63;
    const NAME: &'static str = "PlayerListPacket";
}

#[derive(Debug, Clone, PartialEq)]
pub struct AddPlayerPacket {
    pub uuid: [u8; 16],
    pub name: Bytes,
    pub runtime_id: u64,
    pub position: [f32; 3],
    pub pitch: f32,
    pub yaw: f32,
    pub held: NetItem,
    pub game_type: i32,
    pub data: Vec<(u32, ActorValue)>,
    pub abilities: SerializedAbilitiesData,
    pub seat: Option<crate::inventory::PassengerOfBlock>,
    pub device_id: Bytes,
    pub build_platform: i32,
}

impl Wire for AddPlayerPacket {
    encode_only!();

    fn encode(&self, w: &mut BytesMut) {
        w.put_slice(&self.uuid);
        w.write_string(&self.name);
        w.write_var_u64(self.runtime_id);
        w.write_string(b""); // platform chat id
        self.position.iter().for_each(|&v| w.write_f32(v));
        [0.0; 3].iter().for_each(|&v| w.write_f32(v)); // velocity
        w.write_f32(self.pitch);
        w.write_f32(self.yaw);
        w.write_f32(self.yaw); // head yaw
        self.held.encode(w);
        w.write_var_i32(self.game_type);
        write_spawn_data(w, &self.data);
        w.write_var_u32(0); // integer properties
        w.write_var_u32(0); // float properties
        self.abilities.encode(w);
        w.write_var_u32(0); // links
        crate::inventory::PassengerOfBlock::write(self.seat.as_ref(), w);
        w.write_string(&self.device_id);
        w.write_i32_le(self.build_platform);
    }
}

impl Packet for AddPlayerPacket {
    const ID: u32 = 12;
    const NAME: &'static str = "AddPlayerPacket";
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MovePlayerPacket {
    pub runtime_id: u64,
    pub position: [f32; 3],
    pub pitch: f32,
    pub yaw: f32,
    pub on_ground: bool,
    pub tick: u64,
    /// Moved by the server rather than walking, with BDS's teleport cause and the actor type
    /// that caused it.
    pub teleport: Option<[i32; 2]>,
}

impl MovePlayerPacket {
    /// `/tp` and a script's `teleport`, as BDS sent them to a probe client: the command cause,
    /// from actor type 1.
    pub const BY_COMMAND: [i32; 2] = [3, 1];
    /// An ender pearl: the projectile cause, from a thrown pearl (`0x400057`).
    pub const BY_PEARL: [i32; 2] = [1, 0x40_0057];
    /// Chorus fruit's teleport: the chorus fruit cause, from actor type 1, as BDS sent it to a
    /// probe client that ate one.
    pub const BY_CHORUS: [i32; 2] = [2, 1];
    /// Anything else the server moves the player for.
    pub const UNKNOWN: [i32; 2] = [0, 0];
}

impl Wire for MovePlayerPacket {
    encode_only!();

    fn encode(&self, w: &mut BytesMut) {
        w.write_var_u64(self.runtime_id);
        self.position.iter().for_each(|&v| w.write_f32(v));
        w.write_f32(self.pitch);
        w.write_f32(self.yaw);
        w.write_f32(self.yaw); // head yaw
        w.put_u8(if self.teleport.is_some() { 2 } else { 0 });
        w.write_bool(self.on_ground);
        w.write_var_u64(0); // ridden entity
        w.write_bool(self.teleport.is_some());
        if let Some([cause, source]) = self.teleport {
            w.write_i32_le(cause);
            w.write_i32_le(source);
        }
        w.write_var_u64(self.tick);
    }
}

impl Packet for MovePlayerPacket {
    const ID: u32 = 19;
    const NAME: &'static str = "MovePlayerPacket";
}

#[derive(Debug, Clone, PartialEq)]
pub struct MobEquipmentPacket {
    pub runtime_id: u64,
    pub item: NetItem,
    pub slot: u8,
    pub window: u8,
}

impl Wire for MobEquipmentPacket {
    encode_only!();

    fn encode(&self, w: &mut BytesMut) {
        w.write_var_u64(self.runtime_id);
        self.item.encode(w);
        w.put_u8(self.slot);
        w.put_u8(self.slot);
        w.put_u8(self.window);
    }
}

impl Packet for MobEquipmentPacket {
    const ID: u32 = 31;
    const NAME: &'static str = "MobEquipmentPacket";
}

#[derive(Debug, Clone, PartialEq)]
pub struct MobArmorEquipmentPacket {
    pub runtime_id: u64,
    /// Helmet, chestplate, leggings, boots and body.
    pub armour: [NetItem; 5],
}

impl Wire for MobArmorEquipmentPacket {
    encode_only!();

    fn encode(&self, w: &mut BytesMut) {
        w.write_var_u64(self.runtime_id);
        self.armour.iter().for_each(|item| item.encode(w));
    }
}

impl Packet for MobArmorEquipmentPacket {
    const ID: u32 = 32;
    const NAME: &'static str = "MobArmorEquipmentPacket";
}

/// An arm swing or other animation, which the client sends of itself and others are shown.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct AnimatePacket {
    pub action: u8,
    pub runtime_id: u64,
    pub data: f32,
    /// What a swing comes of ("interact", "attack", ...), sent only when named.
    pub source: Option<&'static str>,
    /// The swing is the offhand's: BDS's HandSlot, 1 for the offhand.
    pub offhand: bool,
}

impl AnimatePacket {
    pub const SWING_ARM: u8 = 1;
}

impl Wire for AnimatePacket {
    fn decode(r: &mut Reader) -> Result<Self> {
        let (action, runtime_id, data) = (r.read_u8()?, r.read_var_u64()?, r.read_f32()?);
        // The source's name is read by `swing_source`; the hand follows it.
        if r.read_bool().unwrap_or(false) {
            r.read_string()?;
        }
        let offhand = r.read_u8().is_ok_and(|hand| hand == 1);
        Ok(Self { action, runtime_id, data, source: None, offhand })
    }

    fn encode(&self, w: &mut BytesMut) {
        w.put_u8(self.action);
        w.write_var_u64(self.runtime_id);
        w.write_f32(self.data);
        w.write_bool(self.source.is_some());
        if let Some(source) = self.source {
            w.write_string(source.as_bytes());
        }
        w.put_u8(u8::from(self.offhand));
    }
}

impl Packet for AnimatePacket {
    const ID: u32 = 44;
    const NAME: &'static str = "AnimatePacket";
}

/// The swing source a client's Animate names after its action, entity and data ("attack",
/// "mine", ...), if it names one.
pub fn swing_source(body: &Bytes) -> Option<String> {
    let mut r = Reader::new(body.clone());
    r.read_u8().ok()?;
    r.read_var_u64().ok()?;
    r.read_f32().ok()?;
    if !r.read_bool().ok()? {
        return None;
    }
    String::from_utf8(r.read_string().ok()?.to_vec()).ok()
}

/// A player's new skin: sent by the client when it changes its own, and by the server to show it
/// to others. `skin` is held as the protocol writes skins, as in the player list.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PlayerSkinPacket {
    pub uuid: [u8; 16],
    pub skin: Bytes,
    pub new_name: Bytes,
    pub old_name: Bytes,
}

impl Wire for PlayerSkinPacket {
    fn decode(r: &mut Reader) -> Result<Self> {
        let uuid = r.read_bytes(16)?[..].try_into().expect("16 bytes were read");
        let rest = r.peek();
        let before = r.remaining();
        skip_skin(r)?;
        let skin = rest.slice(..before - r.remaining());
        Ok(Self { uuid, skin, new_name: r.read_string()?, old_name: r.read_string()? })
    }

    fn encode(&self, w: &mut BytesMut) {
        w.put_slice(&self.uuid);
        w.put_slice(&self.skin);
        w.write_string(&self.new_name);
        w.write_string(&self.old_name);
    }
}

impl Packet for PlayerSkinPacket {
    const ID: u32 = 93;
    const NAME: &'static str = "PlayerSkinPacket";
}

/// Reads past a skin, in Helix's `protocol.Skin` order. Every list's count is checked against
/// the bytes left, as each entry takes at least one.
pub fn skip_skin(r: &mut Reader) -> Result<()> {
    fn count(r: &mut Reader) -> Result<usize> {
        let count = r.read_var_u32()? as usize;
        let remaining = r.remaining();
        if count > remaining {
            return Err(crate::error::Error::ListTooLong { count, remaining });
        }
        Ok(count)
    }
    r.read_string()?; // id
    r.read_string()?; // resource patch
    r.read_bytes(8)?; // width and height
    r.read_string()?; // image
    for _ in 0..count(r)? {
        r.read_bytes(8)?;
        r.read_string()?;
        r.read_var_u32()?; // type
        r.read_f32()?; // frames
        r.read_var_u32()?; // expression
    }
    r.read_bytes(8)?; // cape width and height
    r.read_string()?; // cape image
    // Geometry, its engine version, animation data, cape id and full id.
    for _ in 0..5 {
        r.read_string()?;
    }
    r.read_bytes(5)?; // arm size and colour
    for _ in 0..count(r)? {
        r.read_string()?; // piece id
        r.read_bytes(4 + 16 + 1)?; // type, pack id, default
        r.read_string()?; // product id
    }
    for _ in 0..count(r)? {
        r.read_string()?;
        r.read_bytes(16)?;
    }
    r.read_bytes(5)?; // premium, persona, cape on classic, primary user, override
    r.read_string()?; // trusted
    r.read_string()?; // profile hash
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A skin with one of everything, in the order Helix writes it.
    fn skin() -> Bytes {
        let mut w = BytesMut::new();
        w.write_string(b"id");
        w.write_string(b"{}");
        w.write_u32_le(1);
        w.write_u32_le(1);
        w.write_string(&[1, 2, 3, 4]);
        w.write_var_u32(1);
        w.write_u32_le(1);
        w.write_u32_le(1);
        w.write_string(&[5, 6, 7, 8]);
        w.write_var_u32(1);
        w.write_f32(1.0);
        w.write_var_u32(0);
        w.write_u32_le(0);
        w.write_u32_le(0);
        w.write_string(b"");
        for text in [&b"geometry"[..], b"1.0.0", b"", b"cape", b"full"] {
            w.write_string(text);
        }
        w.put_slice(&[1, 0, 0, 0, 0xff]);
        w.write_var_u32(1);
        w.write_string(b"piece");
        w.write_u32_le(2);
        w.put_slice(&[0; 17]);
        w.write_string(b"product");
        w.write_var_u32(1);
        w.write_string(b"hair");
        w.put_slice(&[0; 16]);
        w.put_slice(&[0, 0, 0, 1, 1]);
        w.write_string(b"true");
        w.write_string(b"");
        w.freeze()
    }

    #[test]
    fn a_skin_packet_reads_back_as_written() {
        let packet = PlayerSkinPacket {
            uuid: [7; 16],
            skin: skin(),
            new_name: Bytes::from_static(b"new"),
            old_name: Bytes::new(),
        };
        let mut w = BytesMut::new();
        packet.encode(&mut w);
        let read = PlayerSkinPacket::decode(&mut Reader::new(w.freeze())).unwrap();
        assert_eq!(read, packet);
    }

    #[test]
    fn a_skin_that_claims_more_than_it_holds_is_refused() {
        let mut w = BytesMut::new();
        w.put_slice(&[0; 16]);
        w.write_string(b"id");
        w.write_var_u32(u32::MAX);
        let read = PlayerSkinPacket::decode(&mut Reader::new(w.freeze()));
        assert_eq!(read, Err(crate::error::Error::UnexpectedEof));
    }
}
