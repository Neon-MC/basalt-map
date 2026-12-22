//! The camera and locator bar packets the generated ones leave out, laid out as Helix's
//! `camera.go`, `camera_instruction.go`, `camera_presets.go` and `waypoint.go` write them.

use bytes::{BufMut, Bytes, BytesMut};

use crate::codec::{Reader, Wire, WriteExt};
use crate::error::{Error, Result};
use crate::packet::Packet;

fn optional<T>(w: &mut BytesMut, value: &Option<T>, write: impl FnOnce(&mut BytesMut, &T)) {
    w.write_bool(value.is_some());
    if let Some(value) = value {
        write(w, value);
    }
}

fn floats(w: &mut BytesMut, values: &[f32]) {
    values.iter().for_each(|&v| w.write_f32(v));
}

fn f32_of(w: &mut BytesMut, v: &f32) {
    w.write_f32(*v);
}

fn bool_of(w: &mut BytesMut, v: &bool) {
    w.write_bool(*v);
}

/// One camera preset as a client is told it: the fields its JSON sets, the rest unset.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CameraPreset {
    pub name: Bytes,
    pub parent: Bytes,
    pub position: [Option<f32>; 3],
    pub rotation: [Option<f32>; 2],
    pub rotation_speed: Option<f32>,
    pub snap_to_target: Option<bool>,
    pub horizontal_rotation_limit: Option<[f32; 2]>,
    pub vertical_rotation_limit: Option<[f32; 2]>,
    pub continue_targeting: Option<bool>,
    pub tracking_radius: Option<f32>,
    pub view_offset: Option<[f32; 2]>,
    pub entity_offset: Option<[f32; 3]>,
    pub radius: Option<f32>,
    pub min_yaw_limit: Option<f32>,
    pub max_yaw_limit: Option<f32>,
    pub audio_listener: Option<u8>,
    pub player_effects: Option<bool>,
    /// The preset, target mode, view angle and distance of the camera's aim assist.
    pub aim_assist: Option<(Option<Bytes>, Option<u8>, Option<[f32; 2]>, Option<f32>)>,
    pub control_scheme: Option<u8>,
    pub inherit_rotation: bool,
    pub starting_rotation: Option<[f32; 2]>,
}

impl CameraPreset {
    fn encode(&self, w: &mut BytesMut) {
        w.write_string(&self.name);
        w.write_string(&self.parent);
        self.position.iter().for_each(|v| optional(w, v, f32_of));
        self.rotation.iter().for_each(|v| optional(w, v, f32_of));
        optional(w, &self.rotation_speed, f32_of);
        optional(w, &self.snap_to_target, bool_of);
        optional(w, &self.horizontal_rotation_limit, |w, v| floats(w, v));
        optional(w, &self.vertical_rotation_limit, |w, v| floats(w, v));
        optional(w, &self.continue_targeting, bool_of);
        optional(w, &self.tracking_radius, f32_of);
        optional(w, &self.view_offset, |w, v| floats(w, v));
        optional(w, &self.entity_offset, |w, v| floats(w, v));
        optional(w, &self.radius, f32_of);
        optional(w, &self.min_yaw_limit, f32_of);
        optional(w, &self.max_yaw_limit, f32_of);
        optional(w, &self.audio_listener, |w, v| w.write_u8(*v));
        optional(w, &self.player_effects, bool_of);
        optional(w, &self.aim_assist, |w, (preset, mode, angle, distance)| {
            optional(w, preset, |w, v| w.write_string(v));
            optional(w, mode, |w, v| w.write_u8(*v));
            optional(w, angle, |w, v| floats(w, v));
            optional(w, distance, f32_of);
        });
        optional(w, &self.control_scheme, |w, v| w.write_u8(*v));
        w.write_bool(self.inherit_rotation);
        optional(w, &self.starting_rotation, |w, v| floats(w, v));
    }
}

/// Every camera preset there is, sent as a player joins.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CameraPresetsPacket {
    pub presets: Vec<CameraPreset>,
}

impl Wire for CameraPresetsPacket {
    fn decode(_: &mut Reader) -> Result<Self> {
        Err(Error::EncodeOnly(Self::NAME))
    }

    fn encode(&self, w: &mut BytesMut) {
        w.write_var_u32(self.presets.len() as u32);
        self.presets.iter().for_each(|preset| preset.encode(w));
    }
}

impl Packet for CameraPresetsPacket {
    const ID: u32 = 198;
    const NAME: &'static str = "CameraPresetsPacket";
}

/// A preset to switch the camera to, by its index in [`CameraPresetsPacket`].
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CameraSet {
    pub preset: u32,
    /// The easing type's index and the ease's length in seconds.
    pub ease: Option<(u8, f32)>,
    pub position: Option<[f32; 3]>,
    pub rotation: Option<[f32; 2]>,
    pub facing: Option<[f32; 3]>,
    pub view_offset: Option<[f32; 2]>,
    pub entity_offset: Option<[f32; 3]>,
    pub default: Option<bool>,
    pub ignore_starting_values: bool,
}

/// A fade to a colour: in, hold and out seconds, and the colour's red, green and blue.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CameraFade {
    pub times: Option<[f32; 3]>,
    pub colour: Option<[f32; 3]>,
}

/// A field of view to ease to, or the usual one again with `clear`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CameraFov {
    pub fov: f32,
    pub ease_time: f32,
    /// The easing type as the client names it, `in_out_sine`.
    pub ease_type: Bytes,
    pub clear: bool,
}

/// A key frame of a spline: its value, time, and easing name.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SplineKey<T> {
    pub value: T,
    pub time: f32,
    pub easing: Bytes,
}

/// A camera flight along control points.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CameraSpline {
    pub total_time: f32,
    /// 0 for Catmull-Rom, 1 for linear.
    pub kind: u8,
    pub curve: Vec<[f32; 3]>,
    pub progress: Vec<SplineKey<f32>>,
    pub rotation: Vec<SplineKey<[f32; 3]>>,
    pub identifier: Bytes,
    pub from_json: bool,
}

/// What a script asks of a player's camera, each part sent only when set.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CameraInstructionPacket {
    pub set: Option<CameraSet>,
    pub clear: Option<bool>,
    pub fade: Option<CameraFade>,
    /// The offset from the target's centre and its unique id.
    pub target: Option<(Option<[f32; 3]>, i64)>,
    pub remove_target: Option<bool>,
    pub fov: Option<CameraFov>,
    pub spline: Option<CameraSpline>,
    pub attach_to: Option<i64>,
    pub detach: Option<bool>,
}

impl Wire for CameraInstructionPacket {
    fn decode(_: &mut Reader) -> Result<Self> {
        Err(Error::EncodeOnly(Self::NAME))
    }

    fn encode(&self, w: &mut BytesMut) {
        optional(w, &self.set, |w, set| {
            w.write_u32_le(set.preset);
            optional(w, &set.ease, |w, (kind, time)| {
                w.write_u8(*kind);
                w.write_f32(*time);
            });
            optional(w, &set.position, |w, v| floats(w, v));
            optional(w, &set.rotation, |w, v| floats(w, v));
            optional(w, &set.facing, |w, v| floats(w, v));
            optional(w, &set.view_offset, |w, v| floats(w, v));
            optional(w, &set.entity_offset, |w, v| floats(w, v));
            optional(w, &set.default, bool_of);
            w.write_bool(set.ignore_starting_values);
        });
        optional(w, &self.clear, bool_of);
        optional(w, &self.fade, |w, fade| {
            optional(w, &fade.times, |w, v| floats(w, v));
            optional(w, &fade.colour, |w, v| floats(w, v));
        });
        optional(w, &self.target, |w, (offset, target)| {
            optional(w, offset, |w, v| floats(w, v));
            w.write_i64_le(*target);
        });
        optional(w, &self.remove_target, bool_of);
        optional(w, &self.fov, |w, fov| {
            w.write_f32(fov.fov);
            w.write_f32(fov.ease_time);
            w.write_string(&fov.ease_type);
            w.write_bool(fov.clear);
        });
        optional(w, &self.spline, |w, spline| {
            w.write_f32(spline.total_time);
            w.write_u8(spline.kind);
            w.write_var_u32(spline.curve.len() as u32);
            spline.curve.iter().for_each(|point| floats(w, point));
            w.write_var_u32(spline.progress.len() as u32);
            for key in &spline.progress {
                w.write_f32(key.value);
                w.write_f32(key.time);
                w.write_string(&key.easing);
            }
            w.write_var_u32(spline.rotation.len() as u32);
            for key in &spline.rotation {
                floats(w, &key.value);
                w.write_f32(key.time);
                w.write_string(&key.easing);
            }
            w.write_string(&spline.identifier);
            w.write_bool(spline.from_json);
        });
        optional(w, &self.attach_to, |w, v| w.write_i64_le(*v));
        optional(w, &self.detach, bool_of);
    }
}

impl Packet for CameraInstructionPacket {
    const ID: u32 = 300;
    const NAME: &'static str = "CameraInstructionPacket";
}

/// The camera splines a pack defines, none in vanilla, sent as a player joins.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CameraSplinePacket {
    pub splines: Vec<Bytes>,
}

impl Wire for CameraSplinePacket {
    fn decode(_: &mut Reader) -> Result<Self> {
        Err(Error::EncodeOnly(Self::NAME))
    }

    fn encode(&self, w: &mut BytesMut) {
        w.write_var_u32(self.splines.len() as u32);
        self.splines.iter().for_each(|spline| w.put_slice(spline));
    }
}

impl Packet for CameraSplinePacket {
    const ID: u32 = 338;
    const NAME: &'static str = "CameraSplinePacket";
}

/// A waypoint's changes, each sent only when its bit is in `flags`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Waypoint {
    pub flags: u32,
    pub visible: Option<bool>,
    /// The position and dimension.
    pub position: Option<([f32; 3], i32)>,
    pub texture: Option<Bytes>,
    pub icon_size: Option<[f32; 2]>,
    /// ARGB.
    pub colour: Option<i32>,
    pub client_position: Option<bool>,
    pub actor: Option<i64>,
}

impl Waypoint {
    /// BDS's update bits, as its LocatorBar packets carry them.
    pub const POSITION: u32 = 1;
    pub const VISIBLE: u32 = 2;
    pub const TEXTURE: u32 = 4;
    pub const ICON_SIZE: u32 = 8;
    pub const COLOUR: u32 = 16;
    pub const CLIENT_POSITION: u32 = 32;
    pub const ALL: u32 = 63;
}

/// One waypoint added, removed or changed on the locator bar, under its handle.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LocatorBarEntry {
    pub handle: [u8; 16],
    pub waypoint: Waypoint,
    pub action: u8,
}

impl LocatorBarEntry {
    pub const ADD: u8 = 1;
    pub const REMOVE: u8 = 2;
    pub const UPDATE: u8 = 3;
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct LocatorBarPacket {
    pub entries: Vec<LocatorBarEntry>,
}

impl Wire for LocatorBarPacket {
    fn decode(_: &mut Reader) -> Result<Self> {
        Err(Error::EncodeOnly(Self::NAME))
    }

    fn encode(&self, w: &mut BytesMut) {
        w.write_var_u32(self.entries.len() as u32);
        for entry in &self.entries {
            w.put_slice(&entry.handle);
            let point = &entry.waypoint;
            w.write_u32_le(point.flags);
            optional(w, &point.visible, bool_of);
            optional(w, &point.position, |w, (at, dimension)| {
                floats(w, at);
                w.write_var_i32(*dimension);
            });
            optional(w, &point.texture, |w, v| w.write_string(v));
            optional(w, &point.icon_size, |w, v| floats(w, v));
            optional(w, &point.colour, |w, v| w.write_i32_le(*v));
            optional(w, &point.client_position, bool_of);
            optional(w, &point.actor, |w, v| w.write_var_i64(*v));
            w.write_u8(entry.action);
        }
    }
}

impl Packet for LocatorBarPacket {
    const ID: u32 = 341;
    const NAME: &'static str = "LocatorBarPacket";
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(packet: &impl Wire) -> Vec<u8> {
        let mut w = BytesMut::new();
        packet.encode(&mut w);
        w.to_vec()
    }

    #[test]
    fn a_plain_preset_switch_is_its_index_and_unset_flags() {
        let set = CameraSet { preset: 3, ..Default::default() };
        let packet = CameraInstructionPacket { set: Some(set), ..Default::default() };
        let mut want = vec![1, 3, 0, 0, 0];
        want.extend([0; 7]);
        want.push(0);
        want.extend([0; 8]);
        assert_eq!(bytes(&packet), want);
    }

    #[test]
    fn a_removed_waypoint_is_its_handle_and_no_fields() {
        let entry = LocatorBarEntry {
            handle: [7; 16],
            action: LocatorBarEntry::REMOVE,
            ..Default::default()
        };
        let mut want = vec![1];
        want.extend([7; 16]);
        want.extend([0, 0, 0, 0]);
        want.extend([0; 7]);
        want.push(2);
        assert_eq!(bytes(&LocatorBarPacket { entries: vec![entry] }), want);
    }
}
