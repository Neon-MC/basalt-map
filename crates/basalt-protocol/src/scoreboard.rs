//! The scoreboard's scores, which the generated packets leave to hand: SetScorePacket's entries
//! carry who they belong to only when they're set, laid out as the Go protocol library's
//! `set_score.go` and `scoreboard.go` write them: each entry names its own kind, so the packet
//! has no action of its own.

use bytes::{Bytes, BytesMut};

use crate::codec::{Reader, Wire, WriteExt};
use crate::error::{Error, Result};
use crate::packet::Packet;

/// Each entry's kind, written first as a varint and again as its name.
const KINDS: [&[u8]; 4] = [b"remove", b"changeplayer", b"changeentity", b"changefakeplayer"];

/// Who a score belongs to: a player or entity by unique id, or a fake player by name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScoreIdentity {
    Player(i64),
    Entity(i64),
    FakePlayer(Bytes),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScoreEntry {
    /// The participant's scoreboard id.
    pub id: i64,
    pub objective: Bytes,
    pub score: i32,
    /// Left out when the score is being removed.
    pub identity: Option<ScoreIdentity>,
}

/// Sets scores, or with `remove` takes them off their objectives.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SetScorePacket {
    pub remove: bool,
    pub entries: Vec<ScoreEntry>,
}

impl Wire for SetScorePacket {
    fn decode(r: &mut Reader) -> Result<Self> {
        let count = r.read_var_u32()? as usize;
        let mut remove = false;
        let entries = r.read_vec(count, |r| {
            let kind = r.read_var_u32()?;
            if kind as usize >= KINDS.len() {
                return Err(Error::Invalid("scoreboard entry kind"));
            }
            r.read_string()?;
            let id = r.read_var_i64()?;
            if kind == 0 {
                remove = true;
                let objective = if r.read_bool()? { r.read_string()? } else { Bytes::new() };
                return Ok(ScoreEntry { id, objective, score: 0, identity: None });
            }
            let objective = r.read_string()?;
            let score = r.read_i32_le()?;
            let identity = match kind {
                1 => ScoreIdentity::Player(r.read_var_i64()?),
                2 => ScoreIdentity::Entity(r.read_var_i64()?),
                _ => ScoreIdentity::FakePlayer(r.read_string()?),
            };
            Ok(ScoreEntry { id, objective, score, identity: Some(identity) })
        })?;
        Ok(Self { remove, entries })
    }

    fn encode(&self, w: &mut BytesMut) {
        w.write_var_u32(self.entries.len() as u32);
        for entry in &self.entries {
            let kind = match (&entry.identity, self.remove) {
                (_, true) => 0,
                (Some(ScoreIdentity::Player(_)), _) => 1,
                (Some(ScoreIdentity::Entity(_)), _) => 2,
                _ => 3,
            };
            w.write_var_u32(kind as u32);
            w.write_string(KINDS[kind]);
            w.write_var_i64(entry.id);
            if self.remove {
                w.write_bool(true);
                w.write_string(&entry.objective);
                continue;
            }
            w.write_string(&entry.objective);
            w.write_i32_le(entry.score);
            match &entry.identity {
                Some(ScoreIdentity::Player(id) | ScoreIdentity::Entity(id)) => w.write_var_i64(*id),
                Some(ScoreIdentity::FakePlayer(name)) => w.write_string(name),
                None => w.write_string(b""),
            }
        }
    }
}

impl Packet for SetScorePacket {
    const ID: u32 = 108;
    const NAME: &'static str = "SetScorePacket";
}

/// Ties scoreboard ids to players' unique ids, or with `clear` unties them: what BDS sends when
/// a player joins by the name a fake player holds scores under.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SetScoreboardIdentityPacket {
    pub clear: bool,
    /// Each scoreboard id and, unless clearing, the unique id it's now.
    pub entries: Vec<(i64, Option<i64>)>,
}

impl Wire for SetScoreboardIdentityPacket {
    fn decode(r: &mut Reader) -> Result<Self> {
        let clear = match r.read_u8()? {
            0 => false,
            1 => true,
            _ => return Err(Error::Invalid("scoreboard identity action")),
        };
        let count = r.read_var_u32()? as usize;
        let entries = r.read_vec(count, |r| {
            let id = r.read_var_i64()?;
            let unique_id = if r.read_bool()? { Some(r.read_var_i64()?) } else { None };
            Ok((id, unique_id))
        })?;
        Ok(Self { clear, entries })
    }

    fn encode(&self, w: &mut BytesMut) {
        w.write_u8(u8::from(self.clear));
        w.write_var_u32(self.entries.len() as u32);
        for (id, unique_id) in &self.entries {
            w.write_var_i64(*id);
            w.write_bool(unique_id.is_some());
            if let Some(unique_id) = unique_id {
                w.write_var_i64(*unique_id);
            }
        }
    }
}

impl Packet for SetScoreboardIdentityPacket {
    const ID: u32 = 112;
    const NAME: &'static str = "SetScoreboardIdentityPacket";
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_identity_ties_a_scoreboard_id_to_a_player() {
        let packet = SetScoreboardIdentityPacket { clear: false, entries: vec![(3, Some(-77))] };
        let mut out = BytesMut::new();
        packet.encode(&mut out);
        assert_eq!(&out[..], &[0, 1, 6, 1, 153, 1]);
        let back = SetScoreboardIdentityPacket::decode(&mut Reader::new(out.freeze())).unwrap();
        assert_eq!(back, packet);
    }

    fn round_trip(packet: &SetScorePacket) -> SetScorePacket {
        let mut out = BytesMut::new();
        packet.encode(&mut out);
        SetScorePacket::decode(&mut Reader::new(out.freeze())).unwrap()
    }

    #[test]
    fn set_scores_name_their_owner_and_removed_ones_do_not() {
        let entry = |id, identity| ScoreEntry {
            id,
            objective: Bytes::from_static(b"kills"),
            score: -3,
            identity,
        };
        let set = SetScorePacket {
            remove: false,
            entries: vec![
                entry(1, Some(ScoreIdentity::Player(-77))),
                entry(2, Some(ScoreIdentity::FakePlayer(Bytes::from_static(b"Bob")))),
            ],
        };
        assert_eq!(round_trip(&set), set);
        // No action byte: each entry opens with its kind, then the kind's name.
        let mut out = BytesMut::new();
        set.encode(&mut out);
        assert_eq!(&out[..3], &[2, 1, 12]);
        assert_eq!(&out[3..15], b"changeplayer");
        let removed = SetScorePacket {
            remove: true,
            entries: vec![ScoreEntry { score: 0, ..entry(1, None) }],
        };
        assert_eq!(round_trip(&removed), removed);
    }
}
