//! What plugins put on a player's screen and in their ears that the generated packets don't
//! cover, laid out as the Go protocol library's `play_sound.go` writes it.

use bytes::{Bytes, BytesMut};

use crate::codec::{Reader, Wire, WriteExt};
use crate::error::Result;
use crate::packet::Packet;

/// A sound by its resource pack name, such as `random.levelup`, as the Script API's
/// `Player.playSound` sends it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PlaySoundPacket {
    pub name: Bytes,
    pub position: [f32; 3],
    pub volume: f32,
    pub pitch: f32,
    /// Heard however far off, as a jukebox's song is.
    pub bypass_range: bool,
    /// Times it plays again after the first: 0 once, -1 for good.
    pub loop_count: i32,
    /// The server's handle to stop it by, and where in it to start.
    pub handle: Option<u64>,
    pub from_seconds: Option<f32>,
    /// Seconds to wait before it starts.
    pub start_delay: Option<f32>,
    /// The runtime id of an entity it follows.
    pub attach_to: Option<u64>,
}

impl Wire for PlaySoundPacket {
    fn decode(r: &mut Reader) -> Result<Self> {
        let name = r.read_string()?;
        let mut position = [0.0; 3];
        for value in &mut position {
            *value = r.read_var_i32()? as f32 / 8.0;
        }
        let (volume, pitch) = (r.read_f32()?, r.read_f32()?);
        let loop_count = r.read_var_i32()?;
        let bypass_range = r.read_bool()?;
        let handle = if r.read_bool()? { Some(r.read_u64_le()?) } else { None };
        let from_seconds = if r.read_bool()? { Some(r.read_f32()?) } else { None };
        let start_delay = if r.read_bool()? { Some(r.read_f32()?) } else { None };
        let attach_to = if r.read_bool()? { Some(r.read_var_u64()?) } else { None };
        Ok(Self {
            name,
            position,
            volume,
            pitch,
            bypass_range,
            loop_count,
            handle,
            from_seconds,
            start_delay,
            attach_to,
        })
    }

    fn encode(&self, w: &mut BytesMut) {
        w.write_string(&self.name);
        // The position goes as a block position eight times as fine.
        self.position.iter().for_each(|&value| w.write_var_i32((value * 8.0) as i32));
        w.write_f32(self.volume);
        w.write_f32(self.pitch);
        w.write_var_i32(self.loop_count);
        w.write_bool(self.bypass_range);
        w.write_bool(self.handle.is_some());
        if let Some(handle) = self.handle {
            w.write_u64_le(handle);
        }
        w.write_bool(self.from_seconds.is_some());
        if let Some(seconds) = self.from_seconds {
            w.write_f32(seconds);
        }
        w.write_bool(self.start_delay.is_some());
        if let Some(seconds) = self.start_delay {
            w.write_f32(seconds);
        }
        w.write_bool(self.attach_to.is_some());
        if let Some(runtime_id) = self.attach_to {
            w.write_var_u64(runtime_id);
        }
    }
}

/// What changes in a sound the server started with a handle, as Helix's protocol has it.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum SoundUpdate {
    #[default]
    Stop,
    SetVolume(f32),
    SetPitch(f32),
    /// Over `seconds`, to `volume`.
    Fade { seconds: f32, volume: f32 },
    SeekTo(f32),
    Pause,
    Resume,
}

/// Changes a sound the server started with a handle: BDS's variant index, then the update's own
/// type and its values.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct UpdateSoundDataPacket {
    pub handle: u64,
    pub update: SoundUpdate,
}

impl Wire for UpdateSoundDataPacket {
    fn decode(r: &mut Reader) -> Result<Self> {
        let handle = r.read_u64_le()?;
        r.read_var_u32()?;
        let update = match r.read_u8()? {
            1 => SoundUpdate::SetVolume(r.read_f32()?),
            2 => SoundUpdate::SetPitch(r.read_f32()?),
            3 => SoundUpdate::Fade { seconds: r.read_f32()?, volume: r.read_f32()? },
            4 => SoundUpdate::SeekTo(r.read_f32()?),
            5 => SoundUpdate::Pause,
            6 => SoundUpdate::Resume,
            _ => SoundUpdate::Stop,
        };
        Ok(Self { handle, update })
    }

    fn encode(&self, w: &mut BytesMut) {
        let kind: u8 = match self.update {
            SoundUpdate::Stop => 0,
            SoundUpdate::SetVolume(_) => 1,
            SoundUpdate::SetPitch(_) => 2,
            SoundUpdate::Fade { .. } => 3,
            SoundUpdate::SeekTo(_) => 4,
            SoundUpdate::Pause => 5,
            SoundUpdate::Resume => 6,
        };
        w.write_u64_le(self.handle);
        w.write_var_u32(u32::from(kind));
        w.write_u8(kind);
        match self.update {
            SoundUpdate::SetVolume(value) | SoundUpdate::SetPitch(value) | SoundUpdate::SeekTo(value) => {
                w.write_f32(value)
            }
            SoundUpdate::Fade { seconds, volume } => {
                w.write_f32(seconds);
                w.write_f32(volume);
            }
            SoundUpdate::Stop | SoundUpdate::Pause | SoundUpdate::Resume => {}
        }
    }
}

impl Packet for UpdateSoundDataPacket {
    const ID: u32 = 348;
    const NAME: &'static str = "ClientboundUpdateSoundDataPacket";
}

impl Packet for PlaySoundPacket {
    const ID: u32 = 86;
    const NAME: &'static str = "PlaySoundPacket";
}

/// Hides HUD elements or puts them back, as `setHudVisibility` does. The generated packet
/// writes each element as four bytes, where the client reads a varint.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct HudPacket {
    pub elements: Vec<i32>,
    /// `hud_visibility`: 0 hides, 1 resets.
    pub visibility: i32,
}

impl Wire for HudPacket {
    fn decode(r: &mut Reader) -> Result<Self> {
        let count = r.read_var_u32()? as usize;
        let elements = r.read_vec(count, |r| r.read_var_i32())?;
        Ok(Self { elements, visibility: r.read_var_i32()? })
    }

    fn encode(&self, w: &mut BytesMut) {
        w.write_var_u32(self.elements.len() as u32);
        self.elements.iter().for_each(|&element| w.write_var_i32(element));
        w.write_var_i32(self.visibility);
    }
}

impl Packet for HudPacket {
    const ID: u32 = 308;
    const NAME: &'static str = "SetHudPacket";
}

/// A particle effect by name, built in or a pack's, as `spawnParticle` sends it, laid out as
/// the Go protocol library's `spawn_particle_effect.go`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SpawnParticleEffectPacket {
    pub dimension: u8,
    /// The actor it follows, its position then taken from the actor's; -1 for none.
    pub actor_unique_id: i64,
    pub position: [f32; 3],
    pub name: Bytes,
    /// The Molang variables as the JSON array the client reads.
    pub molang: Option<Bytes>,
}

impl Wire for SpawnParticleEffectPacket {
    fn decode(r: &mut Reader) -> Result<Self> {
        let dimension = r.read_u8()?;
        let actor_unique_id = r.read_var_i64()?;
        let position = [r.read_f32()?, r.read_f32()?, r.read_f32()?];
        let name = r.read_string()?;
        let molang = if r.read_bool()? { Some(r.read_string()?) } else { None };
        Ok(Self { dimension, actor_unique_id, position, name, molang })
    }

    fn encode(&self, w: &mut BytesMut) {
        w.write_u8(self.dimension);
        w.write_var_i64(self.actor_unique_id);
        self.position.iter().for_each(|&value| w.write_f32(value));
        w.write_string(&self.name);
        w.write_bool(self.molang.is_some());
        if let Some(molang) = &self.molang {
            w.write_string(molang);
        }
    }
}

impl Packet for SpawnParticleEffectPacket {
    const ID: u32 = 118;
    const NAME: &'static str = "SpawnParticleEffectPacket";
}

/// A level event whose data is NBT, as `level_event_generic.go` writes it: the compound's
/// entries loose, without the compound's own header or end.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LevelEventGenericPacket {
    pub event_id: i32,
    pub data: Vec<(Bytes, crate::nbt::Tag)>,
}

impl LevelEventGenericPacket {
    pub const QUEUE_CUSTOM_MUSIC: i32 = 1900;
    pub const PLAY_CUSTOM_MUSIC: i32 = 1901;
    pub const STOP_CUSTOM_MUSIC: i32 = 1902;
    pub const SET_MUSIC_VOLUME: i32 = 1903;
    pub const SLEEPING_PLAYERS: i32 = 9801;
}

impl Wire for LevelEventGenericPacket {
    fn decode(_: &mut Reader) -> Result<Self> {
        Err(crate::error::Error::EncodeOnly(Self::NAME))
    }

    fn encode(&self, w: &mut BytesMut) {
        w.write_var_i32(self.event_id);
        let mut whole = BytesMut::new();
        crate::nbt::Tag::Compound(self.data.clone()).write_network(b"", &mut whole);
        w.extend_from_slice(&whole[2..whole.len() - 1]);
    }
}

impl Packet for LevelEventGenericPacket {
    const ID: u32 = 124;
    const NAME: &'static str = "LevelEventGenericPacket";
}

/// Shapes for the client to draw, as `@minecraft/debug-utilities`' `debugDrawer` and
/// `@minecraft/server`'s `primitiveShapesManager` send them, laid out as Helix's
/// `primitive_shapes.go` and `shape.go` write them.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PrimitiveShapesPacket {
    pub shapes: Vec<PrimitiveShape>,
}

/// One shape by its network id. With no `kind` the client takes the shape away.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PrimitiveShape {
    pub network_id: u64,
    pub kind: Option<u8>,
    pub location: Option<[f32; 3]>,
    pub scale: Option<f32>,
    pub rotation: Option<[f32; 3]>,
    pub total_time_left: Option<f32>,
    pub max_render_distance: Option<f32>,
    /// ARGB.
    pub colour: Option<u32>,
    pub dimension: Option<i32>,
    /// The unique id of the entity it follows.
    pub attached_to: Option<i64>,
    pub data: ShapeData,
}

impl PrimitiveShape {
    pub const LINE: u8 = 0;
    pub const BOX: u8 = 1;
    pub const SPHERE: u8 = 2;
    pub const CIRCLE: u8 = 3;
    pub const TEXT: u8 = 4;
    pub const ARROW: u8 = 5;
    pub const CYLINDER: u8 = 6;
    pub const PYRAMID: u8 = 7;
    pub const ELLIPSOID: u8 = 8;
    pub const CONE: u8 = 9;
}

/// What a shape of each kind adds, by the variant index the wire carries.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum ShapeData {
    #[default]
    Last,
    Arrow {
        end: Option<[f32; 3]>,
        head_length: Option<f32>,
        head_radius: Option<f32>,
        segments: Option<u8>,
    },
    Text {
        text: Bytes,
        use_rotation: bool,
        background: Option<u32>,
        line_gap: f32,
        depth_test: bool,
        backface: bool,
        text_backface: bool,
    },
    Box([f32; 3]),
    Line([f32; 3]),
    Sphere(u8),
    Cylinder { radius_x: [f32; 2], radius_z: [f32; 2], height: f32, segments: u8 },
    Pyramid { width: f32, depth: Option<f32>, height: f32 },
    Ellipsoid { radii: [f32; 3], segments: u8 },
    Cone { radii: [f32; 2], height: f32, segments: u8 },
}

fn optional<T: Copy>(w: &mut BytesMut, value: Option<T>, write: impl FnOnce(&mut BytesMut, T)) {
    w.write_bool(value.is_some());
    if let Some(value) = value {
        write(w, value);
    }
}

fn floats(w: &mut BytesMut, values: &[f32]) {
    values.iter().for_each(|&v| w.write_f32(v));
}

impl ShapeData {
    fn encode(&self, w: &mut BytesMut) {
        let index = match self {
            Self::Last => 0,
            Self::Arrow { .. } => 1,
            Self::Text { .. } => 2,
            Self::Box(_) => 3,
            Self::Line(_) => 4,
            Self::Sphere(_) => 5,
            Self::Cylinder { .. } => 6,
            Self::Pyramid { .. } => 7,
            Self::Ellipsoid { .. } => 8,
            Self::Cone { .. } => 9,
        };
        w.write_var_u32(index);
        match self {
            Self::Last => {}
            Self::Arrow { end, head_length, head_radius, segments } => {
                optional(w, *end, |w, v| floats(w, &v));
                optional(w, *head_length, |w, v| w.write_f32(v));
                optional(w, *head_radius, |w, v| w.write_f32(v));
                optional(w, *segments, |w, v| w.write_u8(v));
            }
            Self::Text {
                text,
                use_rotation,
                background,
                line_gap,
                depth_test,
                backface,
                text_backface,
            } => {
                w.write_string(text);
                w.write_bool(*use_rotation);
                optional(w, *background, |w, v| w.write_u32_le(v));
                w.write_f32(*line_gap);
                w.write_bool(*depth_test);
                w.write_bool(*backface);
                w.write_bool(*text_backface);
            }
            Self::Box(v) | Self::Line(v) => floats(w, v),
            Self::Sphere(segments) => w.write_u8(*segments),
            Self::Cylinder { radius_x, radius_z, height, segments } => {
                floats(w, radius_x);
                floats(w, radius_z);
                w.write_f32(*height);
                w.write_u8(*segments);
            }
            Self::Pyramid { width, depth, height } => {
                w.write_f32(*width);
                optional(w, *depth, |w, v| w.write_f32(v));
                w.write_f32(*height);
            }
            Self::Ellipsoid { radii, segments } => {
                floats(w, radii);
                w.write_u8(*segments);
            }
            Self::Cone { radii, height, segments } => {
                floats(w, radii);
                w.write_f32(*height);
                w.write_u8(*segments);
            }
        }
    }
}

impl Wire for PrimitiveShapesPacket {
    fn decode(_: &mut Reader) -> Result<Self> {
        Err(crate::error::Error::EncodeOnly(Self::NAME))
    }

    fn encode(&self, w: &mut BytesMut) {
        w.write_var_u32(self.shapes.len() as u32);
        for shape in &self.shapes {
            w.write_var_u64(shape.network_id);
            optional(w, shape.kind, |w, v| w.write_u8(v));
            optional(w, shape.location, |w, v| floats(w, &v));
            optional(w, shape.scale, |w, v| w.write_f32(v));
            optional(w, shape.rotation, |w, v| floats(w, &v));
            optional(w, shape.total_time_left, |w, v| w.write_f32(v));
            optional(w, shape.max_render_distance, |w, v| w.write_f32(v));
            optional(w, shape.colour, |w, v| w.write_u32_le(v));
            optional(w, shape.dimension, |w, v| w.write_var_i32(v));
            optional(w, shape.attached_to, |w, v| w.write_var_i64(v));
            shape.data.encode(w);
        }
    }
}

impl Packet for PrimitiveShapesPacket {
    const ID: u32 = 328;
    const NAME: &'static str = "PrimitiveShapesPacket";
}

/// The aim assist categories and presets a client knows, as Helix's
/// `camera_aim_assist_presets.go` and `camera.go` write them.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CameraAimAssistPresetsPacket {
    pub categories: Vec<AimAssistCategory>,
    pub presets: Vec<AimAssistPreset>,
    /// [`Self::SET`] replaces what the client has; [`Self::ADD`] adds to it.
    pub operation: u8,
}

impl CameraAimAssistPresetsPacket {
    pub const SET: u8 = 0;
    pub const ADD: u8 = 1;
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct AimAssistCategory {
    pub name: Bytes,
    pub entities: Vec<(Bytes, i32)>,
    pub blocks: Vec<(Bytes, i32)>,
    pub block_tags: Vec<(Bytes, i32)>,
    pub entity_families: Vec<(Bytes, i32)>,
    pub entity_default: Option<i32>,
    pub block_default: Option<i32>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct AimAssistPreset {
    pub identifier: Bytes,
    pub block_exclusions: Vec<Bytes>,
    pub entity_exclusions: Vec<Bytes>,
    pub block_tag_exclusions: Vec<Bytes>,
    pub entity_family_exclusions: Vec<Bytes>,
    pub liquid_targets: Vec<Bytes>,
    /// Each item's category.
    pub item_settings: Vec<(Bytes, Bytes)>,
    pub default_item_settings: Option<Bytes>,
    pub hand_settings: Option<Bytes>,
}

fn strings(w: &mut BytesMut, list: &[Bytes]) {
    w.write_var_u32(list.len() as u32);
    list.iter().for_each(|text| w.write_string(text));
}

fn priorities(w: &mut BytesMut, list: &[(Bytes, i32)]) {
    w.write_var_u32(list.len() as u32);
    for (name, priority) in list {
        w.write_string(name);
        w.write_i32_le(*priority);
    }
}

impl Wire for CameraAimAssistPresetsPacket {
    fn decode(_: &mut Reader) -> Result<Self> {
        Err(crate::error::Error::EncodeOnly(Self::NAME))
    }

    fn encode(&self, w: &mut BytesMut) {
        w.write_var_u32(self.categories.len() as u32);
        for category in &self.categories {
            w.write_string(&category.name);
            priorities(w, &category.entities);
            priorities(w, &category.blocks);
            priorities(w, &category.block_tags);
            priorities(w, &category.entity_families);
            optional(w, category.entity_default, |w, v| w.write_i32_le(v));
            optional(w, category.block_default, |w, v| w.write_i32_le(v));
        }
        w.write_var_u32(self.presets.len() as u32);
        for preset in &self.presets {
            w.write_string(&preset.identifier);
            strings(w, &preset.block_exclusions);
            strings(w, &preset.entity_exclusions);
            strings(w, &preset.block_tag_exclusions);
            strings(w, &preset.entity_family_exclusions);
            strings(w, &preset.liquid_targets);
            w.write_var_u32(preset.item_settings.len() as u32);
            for (item, category) in &preset.item_settings {
                w.write_string(item);
                w.write_string(category);
            }
            w.write_bool(preset.default_item_settings.is_some());
            if let Some(text) = &preset.default_item_settings {
                w.write_string(text);
            }
            w.write_bool(preset.hand_settings.is_some());
            if let Some(text) = &preset.hand_settings {
                w.write_string(text);
            }
        }
        w.write_u8(self.operation);
    }
}

impl Packet for CameraAimAssistPresetsPacket {
    const ID: u32 = 320;
    const NAME: &'static str = "CameraAimAssistPresetsPacket";
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shape_goes_with_its_options_and_data() {
        let shape = PrimitiveShape {
            network_id: 3,
            kind: Some(PrimitiveShape::BOX),
            colour: Some(0xFF00_FF00),
            data: ShapeData::Box([1.0, 2.0, 3.0]),
            ..Default::default()
        };
        let mut w = BytesMut::new();
        PrimitiveShapesPacket { shapes: vec![shape] }.encode(&mut w);
        let mut expected = vec![1, 3, 1, 1, 0, 0, 0, 0, 0, 1, 0x00, 0xFF, 0x00, 0xFF, 0, 0, 3];
        for v in [1.0f32, 2.0, 3.0] {
            expected.extend_from_slice(&v.to_le_bytes());
        }
        assert_eq!(&w[..], &expected[..]);
    }

    #[test]
    fn hud_elements_go_as_varints() {
        let packet = HudPacket { elements: vec![4, 12], visibility: 0 };
        let mut w = BytesMut::new();
        packet.encode(&mut w);
        assert_eq!(&w[..], &[2, 8, 24, 0]);
        assert_eq!(HudPacket::decode(&mut Reader::new(w.freeze())).unwrap(), packet);
    }

    #[test]
    fn a_sound_round_trips_at_an_eighth_of_a_block() {
        let sound = PlaySoundPacket {
            name: Bytes::from_static(b"random.levelup"),
            position: [1.5, -60.125, 3.0],
            volume: 1.0,
            pitch: 0.5,
            ..PlaySoundPacket::default()
        };
        let mut out = BytesMut::new();
        sound.encode(&mut out);
        let tail = &out[out.len() - 4..];
        assert_eq!(tail, [0, 0, 0, 0], "played once: no loops, range bypass, handle or offset");
        let back = PlaySoundPacket::decode(&mut Reader::new(out.freeze())).unwrap();
        assert_eq!(back, sound);
    }

    // BDS's correction of a steered boat (probe airboat/bds-air): type 1, an angular velocity.
    #[test]
    fn a_vehicle_correction_round_trips() {
        let correction = CorrectVehicleMovePredictionPacket {
            position: [6.7, -50.6642, 5.7],
            delta: [0.0, -0.077616, 0.0],
            rotation: [0.0, 90.0],
            angular_velocity: 0.0,
            on_ground: false,
            tick: 112,
        };
        let mut out = BytesMut::new();
        correction.encode(&mut out);
        assert_eq!((out[0], out[33], out.len()), (1, 1, 40), "a vehicle's, its turn set");
        let back = CorrectVehicleMovePredictionPacket::decode(&mut Reader::new(out.freeze()));
        assert_eq!(back.unwrap(), correction);
    }

    #[test]
    fn a_move_correction_and_a_sound_stop_round_trip() {
        let correction = CorrectPlayerMovePredictionPacket {
            position: [1.5, -58.38, 3.0],
            delta: [0.1, -0.08, 0.0],
            pitch: 10.0,
            yaw: -90.0,
            on_ground: true,
            tick: 300,
        };
        let mut out = BytesMut::new();
        correction.encode(&mut out);
        assert_eq!(out[0], 0, "the player's prediction");
        let back = CorrectPlayerMovePredictionPacket::decode(&mut Reader::new(out.freeze()));
        assert_eq!(back.unwrap(), correction);
        let stop = UpdateSoundDataPacket { handle: 7, update: SoundUpdate::Stop };
        let mut out = BytesMut::new();
        stop.encode(&mut out);
        assert_eq!(&out[8..], [0, 0], "Stop's variant index, then its type");
        assert_eq!(UpdateSoundDataPacket::decode(&mut Reader::new(out.freeze())).unwrap(), stop);
        let fade = UpdateSoundDataPacket { handle: 7, update: SoundUpdate::Fade { seconds: 2.0, volume: 0.5 } };
        let mut out = BytesMut::new();
        fade.encode(&mut out);
        assert_eq!(out.len(), 8 + 2 + 8, "the handle, the type twice, then two floats");
        assert_eq!(UpdateSoundDataPacket::decode(&mut Reader::new(out.freeze())).unwrap(), fade);
    }

    #[test]
    fn a_particle_round_trips_with_its_molang() {
        let particle = SpawnParticleEffectPacket {
            dimension: 0,
            actor_unique_id: -1,
            position: [1.5, 64.0, -3.25],
            name: Bytes::from_static(b"minecraft:heart_particle"),
            molang: Some(Bytes::from_static(b"[]")),
        };
        let mut out = BytesMut::new();
        particle.encode(&mut out);
        assert_eq!(&out[..2], [0, 1], "the overworld, then -1 as a zigzag varint");
        let back = SpawnParticleEffectPacket::decode(&mut Reader::new(out.freeze())).unwrap();
        assert_eq!(back, particle);
    }

    #[test]
    fn a_generic_level_event_writes_its_entries_loose() {
        let stop = LevelEventGenericPacket {
            event_id: LevelEventGenericPacket::STOP_CUSTOM_MUSIC,
            data: vec![(Bytes::from_static(b"fadeSeconds"), crate::nbt::Tag::Float(0.0))],
        };
        let mut out = BytesMut::new();
        stop.encode(&mut out);
        let mut expected = BytesMut::new();
        expected.write_var_i32(1902);
        expected.write_u8(5);
        expected.write_string(b"fadeSeconds");
        expected.write_f32(0.0);
        assert_eq!(out, expected, "no compound header or end around the entries");
    }
}

/// Moves the client's player where the server has it, keeping its own prediction going from
/// there: a piston's push, as Helix player/machine.go sends it. Prediction type 0 is the player.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CorrectPlayerMovePredictionPacket {
    pub position: [f32; 3],
    pub delta: [f32; 3],
    pub pitch: f32,
    pub yaw: f32,
    pub on_ground: bool,
    pub tick: u64,
}

impl Wire for CorrectPlayerMovePredictionPacket {
    fn decode(r: &mut Reader) -> Result<Self> {
        r.read_u8()?;
        let mut vectors = [[0.0; 3]; 2];
        for value in vectors.iter_mut().flatten() {
            *value = r.read_f32()?;
        }
        let (pitch, yaw) = (r.read_f32()?, r.read_f32()?);
        if r.read_bool()? {
            r.read_f32()?;
        }
        let on_ground = r.read_bool()?;
        let tick = r.read_var_u64()?;
        let [position, delta] = vectors;
        Ok(Self { position, delta, pitch, yaw, on_ground, tick })
    }

    fn encode(&self, w: &mut BytesMut) {
        const PLAYER: u8 = 0;
        w.write_u8(PLAYER);
        self.position.iter().chain(&self.delta).for_each(|&value| w.write_f32(value));
        w.write_f32(self.pitch);
        w.write_f32(self.yaw);
        w.write_bool(false); // no vehicle angular velocity
        w.write_bool(self.on_ground);
        w.write_var_u64(self.tick);
    }
}

/// The same packet for the vehicle the client steers, prediction type 1: the vehicle's place,
/// movement and rotation, and how fast it turns.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CorrectVehicleMovePredictionPacket {
    pub position: [f32; 3],
    pub delta: [f32; 3],
    pub rotation: [f32; 2],
    pub angular_velocity: f32,
    pub on_ground: bool,
    pub tick: u64,
}

impl Wire for CorrectVehicleMovePredictionPacket {
    fn decode(r: &mut Reader) -> Result<Self> {
        r.read_u8()?;
        let mut values = [0.0; 8];
        for value in &mut values {
            *value = r.read_f32()?;
        }
        let angular_velocity = if r.read_bool()? { r.read_f32()? } else { 0.0 };
        let on_ground = r.read_bool()?;
        let tick = r.read_var_u64()?;
        let [x, y, z, dx, dy, dz, pitch, yaw] = values;
        Ok(Self {
            position: [x, y, z],
            delta: [dx, dy, dz],
            rotation: [pitch, yaw],
            angular_velocity,
            on_ground,
            tick,
        })
    }

    fn encode(&self, w: &mut BytesMut) {
        const VEHICLE: u8 = 1;
        w.write_u8(VEHICLE);
        let values = self.position.iter().chain(&self.delta).chain(&self.rotation);
        values.for_each(|&value| w.write_f32(value));
        w.write_bool(true);
        w.write_f32(self.angular_velocity);
        w.write_bool(self.on_ground);
        w.write_var_u64(self.tick);
    }
}

impl Packet for CorrectVehicleMovePredictionPacket {
    const ID: u32 = 161;
    const NAME: &'static str = "CorrectVehicleMovePredictionPacket";
}

impl Packet for CorrectPlayerMovePredictionPacket {
    const ID: u32 = 161;
    const NAME: &'static str = "CorrectPlayerMovePredictionPacket";
}
