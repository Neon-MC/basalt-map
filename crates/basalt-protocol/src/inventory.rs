//! Items on the wire and the inventory packets, which depend on flags the schema doesn't give.

use bytes::{Bytes, BytesMut};

use crate::codec::{Reader, Wire, WriteExt};
use crate::error::{Error, Result};
use crate::generated::BlockPos;
use crate::manual::{ActorValue, actor_flag, write_actor_data, write_spawn_data};
use crate::packet::Packet;

macro_rules! encode_only {
    () => {
        fn decode(_: &mut Reader) -> Result<Self> {
            Err(Error::EncodeOnly(Self::NAME))
        }
    };
}

pub const MOB_EQUIPMENT: u32 = 31;
pub const INVENTORY_TRANSACTION: u32 = 30;
pub const ITEM_STACK_REQUEST: u32 = 147;

const NORMAL_TRANSACTION: u32 = 0;
/// The most slot changes one transaction may carry: BDS's check (0x7D486C0) fails one of 101,
/// "InventoryTransaction: action count exceeds maximum allowed size".
const MAX_TRANSACTION_ACTIONS: u32 = 100;
/// The most actions one stack request may carry, and the longest filter string: BDS's
/// validation of PlayerAuthInput's request (0x8408320) fails past 100 actions or 1000 bytes.
const MAX_REQUEST_ACTIONS: u32 = 100;
const MAX_FILTER_BYTES: usize = 1000;
const USE_ITEM_TRANSACTION: u32 = 2;
const CLICK_BLOCK: i32 = 0;
const CLICK_AIR: i32 = 1;
const RELEASE_ITEM_TRANSACTION: u32 = 4;
const USE_ITEM_ON_ENTITY_TRANSACTION: u32 = 3;
const ENTITY_ATTACK: i32 = 1;
const ENTITY_INTERACT: i32 = 0;
/// BDS's HandSlot for the offhand; the main hand is 0.
const HAND_OFFHAND: u8 = 1;

/// Which stack request actions the server handles, by their wire number.
mod action {
    pub const TAKE: u32 = 0;
    pub const PLACE: u32 = 1;
    pub const SWAP: u32 = 2;
    pub const DROP: u32 = 3;
    pub const DESTROY: u32 = 4;
    pub const CONSUME: u32 = 5;
    pub const CREATE: u32 = 6;
    pub const LAB_TABLE_COMBINE: u32 = 7;
    pub const BEACON_PAYMENT: u32 = 8;
    pub const MINE_BLOCK: u32 = 9;
    pub const CRAFT_RECIPE: u32 = 10;
    pub const CRAFT_RECIPE_AUTO: u32 = 11;
    pub const CRAFT_CREATIVE: u32 = 12;
    pub const CRAFT_RECIPE_OPTIONAL: u32 = 13;
    pub const CRAFT_GRINDSTONE: u32 = 14;
    pub const CRAFT_LOOM: u32 = 15;
    pub const CRAFT_DISC_PRESS: u32 = 16;
    /// What anvils and the like still send beside the actions that do the work.
    pub const CRAFT_NOT_IMPLEMENTED: u32 = 17;
    pub const CRAFT_RESULTS: u32 = 18;
}

/// An item as the client sees it. An `id` of zero is an empty slot.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NetItem {
    pub id: i16,
    pub count: u16,
    pub meta: u32,
    pub stack_id: i32,
    pub block_hash: i32,
    pub user_data: Bytes,
}

impl NetItem {
    pub fn encode(&self, w: &mut BytesMut) {
        w.write_i16_le(self.id);
        w.write_u16_le(self.count);
        w.write_var_u32(self.meta);
        w.write_bool(self.stack_id != 0);
        if self.stack_id != 0 {
            w.write_var_i32(self.stack_id);
        }
        w.write_var_u32(self.block_hash as u32);
        w.write_string(&self.user_data);
    }

    pub fn decode(r: &mut Reader) -> Result<Self> {
        let id = i16::from_le_bytes(pair(r)?);
        let count = u16::from_le_bytes(pair(r)?);
        let meta = r.read_var_u32()?;
        let stack_id = if r.read_bool()? { r.read_var_i32()? } else { 0 };
        let block_hash = r.read_var_u32()? as i32;
        Ok(Self { id, count, meta, stack_id, block_hash, user_data: r.read_string()? })
    }
}

fn pair(r: &mut Reader) -> Result<[u8; 2]> {
    let bytes = r.read_bytes(2)?;
    Ok([bytes[0], bytes[1]])
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct InventoryContentPacket {
    pub window: u32,
    pub items: Vec<NetItem>,
    /// The container the items are, and a storage item's dynamic id: 0 and none for a window.
    pub container: u8,
    pub dynamic: Option<u32>,
    /// The storage item the items are in.
    pub storage_item: NetItem,
}

/// The dynamic container, a storage item's slots.
const DYNAMIC_CONTAINER: u8 = 63;

impl Wire for InventoryContentPacket {
    encode_only!();

    fn encode(&self, w: &mut BytesMut) {
        w.write_var_u32(self.window);
        w.write_var_u32(self.items.len() as u32);
        self.items.iter().for_each(|item| item.encode(w));
        w.write_u8(self.container);
        w.write_bool(self.dynamic.is_some());
        if let Some(id) = self.dynamic {
            w.write_u32_le(id);
        }
        self.storage_item.encode(w);
    }
}

impl Packet for InventoryContentPacket {
    const ID: u32 = 49;
    const NAME: &'static str = "InventoryContentPacket";
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct InventorySlotPacket {
    pub window: u32,
    pub slot: u32,
    pub item: NetItem,
    /// A storage item's slot: its dynamic id and the storage item.
    pub storage: Option<(u32, NetItem)>,
}

impl Wire for InventorySlotPacket {
    encode_only!();

    fn encode(&self, w: &mut BytesMut) {
        w.write_var_u32(self.window);
        w.write_var_u32(self.slot);
        w.write_bool(self.storage.is_some()); // container name
        if let Some((id, _)) = &self.storage {
            w.write_u8(DYNAMIC_CONTAINER);
            w.write_bool(true);
            w.write_u32_le(*id);
        }
        w.write_bool(self.storage.is_some()); // storage item
        if let Some((_, holder)) = &self.storage {
            holder.encode(w);
        }
        self.item.encode(w);
    }
}

impl Packet for InventorySlotPacket {
    const ID: u32 = 50;
    const NAME: &'static str = "InventorySlotPacket";
}

/// Where an InventoryTransaction action's item was: a window's slot, or the creative supply a
/// command's items come out of.
pub const SOURCE_CONTAINER: u32 = 0;
pub const SOURCE_WORLD: u32 = 2;
pub const SOURCE_CREATIVE: u32 = 3;

/// One slot an InventoryTransaction changed, with the item before and after.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TransactionAction {
    pub source: u32,
    pub window: Option<u8>,
    /// The flags of a source that has them, the world's.
    pub flags: Option<u32>,
    pub slot: u32,
    pub old: NetItem,
    pub new: NetItem,
}

/// A normal InventoryTransaction from the server, as BDS tells a player what `/give` put in
/// their slots.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GivenTransactionPacket {
    pub actions: Vec<TransactionAction>,
}

impl Wire for GivenTransactionPacket {
    encode_only!();

    fn encode(&self, w: &mut BytesMut) {
        w.write_var_i32(0); // legacy request id
        w.write_bool(false); // legacy slots
        w.write_var_u32(NORMAL_TRANSACTION);
        w.write_var_u32(self.actions.len() as u32);
        for action in &self.actions {
            w.write_var_u32(action.source);
            w.write_bool(action.window.is_some());
            if let Some(window) = action.window {
                w.write_u8(window);
            }
            w.write_bool(action.flags.is_some());
            if let Some(flags) = action.flags {
                w.write_var_u32(flags);
            }
            w.write_var_u32(action.slot);
            action.old.encode(w);
            action.new.encode(w);
        }
    }
}

impl Packet for GivenTransactionPacket {
    const ID: u32 = INVENTORY_TRANSACTION;
    const NAME: &'static str = "InventoryTransactionPacket";
}

/// A ReleaseItem InventoryTransaction from the server: BDS's echo of a held item's use
/// finished, its consume (action 1), with the slots it changed, the item as it was and where the
/// player's head was.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ReleasedTransactionPacket {
    pub actions: Vec<TransactionAction>,
    pub hotbar_slot: i32,
    pub held: NetItem,
    pub head: [f32; 3],
}

impl Wire for ReleasedTransactionPacket {
    encode_only!();

    fn encode(&self, w: &mut BytesMut) {
        const CONSUME: i32 = 1;
        w.write_var_i32(0); // legacy request id
        w.write_bool(false); // legacy slots
        w.write_var_u32(RELEASE_ITEM_TRANSACTION);
        w.write_var_u32(self.actions.len() as u32);
        for action in &self.actions {
            w.write_var_u32(action.source);
            w.write_bool(action.window.is_some());
            if let Some(window) = action.window {
                w.write_u8(window);
            }
            w.write_bool(action.flags.is_some());
            if let Some(flags) = action.flags {
                w.write_var_u32(flags);
            }
            w.write_var_u32(action.slot);
            action.old.encode(w);
            action.new.encode(w);
        }
        w.write_var_i32(CONSUME);
        w.write_var_i32(self.hotbar_slot);
        self.held.encode(w);
        self.head.iter().for_each(|&v| w.write_f32(v));
        w.write_u8(0); // the main hand
    }
}

impl Packet for ReleasedTransactionPacket {
    const ID: u32 = INVENTORY_TRANSACTION;
    const NAME: &'static str = "InventoryTransactionPacket";
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SlotInfo {
    pub slot: u8,
    pub count: u8,
    pub stack_id: i32,
    pub custom_name: Bytes,
    /// The damage the client should show on the stack.
    pub damage: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StackResponse {
    pub accepted: bool,
    /// BDS's status for a refused request, 1 (error) when unset.
    pub status: u8,
    pub request: i32,
    /// Each container the request changed, with a storage item's dynamic id, and its slots.
    pub containers: Vec<(u8, Option<u32>, Vec<SlotInfo>)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ItemStackResponsePacket {
    pub responses: Vec<StackResponse>,
}

impl Wire for ItemStackResponsePacket {
    encode_only!();

    fn encode(&self, w: &mut BytesMut) {
        w.write_var_u32(self.responses.len() as u32);
        for response in &self.responses {
            w.write_u8(if response.accepted { 0 } else { response.status.max(1) });
            w.write_var_i32(response.request);
            w.write_bool(!response.containers.is_empty());
            if response.containers.is_empty() {
                continue;
            }
            w.write_var_u32(response.containers.len() as u32);
            for (container, dynamic, slots) in &response.containers {
                w.write_u8(*container);
                w.write_bool(dynamic.is_some());
                if let Some(id) = dynamic {
                    w.write_u32_le(*id);
                }
                w.write_var_u32(slots.len() as u32);
                for slot in slots {
                    w.write_u8(slot.slot);
                    w.write_u8(slot.slot); // hotbar slot
                    w.write_u8(slot.count);
                    w.write_bool(slot.stack_id > 0);
                    if slot.stack_id > 0 {
                        w.write_var_i32(slot.stack_id);
                    }
                    w.write_string(&slot.custom_name);
                    w.write_bool(false); // filtered name
                    w.write_var_i32(slot.damage);
                }
            }
        }
    }
}

impl Packet for ItemStackResponsePacket {
    const ID: u32 = 148;
    const NAME: &'static str = "ItemStackResponsePacket";
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ActorEventPacket {
    pub runtime_id: u64,
    pub event: u8,
    pub data: i32,
}

impl Wire for ActorEventPacket {
    /// The position an event fires at is optional, and left out of what's read.
    fn decode(r: &mut Reader) -> Result<Self> {
        let (runtime_id, event, data) = (r.read_var_u64()?, r.read_u8()?, r.read_var_i32()?);
        if r.remaining() > 0 && r.read_bool()? {
            r.read_bytes(12)?;
        }
        Ok(Self { runtime_id, event, data })
    }

    fn encode(&self, w: &mut BytesMut) {
        w.write_var_u64(self.runtime_id);
        w.write_u8(self.event);
        w.write_var_i32(self.data);
        w.write_bool(false); // fire at position
    }
}

impl Packet for ActorEventPacket {
    const ID: u32 = 27;
    const NAME: &'static str = "ActorEventPacket";
}

/// An actor event that fires at a position, as BDS sends a fall's hurt at the player's eyes.
#[derive(Debug, Clone, PartialEq)]
pub struct ActorEventAtPacket {
    pub runtime_id: u64,
    pub event: u8,
    pub data: i32,
    pub at: [f32; 3],
}

impl Wire for ActorEventAtPacket {
    encode_only!();

    fn encode(&self, w: &mut BytesMut) {
        w.write_var_u64(self.runtime_id);
        w.write_u8(self.event);
        w.write_var_i32(self.data);
        w.write_bool(true);
        self.at.iter().for_each(|v| w.write_f32(*v));
    }
}

impl Packet for ActorEventAtPacket {
    const ID: u32 = 27;
    const NAME: &'static str = "ActorEventPacket";
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct AddItemActorPacket {
    pub unique_id: i64,
    pub runtime_id: u64,
    pub item: NetItem,
    pub position: [f32; 3],
    pub velocity: [f32; 3],
    /// The width and height of its box.
    pub size: f32,
    /// The rest of its actor data, after its flags, scale and box.
    pub data: Vec<(u32, ActorValue)>,
}

impl Wire for AddItemActorPacket {
    encode_only!();

    fn encode(&self, w: &mut BytesMut) {
        w.write_var_i64(self.unique_id);
        w.write_var_u64(self.runtime_id);
        self.item.encode(w);
        self.position.iter().for_each(|&v| w.write_f32(v));
        self.velocity.iter().for_each(|&v| w.write_f32(v));
        let mut data = vec![
            (0, ActorValue::Long(actor_flag::HAS_GRAVITY | actor_flag::HAS_COLLISION)),
            (38, ActorValue::Float(1.0)),
            (53, ActorValue::Float(self.size)),
            (54, ActorValue::Float(self.size)),
        ];
        data.extend(self.data.iter().cloned());
        write_actor_data(w, &data);
        w.write_bool(false); // from fishing
    }
}

impl Packet for AddItemActorPacket {
    const ID: u32 = 15;
    const NAME: &'static str = "AddItemActorPacket";
}

/// An actor that isn't an item or a player, such as an experience orb.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AddActorPacket {
    pub unique_id: i64,
    pub runtime_id: u64,
    pub identifier: &'static str,
    pub position: [f32; 3],
    pub velocity: [f32; 3],
    /// Pitch and yaw, in degrees.
    pub rotation: [f32; 2],
    pub data: Vec<(u32, ActorValue)>,
    pub properties: crate::manual::ActorProperties,
    pub seat: Option<PassengerOfBlock>,
}

impl Wire for AddActorPacket {
    encode_only!();

    fn encode(&self, w: &mut BytesMut) {
        w.write_var_i64(self.unique_id);
        w.write_var_u64(self.runtime_id);
        w.write_string(self.identifier.as_bytes());
        self.position.iter().for_each(|&v| w.write_f32(v));
        self.velocity.iter().for_each(|&v| w.write_f32(v));
        let [pitch, yaw] = self.rotation;
        for value in [pitch, yaw, yaw, yaw] {
            w.write_f32(value); // pitch, yaw, head yaw, body yaw
        }
        w.write_var_u32(0); // attributes
        write_spawn_data(w, &self.data);
        self.properties.write(w);
        w.write_var_u32(0); // links
        PassengerOfBlock::write(self.seat.as_ref(), w);
    }
}

impl Packet for AddActorPacket {
    const ID: u32 = 13;
    const NAME: &'static str = "AddActorPacket";
}

/// The block an actor sits on as a script's `startPassengerOfBlock` put it, BDS 1.26.70's
/// `PassengerOfBlockArguments`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PassengerOfBlock {
    pub position: [i32; 3],
    /// Where on the block the actor sits, from the block's corner.
    pub offset: [f32; 3],
    /// The way the actor faces, and how far it may turn from it, in degrees.
    pub rotation: f32,
    pub rotation_limit: f32,
    /// A `PassengerOfBlockArguments::EmoteType`: standing 0, riding 1, laying 2.
    pub emote: u8,
    /// The block state as BDS names it here: the hash of its name, states and version.
    pub block_type: u64,
    /// The header uuid of the pack whose script seated the actor.
    pub pack: [u8; 16],
}

impl PassengerOfBlock {
    /// Writes an optional seat: whether there is one, then its fields.
    pub fn write(seat: Option<&Self>, w: &mut BytesMut) {
        w.write_bool(seat.is_some());
        let Some(seat) = seat else { return };
        seat.position.iter().for_each(|&v| w.write_var_i32(v));
        seat.offset.iter().for_each(|&v| w.write_f32(v));
        w.write_f32(seat.rotation);
        w.write_f32(seat.rotation_limit);
        w.write_u8(seat.emote);
        w.write_u64_le(seat.block_type);
        let half = |bytes: &[u8]| u64::from_be_bytes(bytes.try_into().expect("eight bytes"));
        w.write_u64_le(half(&seat.pack[..8]));
        w.write_u64_le(half(&seat.pack[8..]));
    }
}

/// Seats an actor on a block, or with no seat takes it off. Every viewer is told.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SetPassengerOfBlockPacket {
    pub passenger: i64,
    pub seat: Option<PassengerOfBlock>,
}

impl Wire for SetPassengerOfBlockPacket {
    encode_only!();

    fn encode(&self, w: &mut BytesMut) {
        w.write_var_i64(self.passenger);
        PassengerOfBlock::write(self.seat.as_ref(), w);
    }
}

impl Packet for SetPassengerOfBlockPacket {
    const ID: u32 = 357;
    const NAME: &'static str = "SetPassengerOfBlockPacket";
}

#[cfg(test)]
mod seat_tests {
    use super::*;

    // What BDS 1.26.70.3 sent the capture client for a script's
    // `player.startPassengerOfBlock({ x: -26, y: 94, z: 48 }, { x: 0, y: 0.5, z: 0 }, 0, 360,
    // "Standing")` on oak planks, and for the `stopPassengerOfBlock` after.
    #[test]
    fn a_seat_is_written_as_bds_writes_it() {
        let seat = PassengerOfBlock {
            position: [-26, 94, 48],
            offset: [0.0, 0.5, 0.0],
            rotation: 0.0,
            rotation_limit: 360.0,
            emote: 0,
            block_type: 0x7160_f4c1_d154_4085,
            pack: *b"\xc1\x7c\x8a\x0e\x7b\x3d\x4e\xbb\x9f\xb7\x62\xf1\x7a\x9e\x3d\x16",
        };
        let hex = |packet: SetPassengerOfBlockPacket| {
            let mut out = BytesMut::new();
            packet.encode(&mut out);
            out.iter().map(|byte| format!("{byte:02x}")).collect::<String>()
        };
        let passenger = -64_424_509_439;
        assert_eq!(
            hex(SetPassengerOfBlockPacket { passenger, seat: Some(seat) }),
            "fdffffffdf030133bc0160000000000000003f00000000000000000000b44300854054d1c1f46071bb4e3d7b0e8a7cc1163d9e7af162b79f"
        );
        assert_eq!(hex(SetPassengerOfBlockPacket { passenger, seat: None }), "fdffffffdf0300");
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DisconnectPacket {
    /// A `disconnect_fail_reason`; 0 is unknown.
    pub reason: i32,
    pub message: Bytes,
}

impl Wire for DisconnectPacket {
    encode_only!();

    fn encode(&self, w: &mut BytesMut) {
        w.write_var_i32(self.reason);
        w.write_bool(false); // hide the screen
        w.write_string(&self.message);
        w.write_string(&self.message); // filtered
    }
}

impl Packet for DisconnectPacket {
    const ID: u32 = 5;
    const NAME: &'static str = "DisconnectPacket";
}

/// What the client's transfer screen shows (TransferPlayerUIOptions), each part the client's
/// own unless given.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TransferScreen {
    pub title: Option<Bytes>,
    pub body: Option<Bytes>,
    pub title_visible: Option<bool>,
    pub body_visible: Option<bool>,
    pub cancel_text: Option<Bytes>,
    pub cancel_visible: Option<bool>,
    /// Seconds before the cancel button can be pressed.
    pub cancel_delay: Option<f32>,
}

impl TransferScreen {
    fn encode(&self, w: &mut BytesMut) {
        let text = |w: &mut BytesMut, text: &Option<Bytes>| {
            w.write_bool(text.is_some());
            if let Some(text) = text {
                w.write_string(text);
            }
        };
        let flag = |w: &mut BytesMut, flag: Option<bool>| {
            w.write_bool(flag.is_some());
            if let Some(flag) = flag {
                w.write_bool(flag);
            }
        };
        text(w, &self.title);
        text(w, &self.body);
        flag(w, self.title_visible);
        flag(w, self.body_visible);
        text(w, &self.cancel_text);
        flag(w, self.cancel_visible);
        w.write_bool(self.cancel_delay.is_some());
        if let Some(delay) = self.cancel_delay {
            w.write_f32(delay);
        }
    }
}

/// Sends the client to another server: it leaves for the main menu and connects there.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TransferPacket {
    /// A hostname or an IP address.
    pub address: Bytes,
    pub port: u16,
    pub reload_world: bool,
    pub screen: Option<TransferScreen>,
}

impl Wire for TransferPacket {
    encode_only!();

    fn encode(&self, w: &mut BytesMut) {
        w.write_string(&self.address);
        w.write_u16_le(self.port);
        w.write_bool(self.reload_world);
        w.write_bool(false); // no gathering to join
        w.write_bool(self.screen.is_some());
        if let Some(screen) = &self.screen {
            screen.encode(w);
        }
    }
}

impl Packet for TransferPacket {
    const ID: u32 = 85;
    const NAME: &'static str = "TransferPacket";
}

/// Opens a screen of items that is no block or entity's container, as 1.26.70 clients show it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct VirtualContainerOpenPacket {
    pub container_id: u8,
    /// Names the session in the close packets; never 0.
    pub session_id: u64,
    pub title: String,
    /// One to 54 slots.
    pub slots: Vec<NetItem>,
}

impl Wire for VirtualContainerOpenPacket {
    encode_only!();

    fn encode(&self, w: &mut BytesMut) {
        w.write_u8(self.container_id);
        w.write_var_u64(self.session_id);
        w.write_string(self.title.as_bytes());
        w.write_var_u32(self.slots.len() as u32);
        self.slots.iter().for_each(|item| item.encode(w));
    }
}

impl Packet for VirtualContainerOpenPacket {
    const ID: u32 = 366;
    const NAME: &'static str = "VirtualContainerOpenPacket";
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DeathInfoPacket {
    pub cause: String,
    /// The message's values: the player, then whoever killed them.
    pub messages: Vec<String>,
}

impl Wire for DeathInfoPacket {
    encode_only!();

    fn encode(&self, w: &mut BytesMut) {
        w.write_string(self.cause.as_bytes());
        w.write_var_u32(self.messages.len() as u32);
        for message in &self.messages {
            w.write_string(message.as_bytes());
        }
    }
}

impl Packet for DeathInfoPacket {
    const ID: u32 = 189;
    const NAME: &'static str = "DeathInfoPacket";
}

/// A slot a stack request names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SlotRef {
    pub container: u8,
    pub slot: u8,
    pub stack_id: i32,
    /// A storage item's dynamic container id, for the dynamic container.
    pub dynamic: Option<u32>,
}

impl SlotRef {
    fn read(r: &mut Reader) -> Result<Self> {
        let container = r.read_u8()?;
        let dynamic = if r.read_bool()? { Some(r.read_u32_le()?) } else { None };
        let slot = r.read_u8()?;
        let bytes = r.read_bytes(4)?;
        let stack_id = i32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        Ok(Self { container, slot, stack_id, dynamic })
    }
}

/// A banner pattern's id, such as `bo`; BDS's are at most three letters, so it's kept inline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PatternId {
    bytes: [u8; 8],
    len: u8,
}

impl PatternId {
    /// `None` for an id longer than any pattern's.
    pub fn new(id: &[u8]) -> Option<Self> {
        let mut bytes = [0; 8];
        bytes.get_mut(..id.len())?.copy_from_slice(id);
        Some(Self { bytes, len: id.len() as u8 })
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes[..usize::from(self.len)]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StackAction {
    Transfer {
        count: u8,
        source: SlotRef,
        destination: SlotRef,
    },
    Swap {
        source: SlotRef,
        destination: SlotRef,
    },
    Drop {
        count: u8,
        source: SlotRef,
        randomly: bool,
    },
    Destroy {
        count: u8,
        source: SlotRef,
    },
    /// The client's tool took damage from mining, and it says how much that came to.
    MineBlock {
        hotbar_slot: u8,
        predicted_damage: i32,
        stack_id: i32,
    },
    CraftCreative {
        creative_id: u32,
    },
    /// The items the client expects from a craft, which change nothing.
    CraftResults,
    /// An action read past and left alone: a placeholder, or a station Basalt doesn't run.
    Unhandled,
    /// A beacon's screen paid for its effects, by effect id.
    BeaconPayment {
        primary: i32,
        secondary: i32,
    },
    /// A recipe crafted from the grid, a number of times.
    CraftRecipe {
        network_id: u32,
        times: u8,
    },
    /// A recipe crafted from the recipe book, its ingredients taken from anywhere.
    CraftRecipeAuto {
        network_id: u32,
        times: u8,
    },
    /// An ingredient a craft uses up.
    Consume {
        count: u8,
        source: SlotRef,
    },
    /// One of a craft's results put in the created output.
    Create {
        result: u8,
    },
    /// An anvil's craft, with the request's filter string that holds the new name.
    CraftRecipeOptional {
        network_id: u32,
        filter: i32,
    },
    /// A grindstone's craft, with the price the client expects on the result.
    CraftGrindstone {
        network_id: i32,
        times: u8,
        cost: i32,
    },
    /// A loom's craft: the pattern's id, as banners save it, and how many banners.
    CraftLoom {
        pattern: PatternId,
        times: u8,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StackRequest {
    pub id: i32,
    pub actions: Vec<StackAction>,
    /// An action the server doesn't know, which refuses the whole request.
    pub unknown: bool,
    /// Text the actions name by index, such as an anvil's new name.
    pub filters: Vec<Bytes>,
}

fn read_stack_item(r: &mut Reader) -> Result<()> {
    let variant = r.read_var_u32()?;
    r.read_u8()?; // the same again
    if variant == 1 {
        r.read_string()?;
        r.read_var_i32()?;
    }
    r.read_bytes(2)?; // count
    r.read_var_u32()?; // block
    r.read_string()?; // user data
    Ok(())
}

/// Skips an ingredient a recipe book craft lists: its kind twice, its descriptor and its count.
fn skip_request_ingredient(r: &mut Reader) -> Result<()> {
    let kind = r.read_var_u32()?;
    r.read_u8()?;
    match kind {
        1 => {
            r.read_string()?;
            r.read_var_i32()?;
        }
        2 => {
            r.read_string()?;
            r.read_i16_le()?;
        }
        3 => {
            r.read_string()?;
        }
        _ => {}
    }
    r.read_u16_le()?;
    Ok(())
}

fn read_action(r: &mut Reader) -> Result<Option<StackAction>> {
    let variant = r.read_var_u32()?;
    r.read_u8()?; // the same again
    Ok(Some(match variant {
        action::TAKE | action::PLACE => StackAction::Transfer {
            count: r.read_u8()?,
            source: SlotRef::read(r)?,
            destination: SlotRef::read(r)?,
        },
        action::SWAP => {
            StackAction::Swap { source: SlotRef::read(r)?, destination: SlotRef::read(r)? }
        }
        action::DROP => {
            let (count, source) = (r.read_u8()?, SlotRef::read(r)?);
            StackAction::Drop { count, source, randomly: r.read_bool()? }
        }
        action::DESTROY => StackAction::Destroy { count: r.read_u8()?, source: SlotRef::read(r)? },
        action::CONSUME => StackAction::Consume { count: r.read_u8()?, source: SlotRef::read(r)? },
        action::CREATE => StackAction::Create { result: r.read_u8()? },
        action::CRAFT_RECIPE => {
            StackAction::CraftRecipe { network_id: r.read_var_u32()?, times: r.read_u8()? }
        }
        action::CRAFT_RECIPE_AUTO => {
            let (network_id, times) = (r.read_var_u32()?, r.read_u8()?);
            for _ in 0..r.read_var_u32()? {
                skip_request_ingredient(r)?;
            }
            StackAction::CraftRecipeAuto { network_id, times }
        }
        action::MINE_BLOCK => {
            let hotbar_slot = r.read_var_i32()? as u8;
            let predicted_damage = r.read_var_i32()?;
            let bytes = r.read_bytes(4)?;
            let stack_id = i32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
            StackAction::MineBlock { hotbar_slot, predicted_damage, stack_id }
        }
        action::CRAFT_CREATIVE => {
            let creative_id = r.read_var_u32()?;
            r.read_u8()?; // crafts
            StackAction::CraftCreative { creative_id }
        }
        action::CRAFT_RECIPE_OPTIONAL => StackAction::CraftRecipeOptional {
            network_id: r.read_var_u32()?,
            // The filtered-string index is a fixed little-endian i32, not a varint; reading it as a
            // varint ate 1 byte instead of 4 and misaligned the rest of the request (the anvil
            // rename then dropped with "unexpected end of packet").
            filter: r.read_i32_le()?,
        },
        action::CRAFT_GRINDSTONE => {
            let bytes = r.read_bytes(4)?;
            let network_id = i32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
            StackAction::CraftGrindstone {
                network_id,
                times: r.read_u8()?,
                cost: r.read_var_i32()?,
            }
        }
        action::CRAFT_RESULTS => {
            for _ in 0..r.read_var_u32()? {
                read_stack_item(r)?;
            }
            r.read_u8()?; // times crafted
            StackAction::CraftResults
        }
        // Read past so the rest of the request, and the requests after it, still line up.
        action::LAB_TABLE_COMBINE | action::CRAFT_NOT_IMPLEMENTED => StackAction::Unhandled,
        action::BEACON_PAYMENT => {
            let primary = r.read_var_i32()?;
            let secondary = r.read_var_i32()?;
            StackAction::BeaconPayment { primary, secondary }
        }
        action::CRAFT_LOOM => {
            let pattern = r.read_string()?;
            let times = r.read_u8()?;
            match PatternId::new(&pattern) {
                Some(pattern) => StackAction::CraftLoom { pattern, times },
                None => StackAction::Unhandled,
            }
        }
        action::CRAFT_DISC_PRESS => {
            r.read_string()?; // reserved id
            r.read_u8()?; // times crafted
            StackAction::Unhandled
        }
        _ => return Ok(None),
    }))
}

impl StackRequest {
    /// Reads a request. An action it can't read stops it, as nothing after can be found.
    pub fn read(r: &mut Reader) -> Result<Self> {
        let mut request = Self { id: r.read_var_i32()?, ..Self::default() };
        let actions = r.read_var_u32()?;
        if actions > MAX_REQUEST_ACTIONS {
            return Err(Error::Invalid("stack request action count"));
        }
        for _ in 0..actions {
            match read_action(r)? {
                Some(action) => request.actions.push(action),
                None => {
                    request.unknown = true;
                    return Ok(request);
                }
            }
        }
        for _ in 0..r.read_var_u32()? {
            let filter = r.read_string()?;
            if filter.len() > MAX_FILTER_BYTES {
                return Err(Error::Invalid("stack request filter length"));
            }
            request.filters.push(filter);
        }
        r.read_bytes(4)?; // filter cause
        Ok(request)
    }
}

pub fn item_stack_requests(body: Bytes) -> Result<Vec<StackRequest>> {
    let mut r = Reader::new(body);
    let count = r.read_var_u32()?;
    let mut requests = Vec::new();
    for _ in 0..count {
        let request = StackRequest::read(&mut r)?;
        let stop = request.unknown;
        requests.push(request);
        if stop {
            break;
        }
    }
    Ok(requests)
}

/// One of an enchanting table's choices as the client is shown it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NetEnchantOption {
    pub cost: u8,
    /// The item's enchant slots, as BDS's bits.
    pub slot: u32,
    /// The enchantments it adds as (id, level), in a list for each way they activate.
    pub enchantments: [Vec<(u8, u8)>; 3],
    pub name: Bytes,
    /// What the client names the option by in its craft.
    pub network_id: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PlayerEnchantOptionsPacket {
    pub options: Vec<NetEnchantOption>,
}

impl Wire for PlayerEnchantOptionsPacket {
    encode_only!();

    fn encode(&self, w: &mut BytesMut) {
        w.write_var_u32(self.options.len() as u32);
        for option in &self.options {
            w.write_u8(option.cost);
            w.write_u32_le(option.slot);
            for list in &option.enchantments {
                w.write_var_u32(list.len() as u32);
                for &(id, level) in list {
                    w.write_u8(id);
                    w.write_u8(level);
                }
            }
            w.write_string(&option.name);
            w.write_var_u32(option.network_id);
        }
    }
}

impl Packet for PlayerEnchantOptionsPacket {
    const ID: u32 = 146;
    const NAME: &'static str = "PlayerEnchantOptionsPacket";
}

/// The hotbar slot and window a MobEquipment packet names.
pub fn mob_equipment(body: Bytes) -> Result<(u8, u8)> {
    let mut r = Reader::new(body);
    r.read_var_u64()?; // runtime id
    NetItem::decode(&mut r)?;
    r.read_u8()?; // inventory slot
    Ok((r.read_u8()?, r.read_u8()?))
}

/// The client prediction of a use that went through.
const PREDICTED_SUCCESS: u8 = 1;

/// An item used on a block.
#[derive(Debug, Clone, PartialEq)]
pub struct UseItemOn {
    pub position: [i32; 3],
    pub face: i32,
    pub hotbar_slot: i32,
    /// The use is with the offhand's item: BDS's HandSlot, 1 for the offhand.
    pub offhand: bool,
    pub item_id: i16,
    pub clicked: [f32; 3],
    /// Sent again while the button is held (the simulation-tick trigger), not a fresh click.
    pub repeated: bool,
    /// The block the client saw there, by its runtime id; `None` for a use no client sent.
    pub block: Option<u32>,
    /// The client predicted the use went through.
    pub predicted: bool,
    /// The client said what the use did to its slots, as it does for what it predicts a use takes.
    pub declared: bool,
}

/// A transaction's count of slot changes, refused past BDS's limit.
fn transaction_actions(r: &mut Reader) -> Result<u32> {
    let count = r.read_var_u32()?;
    if count > MAX_TRANSACTION_ACTIONS {
        return Err(Error::Invalid("transaction action count"));
    }
    Ok(count)
}

fn skip_transaction_actions(r: &mut Reader) -> Result<u32> {
    let count = transaction_actions(r)?;
    for _ in 0..count {
        r.read_var_u32()?; // source type
        if r.read_bool()? {
            r.read_u8()?; // window
        }
        if r.read_bool()? {
            r.read_var_u32()?; // source flags
        }
        r.read_var_u32()?; // slot
        NetItem::decode(r)?;
        NetItem::decode(r)?;
    }
    Ok(count)
}

/// What Q asks for: items out of one inventory slot, into the world.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LegacyDrop {
    pub slot: u8,
    pub old_id: i16,
    pub old_count: u16,
    pub thrown: u8,
    pub randomly: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Transaction {
    UseItemOn(UseItemOn),
    /// The held item used in the air, such as starting to eat.
    UseItemInAir {
        hotbar_slot: i32,
        /// The use is with the offhand's item.
        offhand: bool,
        item_id: i16,
        /// How many of the held item the client thinks it has.
        count: u16,
        /// Sent again while the button is held (the simulation-tick trigger), not a fresh click.
        repeated: bool,
    },
    /// Letting go of an item in use.
    Release,
    /// A hit on an entity, with where the client says it hit from.
    Attack {
        target: u64,
        hotbar_slot: i32,
        item_id: i16,
        position: [f32; 3],
    },
    Drop(LegacyDrop),
    /// A legacy transaction moving an item into or out of an armour slot, which a client with
    /// server-authoritative inventories never sends.
    ArmourMove {
        slot: u32,
    },
    /// A right click on an entity, with where the client says it clicked from and where on
    /// the entity it clicked.
    InteractEntity {
        target: u64,
        hotbar_slot: i32,
        /// The use is with the offhand's item: BDS's HandSlot, 1 for the offhand.
        offhand: bool,
        item_id: i16,
        position: [f32; 3],
        click: [f32; 3],
    },
}

/// The one shape of normal transaction the client drops with: a slot of the inventory, and the
/// world's drop slot. A move touching the armour is told apart; anything else is refused.
fn read_normal(r: &mut Reader) -> Result<Option<Transaction>> {
    const SOURCE_CONTAINER: u32 = 0;
    const SOURCE_WORLD: u32 = 2;
    const WINDOW_ARMOUR: u8 = 120;
    let count = transaction_actions(r)?;
    let (mut container, mut world, mut armour) = (None, None, None);
    for _ in 0..count {
        let source = r.read_var_u32()?;
        let window = if r.read_bool()? { Some(r.read_u8()?) } else { None };
        let flags = if r.read_bool()? { r.read_var_u32()? } else { 0 };
        let slot = r.read_var_u32()?;
        let (old, new) = (NetItem::decode(r)?, NetItem::decode(r)?);
        match source {
            SOURCE_CONTAINER if window == Some(0) => container = Some((slot, old)),
            SOURCE_CONTAINER if window == Some(WINDOW_ARMOUR) => armour = Some(slot),
            SOURCE_WORLD => world = Some((slot, flags, new)),
            _ => {}
        }
    }
    if let Some(slot) = armour {
        return Ok(Some(Transaction::ArmourMove { slot }));
    }
    let (Some((slot, old)), Some((0, flags, new)), 2) = (container, world, count) else {
        return Ok(None);
    };
    Ok(u8::try_from(slot).ok().map(|slot| {
        Transaction::Drop(LegacyDrop {
            slot,
            old_id: old.id,
            old_count: old.count,
            thrown: new.count.min(255) as u8,
            randomly: flags & 1 != 0,
        })
    }))
}

/// How many slot changes a use, use-on-entity or release transaction says the client made of
/// its own, as it does when it predicts what a use takes. 0 for any other.
pub fn declared_actions(body: Bytes) -> usize {
    let read = || -> Result<usize> {
        let mut r = Reader::new(body);
        r.read_var_i32()?; // legacy request id
        if r.read_bool()? {
            for _ in 0..r.read_var_u32()? {
                r.read_u8()?;
                r.read_string()?;
            }
        }
        let kind = r.read_var_u32()?;
        let uses = [USE_ITEM_TRANSACTION, USE_ITEM_ON_ENTITY_TRANSACTION, RELEASE_ITEM_TRANSACTION];
        Ok(if uses.contains(&kind) { r.read_var_u32()? as usize } else { 0 })
    };
    read().unwrap_or(0)
}

/// The legacy request id a transaction names the slots it changed by, 0 for none. A client
/// that put armour on with a use calls the piece by it until the server numbers it anew.
pub fn legacy_request_id(body: Bytes) -> i32 {
    Reader::new(body).read_var_i32().unwrap_or(0)
}

/// Reads the transactions the server handles.
pub fn inventory_transaction(body: Bytes) -> Result<Option<Transaction>> {
    let mut r = Reader::new(body);
    r.read_var_i32()?; // legacy request id
    if r.read_bool()? {
        for _ in 0..r.read_var_u32()? {
            r.read_u8()?;
            r.read_string()?;
        }
    }
    match r.read_var_u32()? {
        NORMAL_TRANSACTION => return read_normal(&mut r),
        USE_ITEM_TRANSACTION => {}
        RELEASE_ITEM_TRANSACTION => return Ok(Some(Transaction::Release)),
        USE_ITEM_ON_ENTITY_TRANSACTION => {
            skip_transaction_actions(&mut r)?;
            let target = r.read_var_u64()?;
            let action = r.read_var_i32()?;
            if action != ENTITY_ATTACK && action != ENTITY_INTERACT {
                return Ok(None);
            }
            let hotbar_slot = r.read_var_i32()?;
            let offhand = r.read_u8()? == HAND_OFFHAND; // the hand, since protocol 2225
            let item = NetItem::decode(&mut r)?;
            let position = [r.read_f32()?, r.read_f32()?, r.read_f32()?];
            let item_id = item.id;
            if action == ENTITY_INTERACT {
                let click = [r.read_f32()?, r.read_f32()?, r.read_f32()?];
                return Ok(Some(Transaction::InteractEntity {
                    target,
                    hotbar_slot,
                    offhand,
                    item_id,
                    position,
                    click,
                }));
            }
            return Ok(Some(Transaction::Attack { target, hotbar_slot, item_id, position }));
        }
        _ => return Ok(None),
    }
    let declared = skip_transaction_actions(&mut r)? > 0;
    match r.read_var_i32()? {
        CLICK_BLOCK => {}
        CLICK_AIR => {
            let repeated = r.read_u8()? == crate::generated::enums::item_use_trigger_type::SIMULATION_TICK;
            BlockPos::decode(&mut r)?;
            r.read_u8()?; // face
            let hotbar_slot = r.read_var_i32()?;
            let offhand = r.read_u8()? == HAND_OFFHAND;
            let item = NetItem::decode(&mut r)?;
            let (item_id, count) = (item.id, item.count);
            return Ok(Some(Transaction::UseItemInAir { hotbar_slot, offhand, item_id, count, repeated }));
        }
        _ => return Ok(None),
    }
    let repeated = r.read_u8()? == crate::generated::enums::item_use_trigger_type::SIMULATION_TICK;
    let position = BlockPos::decode(&mut r)?;
    let face = i32::from(r.read_u8()?);
    let hotbar_slot = r.read_var_i32()?;
    let offhand = r.read_u8()? == HAND_OFFHAND;
    let item = NetItem::decode(&mut r)?;
    r.read_bytes(12)?; // player position
    let clicked = [r.read_f32()?, r.read_f32()?, r.read_f32()?];
    let block = r.read_var_u32()?;
    let predicted = r.read_u8()? == PREDICTED_SUCCESS;
    Ok(Some(Transaction::UseItemOn(UseItemOn {
        position: [position.x, position.y, position.z],
        face,
        hotbar_slot,
        offhand,
        item_id: item.id,
        clicked,
        repeated,
        block: Some(block),
        predicted,
        declared,
    })))
}

/// Reads the item interaction inside a PlayerAuthInput, which BDS handles as it does a UseItem
/// transaction: an item used on a block comes back, any other use is read past.
pub fn item_interaction(r: &mut Reader) -> Result<Option<UseItemOn>> {
    r.read_var_i32()?; // legacy request id
    if r.read_bool()? {
        for _ in 0..r.read_var_u32()? {
            r.read_u8()?;
            r.read_string()?;
        }
    }
    let declared = skip_transaction_actions(r)? > 0;
    let action = r.read_var_i32()?;
    let repeated = r.read_u8()? == crate::generated::enums::item_use_trigger_type::SIMULATION_TICK;
    let position = BlockPos::decode(r)?;
    let face = i32::from(r.read_u8()?);
    let hotbar_slot = r.read_var_i32()?;
    let offhand = r.read_u8()? == HAND_OFFHAND;
    let item = NetItem::decode(r)?;
    r.read_bytes(12)?; // player position
    let clicked = [r.read_f32()?, r.read_f32()?, r.read_f32()?];
    let block = r.read_var_u32()?;
    let predicted = r.read_u8()? == PREDICTED_SUCCESS;
    r.read_u8()?; // client cooldown state
    Ok((action == CLICK_BLOCK).then_some(UseItemOn {
        position: [position.x, position.y, position.z],
        face,
        hotbar_slot,
        offhand,
        item_id: item.id,
        clicked,
        repeated,
        block: Some(block),
        predicted,
        declared,
    }))
}

/// Writes an item's user data: its tag, then the empty lists of blocks it can go on or break.
pub fn item_user_data(tag: Option<&Bytes>) -> Bytes {
    item_user_data_with(tag, &[], &[])
}

/// The same with the blocks an adventure-mode player may place the item on and break with it.
pub fn item_user_data_with(tag: Option<&Bytes>, place_on: &[Bytes], destroy: &[Bytes]) -> Bytes {
    let mut w = BytesMut::new();
    match tag {
        Some(tag) => {
            w.write_i16_le(-1);
            w.write_u8(1); // version
            w.extend_from_slice(tag);
        }
        None => w.write_i16_le(0),
    }
    for names in [place_on, destroy] {
        w.write_u32_le(names.len() as u32);
        for name in names {
            w.write_u16_le(name.len() as u16);
            w.extend_from_slice(name);
        }
    }
    w.freeze()
}

/// The tag in an item's user data, as little-endian NBT.
pub fn user_data_tag(data: &Bytes) -> Option<Bytes> {
    let mut r = Reader::new(data.clone());
    if i16::from_le_bytes(pair(&mut r).ok()?) != -1 || r.read_u8().ok()? != 1 {
        return None;
    }
    let (name, tag) = crate::Tag::read_le(&mut r).ok()?;
    let mut w = BytesMut::new();
    tag.write_le(&name, &mut w);
    Some(w.freeze())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// BDS 1.26.70.3's transaction for a picked-up item frames its two actions so: the
    /// inventory's slot with its window, then the world's slot 1 with its flags
    /// (`1e000000020001000000…0200010001…`, recorded by tools/proxy).
    #[test]
    fn a_pickup_transaction_is_framed_as_bds_frames_it() {
        let slot = TransactionAction { source: SOURCE_CONTAINER, window: Some(0), ..Default::default() };
        let world = TransactionAction { source: SOURCE_WORLD, flags: Some(0), slot: 1, ..Default::default() };
        let mut w = BytesMut::new();
        GivenTransactionPacket { actions: vec![slot, world] }.encode(&mut w);
        // An empty item is eight zero bytes.
        let expected = [&[0, 0, 0, 2, 0, 1, 0, 0, 0][..], &[0; 16], &[2, 0, 1, 0, 1], &[0; 16]].concat();
        assert_eq!(&w[..], expected);
    }

    /// Past BDS's limits a transaction or a stack request is refused before its actions are
    /// read: 101 slot changes, 101 actions, or a filter string over 1000 bytes.
    #[test]
    fn transactions_and_requests_past_bds_limits_are_refused() {
        let mut w = BytesMut::new();
        w.write_var_i32(0); // legacy request id
        w.write_bool(false);
        w.write_var_u32(NORMAL_TRANSACTION);
        w.write_var_u32(MAX_TRANSACTION_ACTIONS + 1);
        assert_eq!(inventory_transaction(w.freeze()), Err(Error::Invalid("transaction action count")));

        let request = |actions: u32, filter: usize| {
            let mut w = BytesMut::new();
            w.write_var_u32(1);
            w.write_var_i32(-1);
            w.write_var_u32(actions);
            for _ in 0..actions {
                w.write_var_u32(action::CRAFT_RECIPE_OPTIONAL);
                w.write_u8(15);
                w.write_var_u32(7);
                w.write_i32_le(0);
            }
            w.write_var_u32(1);
            w.write_string(&vec![b'a'; filter]);
            w.write_i32_le(0);
            item_stack_requests(w.freeze())
        };
        assert!(request(MAX_REQUEST_ACTIONS, MAX_FILTER_BYTES).is_ok());
        assert_eq!(request(MAX_REQUEST_ACTIONS + 1, 0), Err(Error::Invalid("stack request action count")));
        assert_eq!(request(0, MAX_FILTER_BYTES + 1), Err(Error::Invalid("stack request filter length")));
    }

    #[test]
    fn an_anvils_placeholder_action_leaves_the_rest_of_the_packet_readable() {
        let slot = |w: &mut BytesMut, container: u8, slot: u8| {
            w.write_u8(container);
            w.write_bool(false);
            w.write_u8(slot);
            w.write_i32_le(0);
        };
        let request = |w: &mut BytesMut, id: i32| {
            w.write_var_i32(id);
            w.write_var_u32(3);
            // Renaming: the recipe with its name, the placeholder anvils still send, then the take.
            w.write_var_u32(action::CRAFT_RECIPE_OPTIONAL);
            w.write_u8(15);
            w.write_var_u32(7);
            w.write_i32_le(0); // filtered-string index: a fixed i32
            w.write_var_u32(action::CRAFT_NOT_IMPLEMENTED);
            w.write_u8(19);
            w.write_var_u32(action::TAKE);
            w.write_u8(0);
            w.write_u8(1);
            slot(w, 60, 50);
            slot(w, 58, 0);
            w.write_var_u32(1);
            w.write_string(b"Sharp Thing");
            w.write_i32_le(0);
        };
        let mut w = BytesMut::new();
        w.write_var_u32(2);
        request(&mut w, -1);
        request(&mut w, -3);
        let requests = item_stack_requests(w.freeze()).unwrap();
        assert_eq!(requests.len(), 2);
        for request in &requests {
            assert!(!request.unknown);
            assert_eq!(request.actions.len(), 3);
            assert!(matches!(request.actions[1], StackAction::Unhandled));
            assert_eq!(&request.filters[0][..], b"Sharp Thing");
        }
    }

    #[test]
    fn an_attack_is_read_as_the_2225_client_sends_it() {
        let mut w = BytesMut::new();
        w.write_var_i32(0); // legacy request id
        w.write_bool(false);
        w.write_var_u32(USE_ITEM_ON_ENTITY_TRANSACTION);
        w.write_var_u32(0); // actions
        w.write_var_u64(42);
        w.write_var_i32(ENTITY_ATTACK);
        w.write_var_i32(3);
        w.write_u8(0); // main hand
        item(268, 1).encode(&mut w);
        for v in [1.0f32, 2.0, 3.0, 0.5, 0.5, 0.5] {
            w.write_f32(v);
        }
        let read = inventory_transaction(w.freeze()).unwrap();
        let Some(Transaction::Attack { target, hotbar_slot, item_id, position }) = read else {
            panic!("not an attack: {read:?}");
        };
        assert_eq!((target, hotbar_slot, item_id, position), (42, 3, 268, [1.0, 2.0, 3.0]));
    }

    fn item(id: i16, count: u16) -> NetItem {
        NetItem { id, count, ..NetItem::default() }
    }

    fn write_action(
        w: &mut BytesMut,
        source: u32,
        window: Option<u8>,
        slot: u32,
        old: NetItem,
        new: NetItem,
    ) {
        w.write_var_u32(source);
        w.write_bool(window.is_some());
        if let Some(window) = window {
            w.write_u8(window);
        }
        w.write_bool(false); // source flags
        w.write_var_u32(slot);
        old.encode(w);
        new.encode(w);
    }

    /// As the client sends Q: the request id, the flag for legacy slots, the type, then the actions.
    #[test]
    fn q_reads_as_a_drop() {
        let mut w = BytesMut::new();
        w.write_var_i32(0);
        w.write_bool(false);
        w.write_var_u32(NORMAL_TRANSACTION);
        w.write_var_u32(2);
        write_action(&mut w, 0, Some(0), 3, item(7, 5), item(7, 4));
        write_action(&mut w, 2, None, 0, NetItem::default(), item(7, 1));

        let drop = LegacyDrop { slot: 3, old_id: 7, old_count: 5, thrown: 1, randomly: false };
        assert_eq!(inventory_transaction(w.freeze()).unwrap(), Some(Transaction::Drop(drop)));
    }

    /// What `/upyourass` sends: the held stack swapped into the body armour slot.
    #[test]
    fn a_legacy_move_into_the_armour_is_told_apart() {
        let mut w = BytesMut::new();
        w.write_var_i32(0);
        w.write_bool(false);
        w.write_var_u32(NORMAL_TRANSACTION);
        w.write_var_u32(2);
        write_action(&mut w, 0, Some(0), 0, item(7, 1), NetItem::default());
        write_action(&mut w, 0, Some(120), 4, NetItem::default(), item(7, 1));
        let read = inventory_transaction(w.freeze()).unwrap();
        assert_eq!(read, Some(Transaction::ArmourMove { slot: 4 }));
    }

    #[test]
    fn an_actor_event_reads_with_or_without_its_position() {
        let mut w = BytesMut::new();
        ActorEventPacket { runtime_id: 3, event: 57, data: 20_000_000 }.encode(&mut w);
        let read = ActorEventPacket::decode(&mut Reader::new(w.freeze())).unwrap();
        assert_eq!(read, ActorEventPacket { runtime_id: 3, event: 57, data: 20_000_000 });
        let mut w = BytesMut::new();
        w.write_var_u64(3);
        w.write_u8(57);
        w.write_var_i32(1);
        assert_eq!(ActorEventPacket::decode(&mut Reader::new(w.freeze())).unwrap().data, 1);
    }

    #[test]
    fn using_an_item_on_a_block_reads_through_a_legacy_list() {
        let mut w = BytesMut::new();
        w.write_var_i32(-2);
        w.write_bool(true);
        w.write_var_u32(1);
        w.write_u8(124);
        w.write_string(&[1, 2]);
        w.write_var_u32(USE_ITEM_TRANSACTION);
        w.write_var_u32(0); // actions
        w.write_var_i32(CLICK_BLOCK);
        w.write_u8(1); // trigger
        BlockPos { x: 4, y: -60, z: 9 }.encode(&mut w);
        w.write_u8(1); // face
        w.write_var_i32(2); // hotbar slot
        w.write_u8(0); // hand
        item(7, 1).encode(&mut w);
        [1.0, 2.0, 3.0, 0.5, 1.0, 0.25].iter().for_each(|&v| w.write_f32(v));
        w.write_var_u32(0); // block
        w.write_u8(0); // prediction
        w.write_u8(0); // cooldown

        let Some(Transaction::UseItemOn(used)) = inventory_transaction(w.freeze()).unwrap() else {
            panic!("this is an item used on a block");
        };
        assert_eq!(used.position, [4, -60, 9]);
        assert_eq!((used.face, used.hotbar_slot, used.item_id), (1, 2, 7));
        assert_eq!(used.clicked, [0.5, 1.0, 0.25]);
    }

    /// The last thing in the packet is the fishing flag, and the client refuses anything after it.
    #[test]
    fn an_item_actor_ends_with_its_fishing_flag() {
        let packet =
            AddItemActorPacket { unique_id: 1, runtime_id: 2, size: 0.25, ..Default::default() };
        let mut encoded = BytesMut::new();
        packet.encode(&mut encoded);

        let mut r = Reader::new(encoded.freeze());
        assert_eq!((r.read_var_i64().unwrap(), r.read_var_u64().unwrap()), (1, 2));
        NetItem::decode(&mut r).unwrap();
        r.read_bytes(24).unwrap(); // position and velocity
        let count = r.read_var_u32().unwrap();
        assert_eq!(count, 4);
        for _ in 0..count {
            r.read_var_u32().unwrap(); // key
            let kind = r.read_var_u32().unwrap();
            r.read_u8().unwrap();
            if kind == 7 {
                r.read_var_i64().unwrap();
            } else {
                r.read_f32().unwrap();
            }
        }
        assert!(!r.read_bool().unwrap());
        assert_eq!(r.remaining(), 0);
    }

    #[test]
    fn items_round_trip() {
        let item =
            NetItem { id: 5, count: 3, meta: 2, stack_id: 9, block_hash: -7, ..Default::default() };
        let mut w = BytesMut::new();
        item.encode(&mut w);
        assert_eq!(NetItem::decode(&mut Reader::new(w.freeze())).unwrap(), item);
    }

    #[test]
    fn a_creative_take_reads_in_order() {
        let mut w = BytesMut::new();
        w.write_var_u32(1); // requests
        w.write_var_i32(-3);
        w.write_var_u32(3); // actions
        w.write_var_u32(action::CRAFT_CREATIVE);
        w.write_u8(14);
        w.write_var_u32(77);
        w.write_u8(1);
        w.write_var_u32(action::CRAFT_RESULTS);
        w.write_u8(20);
        w.write_var_u32(1);
        w.write_var_u32(1);
        w.write_u8(1);
        w.write_string(b"minecraft:stone");
        w.write_var_i32(0);
        w.write_u16_le(64);
        w.write_var_u32(0);
        w.write_string(b"");
        w.write_u8(1);
        w.write_var_u32(action::TAKE);
        w.write_u8(0);
        w.write_u8(32);
        for (container, slot) in [(63u8, 50u8), (12, 0)] {
            w.write_u8(container);
            w.write_bool(false);
            w.write_u8(slot);
            w.write_u32_le(0);
        }
        w.write_var_u32(0); // filter strings
        w.write_u32_le(0);

        let requests = item_stack_requests(w.freeze()).unwrap();
        assert_eq!(requests[0].id, -3);
        assert_eq!(requests[0].actions[0], StackAction::CraftCreative { creative_id: 77 });
        assert_eq!(requests[0].actions[1], StackAction::CraftResults);
        let StackAction::Transfer { count, destination, .. } = requests[0].actions[2] else {
            panic!("a take moves items");
        };
        assert_eq!((count, destination.container), (32, 12));
    }

    #[test]
    fn anvil_and_grindstone_crafts_read_with_their_name() {
        let mut w = BytesMut::new();
        w.write_var_i32(-5);
        w.write_var_u32(2); // actions
        w.write_var_u32(action::CRAFT_RECIPE_OPTIONAL);
        w.write_u8(15);
        w.write_var_u32(9);
        w.write_i32_le(0); // filtered-string index: a fixed i32
        w.write_var_u32(action::CRAFT_GRINDSTONE);
        w.write_u8(16);
        w.write_u32_le(4);
        w.write_u8(1);
        w.write_var_i32(3);
        w.write_var_u32(1); // filter strings
        w.write_string(b"Wand");
        w.write_u32_le(0);

        let request = StackRequest::read(&mut Reader::new(w.freeze())).unwrap();
        assert_eq!(
            request.actions[0],
            StackAction::CraftRecipeOptional { network_id: 9, filter: 0 }
        );
        let grind = StackAction::CraftGrindstone { network_id: 4, times: 1, cost: 3 };
        assert_eq!(request.actions[1], grind);
        assert_eq!(request.filters, [Bytes::from_static(b"Wand")]);
    }

    #[test]
    fn enchant_options_write_three_lists() {
        let option = NetEnchantOption {
            cost: 30,
            slot: 16,
            enchantments: [vec![], vec![(9, 4)], vec![]],
            name: Bytes::from_static(b"the elder "),
            network_id: 7,
        };
        let mut w = BytesMut::new();
        PlayerEnchantOptionsPacket { options: vec![option] }.encode(&mut w);
        let mut r = Reader::new(w.freeze());
        assert_eq!((r.read_var_u32().unwrap(), r.read_u8().unwrap()), (1, 30));
        assert_eq!(r.read_bytes(4).unwrap()[..], [16, 0, 0, 0]);
        let lists: Vec<u32> = (0..3)
            .map(|_| {
                let n = r.read_var_u32().unwrap();
                r.read_bytes(2 * n as usize).unwrap();
                n
            })
            .collect();
        assert_eq!(lists, [0, 1, 0]);
        assert_eq!(&r.read_string().unwrap()[..], b"the elder ");
        assert_eq!((r.read_var_u32().unwrap(), r.remaining()), (7, 0));
    }

    #[test]
    fn an_unknown_action_stops_the_request() {
        let mut w = BytesMut::new();
        w.write_var_i32(1);
        w.write_var_u32(1);
        w.write_var_u32(40); // past every action the protocol has
        w.write_u8(42);
        assert!(StackRequest::read(&mut Reader::new(w.freeze())).unwrap().unknown);
    }

    #[test]
    fn a_real_anvil_rename_request_parses() {
        // Captured from a Bedrock client renaming an item to "Flintff". CraftRecipeOptional's
        // filtered-string index is a fixed i32; reading it as a varint misaligned the rest and the
        // request dropped with "unexpected end of packet".
        let hex = "0135030d0f0000000000050502000001050000000101023c0032e5ffffff0c0004000000000107466c696e74666603000000";
        let bytes: Vec<u8> =
            (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap()).collect();
        let requests = item_stack_requests(Bytes::from(bytes)).expect("the rename request parses");
        assert_eq!(requests.len(), 1);
        assert_eq!(&requests[0].filters[0][..], b"Flintff");
        assert!(
            requests[0].actions.iter().any(|a| matches!(a, StackAction::CraftRecipeOptional { .. })),
            "has the anvil craft action",
        );
    }
}

#[cfg(test)]
mod transfer_tests {
    use super::*;

    #[test]
    fn a_transfer_writes_each_screen_setting_it_was_given() {
        let mut packet = TransferPacket { address: "a.b".into(), port: 19132, ..Default::default() };
        let mut plain = BytesMut::new();
        packet.encode(&mut plain);
        assert_eq!(&plain[..], [3, b'a', b'.', b'b', 0xbc, 0x4a, 0, 0, 0]);

        packet.screen = Some(TransferScreen {
            title: Some("Hi".into()),
            body_visible: Some(false),
            cancel_delay: Some(1.0),
            ..Default::default()
        });
        let mut shown = BytesMut::new();
        packet.encode(&mut shown);
        let screen = [1, 1, 2, b'H', b'i', 0, 0, 1, 0, 0, 0, 1, 0, 0, 0x80, 0x3f];
        assert_eq!(&shown[8..], screen);
    }
}
