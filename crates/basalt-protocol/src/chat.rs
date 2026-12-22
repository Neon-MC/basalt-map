//! The Text packet: chat the client sends, and every kind of message the server shows. Laid out as
//! gophertunnel's at this protocol, where the type decides which fields follow.

use bytes::{Bytes, BytesMut};

use crate::codec::{Reader, Wire, WriteExt};
use crate::error::Result;
use crate::packet::Packet;

/// Values of [`TextPacket::kind`].
pub mod text_type {
    pub const RAW: u8 = 0;
    pub const CHAT: u8 = 1;
    pub const TRANSLATION: u8 = 2;
    pub const POPUP: u8 = 3;
    pub const JUKEBOX_POPUP: u8 = 4;
    pub const TIP: u8 = 5;
    pub const SYSTEM: u8 = 6;
    pub const WHISPER: u8 = 7;
    pub const ANNOUNCEMENT: u8 = 8;
}

const MESSAGE_ONLY: u8 = 0;
const AUTHORED: u8 = 1;
const WITH_PARAMETERS: u8 = 2;

/// Whether a Text packet's body, as sent, carries a source and a message: the authored message
/// category (Helix protocol's `TextCategoryAuthoredMessage`), the only body a client may send.
/// The body comes after a bool.
pub fn sent_authored(body: &[u8]) -> bool {
    body.get(1) == Some(&AUTHORED)
}

fn category(kind: u8) -> u8 {
    match kind {
        text_type::CHAT | text_type::WHISPER | text_type::ANNOUNCEMENT => AUTHORED,
        text_type::TRANSLATION | text_type::POPUP | text_type::JUKEBOX_POPUP => WITH_PARAMETERS,
        _ => MESSAGE_ONLY,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TextPacket {
    pub kind: u8,
    pub needs_translation: bool,
    /// Who said it, for chat, whispers and announcements.
    pub source: Bytes,
    pub message: Bytes,
    /// What fills a translation's `%1`, `%2` and so on.
    pub parameters: Vec<Bytes>,
    pub xuid: Bytes,
    pub platform_chat_id: Bytes,
    pub filtered: Option<Bytes>,
}

impl Wire for TextPacket {
    fn decode(r: &mut Reader) -> Result<Self> {
        let needs_translation = r.read_bool()?;
        // Read as its category says, whatever the type: Basalt's own reading. Helix lays it
        // out by type, which agrees for every body a client sends.
        let body = r.read_u8()?;
        if body > WITH_PARAMETERS {
            return Err(crate::error::Error::Invalid("text body"));
        }
        let kind = r.read_u8()?;
        let mut packet = Self { kind, needs_translation, ..Self::default() };
        match body {
            AUTHORED => {
                packet.source = r.read_string()?;
                packet.message = r.read_string()?;
            }
            WITH_PARAMETERS => {
                packet.message = r.read_string()?;
                let count = r.read_var_u32()? as usize;
                packet.parameters = r.read_vec(count, Reader::read_string)?;
                r.read_bool()?; // queued, since 1.26.70
            }
            _ => packet.message = r.read_string()?,
        }
        packet.xuid = r.read_string()?;
        packet.platform_chat_id = r.read_string()?;
        if r.read_bool()? {
            packet.filtered = Some(r.read_string()?);
        }
        Ok(packet)
    }

    fn encode(&self, w: &mut BytesMut) {
        w.write_bool(self.needs_translation);
        w.write_u8(category(self.kind));
        w.write_u8(self.kind);
        match category(self.kind) {
            AUTHORED => {
                w.write_string(&self.source);
                w.write_string(&self.message);
            }
            WITH_PARAMETERS => {
                w.write_string(&self.message);
                w.write_var_u32(self.parameters.len() as u32);
                self.parameters.iter().for_each(|parameter| w.write_string(parameter));
                w.write_bool(false); // not queued, since 1.26.70
            }
            _ => w.write_string(&self.message),
        }
        w.write_string(&self.xuid);
        w.write_string(&self.platform_chat_id);
        w.write_bool(self.filtered.is_some());
        if let Some(filtered) = &self.filtered {
            w.write_string(filtered);
        }
    }
}

impl Packet for TextPacket {
    const ID: u32 = 9;
    const NAME: &'static str = "TextPacket";
}

/// What a signed chat message carries, as a client sends it in a [`ChatPacket`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SignedChat {
    pub key_id: Bytes,
    pub sender_id: Bytes,
    pub message_id: Bytes,
    pub scan_text: Bytes,
    pub redacted_text: Bytes,
    pub author_name: Bytes,
    pub signature: Bytes,
}

/// The prefixes and postfixes a server puts round a chat line's name and text.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ChatFormatting {
    pub name_prefix: Bytes,
    pub name_postfix: Bytes,
    pub message_prefix: Bytes,
    pub message_postfix: Bytes,
}

/// Chat in the managed-chat form 1.26.70 added beside the Text packet.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ChatPacket {
    pub signed: SignedChat,
    pub room_id: Option<Bytes>,
    pub formatting: Option<ChatFormatting>,
}

impl ChatPacket {
    /// The same chat as a Text packet of the chat type, for the path the Text packet takes.
    pub fn into_text(self, xuid: Bytes) -> TextPacket {
        TextPacket {
            kind: text_type::CHAT,
            source: self.signed.author_name,
            message: self.signed.redacted_text,
            xuid,
            ..TextPacket::default()
        }
    }
}

impl Wire for ChatPacket {
    fn decode(r: &mut Reader) -> Result<Self> {
        let signed = SignedChat {
            key_id: r.read_string()?,
            sender_id: r.read_string()?,
            message_id: r.read_string()?,
            scan_text: r.read_string()?,
            redacted_text: r.read_string()?,
            author_name: r.read_string()?,
            signature: r.read_string()?,
        };
        let room_id = if r.read_bool()? { Some(r.read_string()?) } else { None };
        let formatting = if r.read_bool()? {
            Some(ChatFormatting {
                name_prefix: r.read_string()?,
                name_postfix: r.read_string()?,
                message_prefix: r.read_string()?,
                message_postfix: r.read_string()?,
            })
        } else {
            None
        };
        Ok(Self { signed, room_id, formatting })
    }

    fn encode(&self, w: &mut BytesMut) {
        let signed = &self.signed;
        for text in [
            &signed.key_id,
            &signed.sender_id,
            &signed.message_id,
            &signed.scan_text,
            &signed.redacted_text,
            &signed.author_name,
            &signed.signature,
        ] {
            w.write_string(text);
        }
        w.write_bool(self.room_id.is_some());
        if let Some(room) = &self.room_id {
            w.write_string(room);
        }
        w.write_bool(self.formatting.is_some());
        if let Some(format) = &self.formatting {
            for text in [
                &format.name_prefix,
                &format.name_postfix,
                &format.message_prefix,
                &format.message_postfix,
            ] {
                w.write_string(text);
            }
        }
    }
}

impl Packet for ChatPacket {
    const ID: u32 = 361;
    const NAME: &'static str = "ChatPacket";
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chat_packet_round_trips_and_becomes_text() {
        let chat = ChatPacket {
            signed: SignedChat {
                author_name: Bytes::from_static(b"Steve"),
                redacted_text: Bytes::from_static(b"hi"),
                ..SignedChat::default()
            },
            room_id: Some(Bytes::from_static(b"room")),
            formatting: Some(ChatFormatting::default()),
        };
        let mut w = BytesMut::new();
        chat.encode(&mut w);
        let read = ChatPacket::decode(&mut Reader::new(w.freeze())).unwrap();
        assert_eq!(read, chat);
        let text = read.into_text(Bytes::from_static(b"1"));
        assert_eq!((&text.source[..], &text.message[..]), (&b"Steve"[..], &b"hi"[..]));
    }

    fn round_trip(packet: &TextPacket) -> TextPacket {
        let mut w = BytesMut::new();
        packet.encode(&mut w);
        TextPacket::decode(&mut Reader::new(w.freeze())).unwrap()
    }

    #[test]
    fn each_kind_keeps_its_own_fields() {
        let chat = TextPacket {
            kind: text_type::CHAT,
            source: Bytes::from_static(b"Steve"),
            message: Bytes::from_static(b"hi"),
            xuid: Bytes::from_static(b"2535"),
            ..TextPacket::default()
        };
        assert_eq!(round_trip(&chat), chat);

        let translation = TextPacket {
            kind: text_type::TRANSLATION,
            needs_translation: true,
            message: Bytes::from_static(b"chat.type.announcement"),
            parameters: vec![Bytes::from_static(b"Server"), Bytes::from_static(b"hello")],
            filtered: Some(Bytes::from_static(b"hello")),
            ..TextPacket::default()
        };
        assert_eq!(round_trip(&translation), translation);
    }

    #[test]
    fn chat_is_written_as_an_authored_message() {
        let mut w = BytesMut::new();
        let chat = TextPacket { kind: text_type::CHAT, ..TextPacket::default() };
        chat.encode(&mut w);
        assert_eq!(w[..3], [0, AUTHORED, text_type::CHAT]);
        assert!(sent_authored(&w));
    }

    #[test]
    fn a_client_body_is_read_as_its_category_says() {
        let mut w = BytesMut::new();
        w.write_bool(false);
        w.write_u8(MESSAGE_ONLY);
        w.write_u8(text_type::CHAT);
        ["hi", "", ""].iter().for_each(|text| w.write_string(text.as_bytes()));
        w.write_bool(false);
        assert!(!sent_authored(&w));
        let text = TextPacket::decode(&mut Reader::new(w.clone().freeze())).unwrap();
        assert_eq!(
            (text.kind, &text.source[..], &text.message[..]),
            (text_type::CHAT, &b""[..], &b"hi"[..])
        );

        w[1] = 3;
        assert!(TextPacket::decode(&mut Reader::new(w.freeze())).is_err());
    }
}
