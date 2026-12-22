//! The world's clock and translated chat lines, in 1.26's layouts as gophertunnel writes them.

use bytes::{Bytes, BytesMut};

use crate::codec::{Reader, Wire, WriteExt};
use crate::error::{Error, Result};
use crate::packet::Packet;

const PAYLOAD_SYNC_STATE: u32 = 0;
const PAYLOAD_INITIALIZE_REGISTRY: u32 = 1;
const PAYLOAD_ADD_TIME_MARKER: u32 = 2;
const PAYLOAD_REMOVE_TIME_MARKER: u32 = 3;
const TEXT_CATEGORY_WITH_PARAMETERS: u8 = 2;
const TEXT_TYPE_TRANSLATION: u8 = 2;
const TEXT_TYPE_JUKEBOX_POPUP: u8 = 4;

/// A clock's time, and whether it stands still.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClockState {
    pub id: u64,
    pub time: i32,
    pub paused: bool,
}

/// A named time of a clock, such as `minecraft:noon`, coming round every `period` ticks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimeMarker {
    pub id: u64,
    pub name: &'static str,
    pub time: i32,
    pub period: Option<i32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorldClock {
    pub id: u64,
    pub name: &'static str,
    pub state: ClockState,
    pub markers: Vec<TimeMarker>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncWorldClocksPacket {
    /// Brings clocks the client knows up to date.
    Sync(Vec<ClockState>),
    /// Tells the client which clocks there are, sent once at join.
    Initialize(Vec<WorldClock>),
    /// Adds time markers to a clock.
    AddMarkers {
        clock: u64,
        markers: Vec<TimeMarker>,
    },
    /// Takes a clock's time markers away, by their ids.
    RemoveMarkers {
        clock: u64,
        ids: Vec<u64>,
    },
}

fn write_marker(w: &mut BytesMut, marker: &TimeMarker) {
    w.write_var_u64(marker.id);
    w.write_string(marker.name.as_bytes());
    w.write_var_i32(marker.time);
    w.write_bool(marker.period.is_some());
    if let Some(period) = marker.period {
        w.write_i32_le(period);
    }
}

fn write_state(w: &mut BytesMut, state: &ClockState) {
    w.write_var_u64(state.id);
    w.write_var_i32(state.time);
    w.write_bool(state.paused);
}

impl Wire for SyncWorldClocksPacket {
    fn decode(_: &mut Reader) -> Result<Self> {
        Err(Error::EncodeOnly(Self::NAME))
    }

    fn encode(&self, w: &mut BytesMut) {
        match self {
            Self::Sync(states) => {
                w.write_var_u32(PAYLOAD_SYNC_STATE);
                w.write_var_u32(states.len() as u32);
                states.iter().for_each(|state| write_state(w, state));
            }
            Self::Initialize(clocks) => {
                w.write_var_u32(PAYLOAD_INITIALIZE_REGISTRY);
                w.write_var_u32(clocks.len() as u32);
                for clock in clocks {
                    w.write_var_u64(clock.id);
                    w.write_string(clock.name.as_bytes());
                    w.write_var_i32(clock.state.time);
                    w.write_bool(clock.state.paused);
                    w.write_var_u32(clock.markers.len() as u32);
                    clock.markers.iter().for_each(|marker| write_marker(w, marker));
                }
            }
            Self::AddMarkers { clock, markers } => {
                w.write_var_u32(PAYLOAD_ADD_TIME_MARKER);
                w.write_var_u64(*clock);
                w.write_var_u32(markers.len() as u32);
                markers.iter().for_each(|marker| write_marker(w, marker));
            }
            Self::RemoveMarkers { clock, ids } => {
                w.write_var_u32(PAYLOAD_REMOVE_TIME_MARKER);
                w.write_var_u64(*clock);
                w.write_var_u32(ids.len() as u32);
                ids.iter().for_each(|id| w.write_var_u64(*id));
            }
        }
    }
}

impl Packet for SyncWorldClocksPacket {
    const ID: u32 = 344;
    const NAME: &'static str = "SyncWorldClocksPacket";
}

/// A chat line the client translates itself, from a key of its own language files, or with
/// `popup` the line a jukebox shows over the hotbar.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TranslatedTextPacket {
    pub message: Bytes,
    pub parameters: Vec<Bytes>,
    pub popup: bool,
}

impl Wire for TranslatedTextPacket {
    fn decode(_: &mut Reader) -> Result<Self> {
        Err(Error::EncodeOnly(Self::NAME))
    }

    fn encode(&self, w: &mut BytesMut) {
        w.write_bool(true); // needs translation
        w.write_u8(TEXT_CATEGORY_WITH_PARAMETERS);
        w.write_u8(if self.popup { TEXT_TYPE_JUKEBOX_POPUP } else { TEXT_TYPE_TRANSLATION });
        w.write_string(&self.message);
        w.write_var_u32(self.parameters.len() as u32);
        self.parameters.iter().for_each(|parameter| w.write_string(parameter));
        w.write_string(b""); // xuid
        w.write_string(b""); // platform chat id
        w.write_bool(false); // filtered message
    }
}

impl Packet for TranslatedTextPacket {
    const ID: u32 = 9;
    const NAME: &'static str = "TextPacket";
}

/// Moves the client to another dimension behind a loading screen (Helix protocol
/// change_dimension.go). The client answers with PlayerAction's dimension change ack once the
/// screen clears, and the server's own ack tells it the player is placed.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ChangeDimensionPacket {
    pub dimension: i32,
    pub position: [f32; 3],
    /// The move is a respawn out of the dimension the player died in.
    pub respawn: bool,
    pub loading_screen: Option<u32>,
}

impl Wire for ChangeDimensionPacket {
    fn decode(r: &mut Reader) -> Result<Self> {
        let dimension = r.read_var_i32()?;
        let position = [r.read_f32()?, r.read_f32()?, r.read_f32()?];
        let respawn = r.read_bool()?;
        let loading_screen = if r.read_bool()? { Some(r.read_u32_le()?) } else { None };
        Ok(Self { dimension, position, respawn, loading_screen })
    }

    fn encode(&self, w: &mut BytesMut) {
        w.write_var_i32(self.dimension);
        self.position.iter().for_each(|&v| w.write_f32(v));
        w.write_bool(self.respawn);
        w.write_bool(self.loading_screen.is_some());
        if let Some(id) = self.loading_screen {
            w.write_u32_le(id);
        }
    }
}

impl Packet for ChangeDimensionPacket {
    const ID: u32 = 61;
    const NAME: &'static str = "ChangeDimensionPacket";
}

/// A behaviour pack's dimension as the client is told of it, in the order BDS's
/// DimensionDataPacketPayload schema (0x86C96C0) lists its fields; Helix protocol world.go.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DimensionDefinition {
    pub name: Bytes,
    pub min_y: i32,
    pub height_range: i32,
    /// Helix's numbering: 0 legacy, 1 overworld, 2 flat, 3 nether, 4 the end, 5 void.
    pub generator: i32,
    pub dimension_type: i32,
    /// The pack's header UUID, already in the order the protocol writes UUIDs.
    pub pack_id: [u8; 16],
    pub default_biome: Bytes,
    pub cloud_height: i32,
    pub render_clouds: bool,
}

/// The data-driven dimensions, sent at join only when a pack defines any.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DimensionDataPacket {
    pub definitions: Vec<DimensionDefinition>,
}

impl Wire for DimensionDataPacket {
    fn decode(r: &mut Reader) -> Result<Self> {
        let count = r.read_var_u32()? as usize;
        let definitions = r.read_vec(count, |r| {
            let name = r.read_string()?;
            let (min_y, height_range) = (r.read_var_i32()?, r.read_var_i32()?);
            let (generator, dimension_type) = (r.read_var_i32()?, r.read_var_i32()?);
            let mut pack_id = [0; 16];
            pack_id.copy_from_slice(&r.read_bytes(16)?);
            Ok(DimensionDefinition {
                name,
                min_y,
                height_range,
                generator,
                dimension_type,
                pack_id,
                default_biome: r.read_string()?,
                cloud_height: r.read_var_i32()?,
                render_clouds: r.read_bool()?,
            })
        })?;
        Ok(Self { definitions })
    }

    fn encode(&self, w: &mut BytesMut) {
        w.write_var_u32(self.definitions.len() as u32);
        for definition in &self.definitions {
            w.write_string(&definition.name);
            w.write_var_i32(definition.min_y);
            w.write_var_i32(definition.height_range);
            w.write_var_i32(definition.generator);
            w.write_var_i32(definition.dimension_type);
            w.extend_from_slice(&definition.pack_id);
            w.write_string(&definition.default_biome);
            w.write_var_i32(definition.cloud_height);
            w.write_bool(definition.render_clouds);
        }
    }
}

impl Packet for DimensionDataPacket {
    const ID: u32 = 180;
    const NAME: &'static str = "DimensionDataPacket";
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dimension_change_carries_its_loading_screen() {
        let packet = ChangeDimensionPacket {
            dimension: 1,
            position: [0.5, 70.0, -3.5],
            respawn: false,
            loading_screen: Some(7),
        };
        let mut w = BytesMut::new();
        packet.encode(&mut w);
        assert_eq!(w[0], 2, "dimension 1 as a zigzag varint");
        assert_eq!(w.len(), 1 + 12 + 1 + 1 + 4);
        assert_eq!(ChangeDimensionPacket::decode(&mut Reader::new(w.freeze())).unwrap(), packet);
    }

    #[test]
    fn dimension_data_reads_back_as_written() {
        let packet = DimensionDataPacket {
            definitions: vec![DimensionDefinition {
                name: Bytes::from_static(b"probe:new"),
                min_y: 0,
                height_range: 128,
                generator: 5,
                dimension_type: 1000,
                pack_id: [7; 16],
                default_biome: Bytes::from_static(b"minecraft:plains"),
                cloud_height: 100,
                render_clouds: true,
            }],
        };
        let mut w = BytesMut::new();
        packet.encode(&mut w);
        assert_eq!(&w[..2], &[1, 9], "one definition, then its name");
        assert_eq!(w[w.len() - 1], 1, "clouds drawn");
        assert_eq!(DimensionDataPacket::decode(&mut Reader::new(w.freeze())).unwrap(), packet);
    }

    #[test]
    fn a_clock_sync_is_its_type_then_each_state() {
        let mut w = BytesMut::new();
        SyncWorldClocksPacket::Sync(vec![ClockState { id: 3, time: 1000, paused: true }])
            .encode(&mut w);
        assert_eq!(&w[..], &[0, 1, 3, 0xd0, 0x0f, 1]);
    }

    #[test]
    fn a_marker_period_is_a_little_endian_int() {
        let clock = WorldClock {
            id: 1,
            name: "o",
            state: ClockState { id: 1, time: 0, paused: false },
            markers: vec![TimeMarker { id: 2, name: "n", time: 1, period: Some(24000) }],
        };
        let mut w = BytesMut::new();
        SyncWorldClocksPacket::Initialize(vec![clock]).encode(&mut w);
        assert_eq!(&w[w.len() - 5..], &[1, 0xc0, 0x5d, 0, 0]);
    }
}
