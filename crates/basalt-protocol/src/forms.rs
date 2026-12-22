//! Form replies and the data-driven UI packets. Written by hand from Helix's protocol for
//! 1.26.60.

use bytes::{Bytes, BytesMut};

use crate::codec::{Reader, Wire, WriteExt};
use crate::error::{Error, Result};
use crate::packet::Packet;

/// How deep a data store value may nest before it is refused.
const MAX_VALUE_DEPTH: u32 = 32;

/// The client's answer to a form: JSON when submitted, a reason when not.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ModalFormResponsePacket {
    pub form_id: u32,
    pub response: Option<Bytes>,
    pub cancel_reason: Option<u8>,
}

pub mod cancel_reason {
    pub const USER_CLOSED: u8 = 0;
    pub const USER_BUSY: u8 = 1;
}

impl Wire for ModalFormResponsePacket {
    fn decode(r: &mut Reader) -> Result<Self> {
        let form_id = r.read_var_u32()?;
        let response = if r.read_bool()? { Some(r.read_string()?) } else { None };
        let cancel_reason = if r.read_bool()? { Some(r.read_u8()?) } else { None };
        Ok(Self { form_id, response, cancel_reason })
    }

    fn encode(&self, w: &mut BytesMut) {
        w.write_var_u32(self.form_id);
        w.write_bool(self.response.is_some());
        if let Some(response) = &self.response {
            w.write_string(response);
        }
        w.write_bool(self.cancel_reason.is_some());
        if let Some(reason) = self.cancel_reason {
            w.write_u8(reason);
        }
    }
}

impl Packet for ModalFormResponsePacket {
    const ID: u32 = 101;
    const NAME: &'static str = "ModalFormResponsePacket";
}

/// A value a data store holds. Maps keep the order they were written in.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum DataStoreValue {
    #[default]
    None,
    Bool(bool),
    Int64(i64),
    Double(f64),
    String(Bytes),
    List(Vec<DataStoreValue>),
    Map(Vec<(Bytes, DataStoreValue)>),
}

impl DataStoreValue {
    /// The scalars under this value, each named by `name` and the map keys and list indexes
    /// down to it (`name.key[2].inner`). Nothing and anything nested deeper than the limit
    /// has no variable.
    pub fn flatten(&self, name: &str) -> Vec<(String, DataStoreData)> {
        let mut out = Vec::new();
        self.flatten_into(name, 0, &mut out);
        out
    }

    fn flatten_into(&self, name: &str, depth: u32, out: &mut Vec<(String, DataStoreData)>) {
        if depth > MAX_VALUE_DEPTH {
            return;
        }
        match self {
            Self::None => {}
            Self::Bool(value) => out.push((name.to_string(), DataStoreData::Bool(*value))),
            Self::Int64(value) => {
                out.push((name.to_string(), DataStoreData::Double(*value as f64)))
            }
            Self::Double(value) => out.push((name.to_string(), DataStoreData::Double(*value))),
            Self::String(value) => {
                out.push((name.to_string(), DataStoreData::String(value.clone())))
            }
            Self::List(values) => {
                for (at, value) in values.iter().enumerate() {
                    value.flatten_into(&format!("{name}[{at}]"), depth + 1, out);
                }
            }
            Self::Map(entries) => {
                for (key, value) in entries {
                    let key = String::from_utf8_lossy(key);
                    let child = match key.bytes().all(|b| b.is_ascii_digit()) {
                        true => format!("{name}[{key}]"),
                        false => format!("{name}.{key}"),
                    };
                    value.flatten_into(&child, depth + 1, out);
                }
            }
        }
    }
}

/// What a single path is set to. Numbers always travel as doubles.
#[derive(Debug, Clone, PartialEq)]
pub enum DataStoreData {
    Double(f64),
    Bool(bool),
    String(Bytes),
}

/// One variable set to a new value, as 1.26.70 keeps them: flat, by name.
#[derive(Debug, Clone, PartialEq)]
pub struct DataStoreUpdate {
    pub variable: Bytes,
    pub data: DataStoreData,
    pub update_count: u32,
}

impl DataStoreData {
    fn read(r: &mut Reader) -> Result<Self> {
        Ok(match r.read_var_u32()? {
            0 => Self::Double(r.read_f64()?),
            1 => Self::Bool(r.read_bool()?),
            2 => Self::String(r.read_string()?),
            _ => return Err(Error::Invalid("data store control type")),
        })
    }

    fn write(&self, w: &mut BytesMut) {
        match self {
            Self::Double(value) => {
                w.write_var_u32(0);
                w.write_f64(*value);
            }
            Self::Bool(value) => {
                w.write_var_u32(1);
                w.write_bool(*value);
            }
            Self::String(value) => {
                w.write_var_u32(2);
                w.write_string(value);
            }
        }
    }
}

impl Wire for DataStoreUpdate {
    fn decode(r: &mut Reader) -> Result<Self> {
        let variable = r.read_string()?;
        let data = DataStoreData::read(r)?;
        Ok(Self { variable, data, update_count: r.read_u32_le()? })
    }

    fn encode(&self, w: &mut BytesMut) {
        w.write_string(&self.variable);
        self.data.write(w);
        w.write_u32_le(self.update_count);
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum DataStoreChange {
    Update(DataStoreUpdate),
    /// A variable replaced.
    Change {
        variable: Bytes,
        update_count: u32,
        value: DataStoreData,
    },
    Removal {
        variable: Bytes,
    },
}

impl Wire for DataStoreChange {
    fn decode(r: &mut Reader) -> Result<Self> {
        Ok(match r.read_var_u32()? {
            0 => Self::Update(DataStoreUpdate::decode(r)?),
            1 => Self::Change {
                variable: r.read_string()?,
                update_count: r.read_u32_le()?,
                value: DataStoreData::read(r)?,
            },
            2 => Self::Removal { variable: r.read_string()? },
            _ => return Err(Error::Invalid("data store change type")),
        })
    }

    fn encode(&self, w: &mut BytesMut) {
        match self {
            Self::Update(update) => {
                w.write_var_u32(0);
                update.encode(w);
            }
            Self::Change { variable, update_count, value } => {
                w.write_var_u32(1);
                w.write_string(variable);
                w.write_u32_le(*update_count);
                value.write(w);
            }
            Self::Removal { variable } => {
                w.write_var_u32(2);
                w.write_string(variable);
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ClientboundDataStorePacket {
    pub changes: Vec<DataStoreChange>,
}

impl Wire for ClientboundDataStorePacket {
    fn decode(r: &mut Reader) -> Result<Self> {
        let count = r.read_var_u32()? as usize;
        Ok(Self { changes: r.read_vec(count, DataStoreChange::decode)? })
    }

    fn encode(&self, w: &mut BytesMut) {
        w.write_var_u32(self.changes.len() as u32);
        self.changes.iter().for_each(|change| change.encode(w));
    }
}

impl Packet for ClientboundDataStorePacket {
    const ID: u32 = 330;
    const NAME: &'static str = "ClientboundDataStorePacket";
}

/// The client changing one path, such as a toggle flipped or a button pressed.
#[derive(Debug, Clone, PartialEq)]
pub struct ServerboundDataStorePacket {
    pub update: DataStoreUpdate,
}

impl Wire for ServerboundDataStorePacket {
    fn decode(r: &mut Reader) -> Result<Self> {
        Ok(Self { update: DataStoreUpdate::decode(r)? })
    }

    fn encode(&self, w: &mut BytesMut) {
        self.update.encode(w);
    }
}

impl Packet for ServerboundDataStorePacket {
    const ID: u32 = 332;
    const NAME: &'static str = "ServerboundDataStorePacket";
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ClientboundDataDrivenUIShowScreenPacket {
    pub screen_id: Bytes,
    pub form_id: u32,
    pub data_instance_id: Option<u32>,
}

impl Wire for ClientboundDataDrivenUIShowScreenPacket {
    fn decode(r: &mut Reader) -> Result<Self> {
        let screen_id = r.read_string()?;
        let form_id = r.read_u32_le()?;
        let data_instance_id = if r.read_bool()? { Some(r.read_u32_le()?) } else { None };
        Ok(Self { screen_id, form_id, data_instance_id })
    }

    fn encode(&self, w: &mut BytesMut) {
        w.write_string(&self.screen_id);
        w.write_u32_le(self.form_id);
        w.write_bool(self.data_instance_id.is_some());
        if let Some(id) = self.data_instance_id {
            w.write_u32_le(id);
        }
    }
}

impl Packet for ClientboundDataDrivenUIShowScreenPacket {
    const ID: u32 = 333;
    const NAME: &'static str = "ClientboundDataDrivenUIShowScreenPacket";
}

/// Closes one screen, or every data-driven screen when `form_id` is unset.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ClientboundDataDrivenUICloseScreenPacket {
    pub form_id: Option<u32>,
}

impl Wire for ClientboundDataDrivenUICloseScreenPacket {
    fn decode(r: &mut Reader) -> Result<Self> {
        Ok(Self { form_id: if r.read_bool()? { Some(r.read_u32_le()?) } else { None } })
    }

    fn encode(&self, w: &mut BytesMut) {
        w.write_bool(self.form_id.is_some());
        if let Some(id) = self.form_id {
            w.write_u32_le(id);
        }
    }
}

impl Packet for ClientboundDataDrivenUICloseScreenPacket {
    const ID: u32 = 334;
    const NAME: &'static str = "ClientboundDataDrivenUICloseScreenPacket";
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ServerboundDataDrivenScreenClosedPacket {
    pub form_id: u32,
    /// One of [`screen_close_reason`].
    pub close_reason: Bytes,
}

pub mod screen_close_reason {
    pub const PROGRAMMATIC_CLOSE: &[u8] = b"programmaticclose";
    pub const PROGRAMMATIC_CLOSE_ALL: &[u8] = b"programmaticcloseall";
    pub const CLIENT_CANCELED: &[u8] = b"clientcanceled";
    pub const USER_BUSY: &[u8] = b"userbusy";
    pub const INVALID_FORM: &[u8] = b"invalidform";
}

impl Wire for ServerboundDataDrivenScreenClosedPacket {
    // A plain u32 and the reason, as Helix reads it (serverbound_data_driven_screen_closed.go).
    fn decode(r: &mut Reader) -> Result<Self> {
        Ok(Self { form_id: r.read_u32_le()?, close_reason: r.read_string()? })
    }

    fn encode(&self, w: &mut BytesMut) {
        w.write_u32_le(self.form_id);
        w.write_string(&self.close_reason);
    }
}

impl Packet for ServerboundDataDrivenScreenClosedPacket {
    const ID: u32 = 343;
    const NAME: &'static str = "ServerboundDataDrivenScreenClosedPacket";
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip<P: Wire + PartialEq + std::fmt::Debug>(packet: &P) -> Bytes {
        let mut w = BytesMut::new();
        packet.encode(&mut w);
        let bytes = w.freeze();
        let mut r = Reader::new(bytes.clone());
        assert_eq!(&P::decode(&mut r).unwrap(), packet);
        assert_eq!(r.remaining(), 0);
        bytes
    }

    #[test]
    fn form_response_with_data_and_with_a_reason() {
        let submitted = ModalFormResponsePacket {
            form_id: 3,
            response: Some(Bytes::from_static(b"1\n")),
            cancel_reason: None,
        };
        assert_eq!(&round_trip(&submitted)[..], [3, 1, 2, b'1', b'\n', 0]);
        let closed = ModalFormResponsePacket {
            form_id: 300,
            response: None,
            cancel_reason: Some(cancel_reason::USER_BUSY),
        };
        assert_eq!(&round_trip(&closed)[..], [0xac, 0x02, 0, 1, 1]);
    }

    #[test]
    fn a_data_store_change_is_a_flat_variable() {
        let packet = ClientboundDataStorePacket {
            changes: vec![DataStoreChange::Change {
                variable: Bytes::from_static(b"p"),
                update_count: 1,
                value: DataStoreData::Bool(true),
            }],
        };
        assert_eq!(&round_trip(&packet)[..], [1, 1, 1, b'p', 1, 0, 0, 0, 1, 1]);
    }

    #[test]
    fn a_value_flattens_into_named_scalars() {
        let value = DataStoreValue::Map(vec![(
            Bytes::from_static(b"layout"),
            DataStoreValue::List(vec![DataStoreValue::None, DataStoreValue::Int64(-2)]),
        )]);
        assert_eq!(value.flatten("p"), [("p.layout[1]".to_string(), DataStoreData::Double(-2.0))]);
    }

    #[test]
    fn data_store_updates_round_trip() {
        for data in [
            DataStoreData::Double(2.0),
            DataStoreData::Bool(true),
            DataStoreData::String(Bytes::from_static(b"hi")),
        ] {
            let update = DataStoreUpdate {
                variable: Bytes::from_static(b"custom_form_data_1.layout[0].toggled"),
                data,
                update_count: 2,
            };
            round_trip(&ServerboundDataStorePacket { update: update.clone() });
            round_trip(&ClientboundDataStorePacket {
                changes: vec![DataStoreChange::Update(update)],
            });
        }
    }

    #[test]
    fn screen_packets_round_trip() {
        let show = ClientboundDataDrivenUIShowScreenPacket {
            screen_id: Bytes::from_static(b"minecraft:custom_form"),
            form_id: 7,
            data_instance_id: Some(7),
        };
        let bytes = round_trip(&show);
        assert_eq!(&bytes[22..], [7, 0, 0, 0, 1, 7, 0, 0, 0]);
        assert_eq!(
            &round_trip(&ClientboundDataDrivenUICloseScreenPacket { form_id: None })[..],
            [0]
        );
        round_trip(&ServerboundDataDrivenScreenClosedPacket {
            form_id: 7,
            close_reason: Bytes::from_static(screen_close_reason::CLIENT_CANCELED),
        });
    }
}
