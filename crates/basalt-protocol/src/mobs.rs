//! The packets that show mobs: an actor with its attributes, and a sound in a mob's own voice.

use bytes::BytesMut;

use crate::codec::{Reader, Wire, WriteExt};
use crate::error::{Error, Result};
use crate::manual::{ActorValue, write_spawn_data};
use crate::packet::Packet;

/// An attribute as AddActor carries it: name, lowest, value and highest.
#[derive(Debug, Clone, PartialEq)]
pub struct ActorAttribute {
    pub name: &'static str,
    pub min: f32,
    pub value: f32,
    pub max: f32,
}

/// AddActor with its attributes and a head turned apart from the body.
#[derive(Debug, Clone, PartialEq)]
pub struct AddMobPacket {
    pub unique_id: i64,
    pub runtime_id: u64,
    pub identifier: &'static str,
    pub position: [f32; 3],
    pub velocity: [f32; 3],
    pub pitch: f32,
    pub yaw: f32,
    pub head_yaw: f32,
    pub body_yaw: f32,
    pub attributes: Vec<ActorAttribute>,
    pub data: Vec<(u32, ActorValue)>,
    pub properties: crate::manual::ActorProperties,
    pub seat: Option<crate::inventory::PassengerOfBlock>,
}

impl Wire for AddMobPacket {
    fn decode(_: &mut Reader) -> Result<Self> {
        Err(Error::EncodeOnly(Self::NAME))
    }

    fn encode(&self, w: &mut BytesMut) {
        w.write_var_i64(self.unique_id);
        w.write_var_u64(self.runtime_id);
        w.write_string(self.identifier.as_bytes());
        self.position.iter().for_each(|&v| w.write_f32(v));
        self.velocity.iter().for_each(|&v| w.write_f32(v));
        for value in [self.pitch, self.yaw, self.head_yaw, self.body_yaw] {
            w.write_f32(value);
        }
        w.write_var_u32(self.attributes.len() as u32);
        for attribute in &self.attributes {
            w.write_string(attribute.name.as_bytes());
            w.write_f32(attribute.min);
            w.write_f32(attribute.value);
            w.write_f32(attribute.max);
        }
        write_spawn_data(w, &self.data);
        self.properties.write(w);
        w.write_var_u32(0); // links
        crate::inventory::PassengerOfBlock::write(self.seat.as_ref(), w);
    }
}

impl Packet for AddMobPacket {
    const ID: u32 = 13;
    const NAME: &'static str = "AddActorPacket";
}

/// LevelSoundEvent naming the actor, so the client picks that mob's sound.
#[derive(Debug, Clone, PartialEq)]
pub struct MobSoundPacket {
    pub sound: &'static str,
    pub position: [f32; 3],
    pub identifier: &'static str,
    pub baby: bool,
    /// The actor's unique id, -1 for none.
    pub source: i64,
    /// The sound's extra data, -1 for none.
    pub data: i32,
}

impl Wire for MobSoundPacket {
    fn decode(_: &mut Reader) -> Result<Self> {
        Err(Error::EncodeOnly(Self::NAME))
    }

    fn encode(&self, w: &mut BytesMut) {
        w.write_string(self.sound.as_bytes());
        self.position.iter().for_each(|&v| w.write_f32(v));
        w.write_var_i32(self.data);
        w.write_string(self.identifier.as_bytes());
        w.write_bool(self.baby);
        w.write_bool(false); // disable relative volume
        w.write_i64_le(self.source);
        w.write_bool(false); // fire at position is absent
    }
}

impl Packet for MobSoundPacket {
    const ID: u32 = 123;
    const NAME: &'static str = "LevelSoundEventPacket";
}

/// MoveActorDelta as 1.26.60 writes it: each part the header names, as an optional value, then
/// the on-ground and teleport flags and a tick.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MoveActorDeltaPacket {
    pub runtime_id: u64,
    pub position: [Option<f32>; 3],
    /// Pitch, yaw and head yaw as rotation bytes.
    pub rotation: [Option<u8>; 3],
    pub on_ground: bool,
    pub teleported: bool,
    pub force_move_local: bool,
    pub force_completion: bool,
    pub tick: u64,
}

impl Wire for MoveActorDeltaPacket {
    fn decode(_: &mut Reader) -> Result<Self> {
        Err(Error::EncodeOnly(Self::NAME))
    }

    fn encode(&self, w: &mut BytesMut) {
        w.write_var_u64(self.runtime_id);
        for value in self.position {
            w.write_bool(value.is_some());
            if let Some(value) = value {
                w.write_f32(value);
            }
        }
        for value in self.rotation {
            w.write_bool(value.is_some());
            if let Some(value) = value {
                w.write_u8(value);
            }
        }
        w.write_bool(self.on_ground);
        w.write_bool(self.teleported);
        w.write_bool(self.force_move_local);
        w.write_bool(self.force_completion);
        w.write_var_u64(self.tick);
    }
}

impl Packet for MoveActorDeltaPacket {
    const ID: u32 = 111;
    const NAME: &'static str = "MoveActorDeltaPacket";
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attributes_go_between_rotation_and_data() {
        let packet = AddMobPacket {
            unique_id: 1,
            runtime_id: 2,
            identifier: "minecraft:cow",
            position: [0.0; 3],
            velocity: [0.0; 3],
            pitch: 0.0,
            yaw: 0.0,
            head_yaw: 0.0,
            body_yaw: 0.0,
            attributes: vec![ActorAttribute {
                name: "minecraft:health",
                min: 0.0,
                value: 10.0,
                max: 10.0,
            }],
            data: Vec::new(),
            properties: Default::default(),
            seat: None,
        };
        let mut out = BytesMut::new();
        packet.encode(&mut out);
        let start = 1 + 1 + 1 + "minecraft:cow".len() + 6 * 4 + 4 * 4;
        assert_eq!(out[start], 1, "one attribute");
        assert_eq!(&out[start + 2..start + 2 + 16], b"minecraft:health");
    }

    #[test]
    fn a_delta_writes_only_what_changed() {
        let packet = MoveActorDeltaPacket {
            runtime_id: 5,
            position: [None, Some(1.5), None],
            rotation: [None, Some(64), None],
            on_ground: true,
            ..MoveActorDeltaPacket::default()
        };
        let mut out = BytesMut::new();
        packet.encode(&mut out);
        let mut expected = vec![5, 0, 1];
        expected.extend_from_slice(&1.5f32.to_le_bytes());
        expected.extend_from_slice(&[0, 0, 1, 64, 0, 1, 0, 0, 0, 0]);
        assert_eq!(&out[..], &expected[..]);
    }
}
