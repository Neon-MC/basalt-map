//! Batch framing, the layer between packets and the transport.
//!
//! A batch is `[compression id][body]`, or just `[body]` until compression is negotiated.
//! The body is a run of `[varuint length][packet]`. RakNet's `0xfe` prefix and Bedrock's
//! AES layer don't exist on NetherNet, since DTLS already secures the channel.
//!
//! Basalt only speaks Snappy. It offers Snappy in NetworkSettings, so clients follow suit.

use std::sync::Arc;

use bytes::{Bytes, BytesMut};
use snap::raw::{Decoder, Encoder, decompress_len, max_compress_len};

use crate::codec::{Reader, WriteExt};
use crate::error::{Error, Result};
use crate::packet::{Packet, PacketHeader, RawPacket};

/// Largest decompressed batch accepted from a client, Basalt's own limit: far above any batch a
/// client sends, small enough that a hostile one can't make it hold much.
pub const MAX_DECOMPRESSED_BATCH: usize = 10 * 1024 * 1024;
/// Most packets accepted in one client batch.
pub const MAX_PACKETS_PER_BATCH: usize = 1024;

/// The most small batches are run together into before a new one is begun, well under what the
/// client reads in one batch.
const COALESCE_LIMIT: usize = 32 * 1024;

const ID_SNAPPY: u8 = 0x01;
const ID_NONE: u8 = 0xff;

/// Looks over each packet of an outgoing batch before it's framed, and may leave it out.
pub trait Outgoing: Send + Sync {
    /// Whether to look at all. False passes the batch on untouched, unread.
    fn watching(&self) -> bool;
    /// Whether to keep a packet, by its id, its whole size and its body after the header.
    fn keep(&self, id: u32, size: usize, body: &Bytes) -> bool;
}

/// Per-connection framing state.
pub struct BatchCodec {
    threshold: Option<usize>,
    encoder: Encoder,
    decoder: Decoder,
    outgoing: Option<Arc<dyn Outgoing>>,
}

impl Default for BatchCodec {
    fn default() -> Self {
        Self { threshold: None, encoder: Encoder::new(), decoder: Decoder::new(), outgoing: None }
    }
}

impl BatchCodec {
    /// Call right after sending NetworkSettings. That packet goes out bare, and everything
    /// after it carries a compression id in both directions.
    pub fn enable_compression(&mut self, threshold: u16) {
        self.threshold = Some(usize::from(threshold));
    }

    /// Splits a received batch into packets without decoding any packet body.
    pub fn decode(&mut self, mut batch: Bytes) -> Result<Vec<RawPacket>> {
        if self.threshold.is_some() {
            if batch.is_empty() {
                return Err(Error::EmptyBatch);
            }
            batch = match batch.split_to(1)[0] {
                ID_NONE => batch,
                ID_SNAPPY => self.decompress(&batch)?,
                other => return Err(Error::UnknownCompression(other)),
            };
        }
        if batch.len() > MAX_DECOMPRESSED_BATCH {
            return Err(Error::BatchTooLarge { limit: MAX_DECOMPRESSED_BATCH });
        }

        let mut reader = Reader::new(batch);
        let mut packets = Vec::new();
        while reader.remaining() > 0 {
            if packets.len() == MAX_PACKETS_PER_BATCH {
                return Err(Error::BatchTooLarge { limit: MAX_PACKETS_PER_BATCH });
            }
            let mut packet = Reader::new(reader.read_string()?);
            let header = PacketHeader::decode(&mut packet)?;
            packets.push(RawPacket { header, body: packet.take_rest() });
        }
        Ok(packets)
    }

    /// Has every batch encoded from now on looked over first.
    pub fn watch_outgoing(&mut self, outgoing: Arc<dyn Outgoing>) {
        self.outgoing = Some(outgoing);
    }

    /// Frames a body built with [`BatchBuilder`]. A batch with no packets, or whose every packet
    /// was left out, comes back empty, for the caller not to send: a 1.26.70 client takes a batch
    /// of no packets for broken data and leaves.
    pub fn encode(&mut self, batch: BatchBuilder) -> Result<Bytes> {
        let body = match &self.outgoing {
            Some(outgoing) if outgoing.watching() => kept(batch.body, outgoing.as_ref())?,
            _ => batch.body,
        };
        if body.is_empty() {
            return Ok(Bytes::new());
        }
        match self.threshold {
            Some(threshold) => self.frame(&body, threshold),
            None => Ok(body.freeze()),
        }
    }

    /// A batch body behind its compression byte, compressed once it reaches the threshold.
    fn frame(&mut self, body: &[u8], threshold: usize) -> Result<Bytes> {
        if body.len() < threshold {
            let mut out = BytesMut::with_capacity(body.len() + 1);
            out.extend_from_slice(&[ID_NONE]);
            out.extend_from_slice(body);
            return Ok(out.freeze());
        }

        let mut out = vec![0; 1 + max_compress_len(body.len())];
        out[0] = ID_SNAPPY;
        let written =
            self.encoder.compress(body, &mut out[1..]).map_err(|_| Error::BadCompression)?;
        out.truncate(1 + written);
        Ok(Bytes::from(out))
    }

    /// Joins batches encoded a packet at a time into as few as carry them, in the same order: the
    /// ones that went out uncompressed are run together into one, compressed if together they
    /// reach the threshold, as BDS sends a tick's packets in one batch. Batches already
    /// compressed pass through as they are. Only for batches encoded since compression began.
    pub fn coalesce(&mut self, batches: Vec<Bytes>) -> Result<Vec<Bytes>> {
        let Some(threshold) = self.threshold else { return Ok(batches) };
        if batches.len() < 2 {
            return Ok(batches);
        }
        let mut out = Vec::new();
        let mut joined = BytesMut::new();
        for batch in batches {
            match batch.first() {
                None => {}
                Some(&ID_NONE) => {
                    joined.extend_from_slice(&batch[1..]);
                    if joined.len() >= COALESCE_LIMIT {
                        out.push(self.frame(&joined, threshold)?);
                        joined.clear();
                    }
                }
                Some(_) => {
                    if !joined.is_empty() {
                        out.push(self.frame(&joined, threshold)?);
                        joined.clear();
                    }
                    out.push(batch);
                }
            }
        }
        if !joined.is_empty() {
            out.push(self.frame(&joined, threshold)?);
        }
        Ok(out)
    }

    fn decompress(&mut self, input: &[u8]) -> Result<Bytes> {
        // The size comes from the sender, so check it before allocating.
        let len = decompress_len(input).map_err(|_| Error::BadCompression)?;
        if len > MAX_DECOMPRESSED_BATCH {
            return Err(Error::BatchTooLarge { limit: MAX_DECOMPRESSED_BATCH });
        }
        let mut out = vec![0; len];
        let written =
            self.decoder.decompress(input, &mut out).map_err(|_| Error::BadCompression)?;
        out.truncate(written);
        Ok(Bytes::from(out))
    }
}

/// The packets of a batch body that `outgoing` keeps, in order.
fn kept(body: BytesMut, outgoing: &dyn Outgoing) -> Result<BytesMut> {
    let mut reader = Reader::new(body.freeze());
    let mut kept = BytesMut::new();
    while reader.remaining() > 0 {
        let whole = reader.read_string()?;
        let mut packet = Reader::new(whole.clone());
        let header = PacketHeader::decode(&mut packet)?;
        if outgoing.keep(header.id, whole.len(), &packet.take_rest()) {
            kept.write_string(&whole);
        }
    }
    Ok(kept)
}

/// Collects packets for one outgoing batch.
#[derive(Default)]
pub struct BatchBuilder {
    body: BytesMut,
    scratch: BytesMut,
}

impl BatchBuilder {
    /// No packet has been pushed.
    pub fn is_empty(&self) -> bool {
        self.body.is_empty()
    }

    pub fn push<P: Packet>(&mut self, packet: &P) {
        self.scratch.clear();
        PacketHeader { id: P::ID, ..Default::default() }.encode(&mut self.scratch);
        packet.encode(&mut self.scratch);
        self.body.write_string(&self.scratch);
    }

    /// Adds a packet whose body is already encoded.
    pub fn push_raw(&mut self, id: u32, body: &[u8]) {
        self.scratch.clear();
        PacketHeader { id, ..Default::default() }.encode(&mut self.scratch);
        self.scratch.extend_from_slice(body);
        self.body.write_string(&self.scratch);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generated::{NetworkSettingsPacket, PlayStatusPacket, RequestNetworkSettingsPacket};

    fn settings() -> NetworkSettingsPacket {
        NetworkSettingsPacket {
            compression_threshold: 256,
            client_throttle_scalar: 0.5,
            ..Default::default()
        }
    }

    fn codec_pair() -> (BatchCodec, BatchCodec) {
        let (mut sender, mut receiver) = (BatchCodec::default(), BatchCodec::default());
        sender.enable_compression(16);
        receiver.enable_compression(16);
        (sender, receiver)
    }

    #[test]
    fn small_batches_coalesce_in_order_around_compressed_ones() {
        let (mut sender, mut receiver) = codec_pair();
        let one = |sender: &mut BatchCodec, status: i32| {
            let mut batch = BatchBuilder::default();
            batch.push(&PlayStatusPacket { status });
            sender.encode(batch).unwrap()
        };
        let mut big = BatchBuilder::default();
        (0..8).for_each(|_| big.push(&settings()));
        let big = sender.encode(big).unwrap();
        assert_eq!(big[0], ID_SNAPPY, "over the threshold, so compressed");
        let sent = vec![
            one(&mut sender, 1),
            one(&mut sender, 2),
            Bytes::new(),
            big.clone(),
            one(&mut sender, 3),
        ];
        let joined = sender.coalesce(sent).unwrap();
        assert_eq!(joined.len(), 3, "two small ones, the compressed one, then the last");
        assert_eq!(joined[1], big);
        let statuses: Vec<i32> = [&joined[0], &joined[2]]
            .into_iter()
            .flat_map(|batch| receiver.decode(batch.clone()).unwrap())
            .map(|packet| packet.decode::<PlayStatusPacket>().unwrap().status)
            .collect();
        assert_eq!(statuses, [1, 2, 3]);
    }

    /// A batch of no packets isn't framed, so nothing goes to the client for it.
    #[test]
    fn a_batch_of_no_packets_comes_back_empty() {
        let (mut sender, _) = codec_pair();
        assert!(sender.encode(BatchBuilder::default()).unwrap().is_empty());
        assert!(BatchCodec::default().encode(BatchBuilder::default()).unwrap().is_empty());
    }

    #[test]
    fn compressed_batches_round_trip() {
        let (mut sender, mut receiver) = codec_pair();
        for _ in 0..2 {
            let mut batch = BatchBuilder::default();
            for _ in 0..200 {
                batch.push(&settings());
            }
            let wire = sender.encode(batch).unwrap();
            assert_eq!(wire[0], ID_SNAPPY);

            let packets = receiver.decode(wire).unwrap();
            assert_eq!(packets.len(), 200);
            for packet in packets {
                assert_eq!(packet.decode::<NetworkSettingsPacket>().unwrap(), settings());
            }
        }
    }

    #[test]
    fn large_incompressible_batch_round_trips() {
        let (mut sender, mut receiver) = codec_pair();
        let mut seed = 1u32;
        let noise: Vec<u8> = (0..1_000_000)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 24) as u8
            })
            .collect();

        let mut packet = BytesMut::new();
        packet.write_var_u32(RequestNetworkSettingsPacket::ID);
        packet.extend_from_slice(&noise);
        let mut batch = BatchBuilder::default();
        batch.body.write_string(&packet);

        let packets = receiver.decode(sender.encode(batch).unwrap()).unwrap();
        assert_eq!(&packets[0].body[..], &noise[..]);
    }

    #[test]
    fn before_negotiation_there_is_no_id_byte_or_0xfe_header() {
        let mut batch = BatchBuilder::default();
        batch.push(&RequestNetworkSettingsPacket { client_network_version: 1 });
        let wire = BatchCodec::default().encode(batch).unwrap();
        assert_eq!(&wire[..], [6, 0xc1, 0x01, 0, 0, 0, 1]);
    }

    #[test]
    fn small_batch_stays_uncompressed() {
        let mut codec = BatchCodec::default();
        codec.enable_compression(1024);
        let mut batch = BatchBuilder::default();
        batch.push(&PlayStatusPacket::default());
        assert_eq!(codec.encode(batch).unwrap()[0], ID_NONE);
    }

    #[test]
    fn oversized_decompressed_length_is_refused_before_allocating() {
        let mut wire = BytesMut::new();
        wire.extend_from_slice(&[ID_SNAPPY]);
        wire.write_var_u32(u32::MAX);

        let mut codec = BatchCodec::default();
        codec.enable_compression(1);
        assert_eq!(
            codec.decode(wire.freeze()),
            Err(Error::BatchTooLarge { limit: MAX_DECOMPRESSED_BATCH })
        );
    }

    #[test]
    fn zlib_batches_are_rejected() {
        let mut codec = BatchCodec::default();
        codec.enable_compression(1);
        assert_eq!(
            codec.decode(Bytes::from_static(&[0x00, 1, 2])),
            Err(Error::UnknownCompression(0))
        );
    }

    #[test]
    fn corrupt_input_is_an_error_not_a_panic() {
        let mut codec = BatchCodec::default();
        codec.enable_compression(1);
        for wire in [&[][..], &[0x7e, 1][..], &[ID_SNAPPY, 0xff][..], &[ID_SNAPPY, 4, 0xff][..]] {
            assert!(codec.decode(Bytes::copy_from_slice(wire)).is_err());
        }
    }

    #[test]
    fn packet_count_is_limited() {
        let mut wire = BytesMut::new();
        for _ in 0..=MAX_PACKETS_PER_BATCH {
            wire.extend_from_slice(&[1, 1]);
        }
        let result = BatchCodec::default().decode(wire.freeze());
        assert!(matches!(result, Err(Error::BatchTooLarge { .. })));
    }

    struct DropStatus;

    impl Outgoing for DropStatus {
        fn watching(&self) -> bool {
            true
        }

        fn keep(&self, id: u32, size: usize, _body: &Bytes) -> bool {
            assert!(size > 0);
            id != PlayStatusPacket::ID
        }
    }

    #[test]
    fn a_watched_batch_loses_the_packets_left_out() {
        let (mut sender, mut receiver) = codec_pair();
        sender.watch_outgoing(Arc::new(DropStatus));
        let mut batch = BatchBuilder::default();
        batch.push(&PlayStatusPacket { status: 3 });
        batch.push(&settings());
        let packets = receiver.decode(sender.encode(batch).unwrap()).unwrap();
        assert_eq!(packets.len(), 1);
        assert_eq!(packets[0].header.id, NetworkSettingsPacket::ID);
        let mut only_dropped = BatchBuilder::default();
        only_dropped.push(&PlayStatusPacket { status: 3 });
        assert!(sender.encode(only_dropped).unwrap().is_empty(), "nothing is left to send");
    }
}
