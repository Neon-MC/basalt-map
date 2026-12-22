//! A time-boxed fuzzer for what reads a client's bytes before any packet handler: batch framing
//! and Snappy, NBT in both encodings, and the hand-written decoders of the packets read in part.
//! Run it with `cargo test -p basalt-protocol -- --ignored fuzz_decoders`; BASALT_FUZZ_SECS sets
//! how long (30 by default).

use std::time::{Duration, Instant};

use bytes::{Bytes, BytesMut};

use crate::codec::{Reader, Wire, WriteExt};
use crate::{BatchCodec, Nbt, Tag, inventory, manual};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

const SHARP: [&[u8]; 10] = [
    &[0x00],
    &[0x01],
    &[0x80],
    &[0xff],
    &[0xff, 0xff, 0xff, 0xff, 0x0f],
    &[0x00, 0x00, 0xc0, 0x7f],
    &[0x0a, 0x00],
    &[0x09, 0x0a, 0xfe, 0xff, 0xff, 0xff, 0x0f],
    &[0x09, 0x09, 0x7f],
    &[0x08, 0xff, 0xff, 0x03],
];

fn bytes(rng: &mut Rng) -> Bytes {
    let mut out = BytesMut::new();
    for _ in 0..rng.below(64) {
        if rng.below(3) == 0 {
            out.extend_from_slice(SHARP[rng.below(SHARP.len())]);
        } else {
            out.extend((0..rng.below(9)).map(|_| rng.next() as u8));
        }
    }
    out.freeze()
}

/// A batch of random packets, framed as a client frames them, sometimes compressed.
fn batch(rng: &mut Rng) -> Bytes {
    let mut body = BytesMut::new();
    for _ in 0..rng.below(8) {
        body.write_string(&bytes(rng));
    }
    if rng.below(2) == 0 {
        let mut out = vec![0x01];
        out.extend(snap::raw::Encoder::new().compress_vec(&body).unwrap());
        Bytes::from(out)
    } else {
        let mut out = BytesMut::from(&[0xff][..]);
        out.extend_from_slice(&body);
        out.freeze()
    }
}

#[test]
#[ignore = "a fuzzer: run it by name"]
fn fuzz_decoders() {
    let secs = std::env::var("BASALT_FUZZ_SECS").ok().and_then(|s| s.parse().ok()).unwrap_or(30);
    let mut rng = Rng(0x2545_f491_4f6c_dd1d);
    let end = Instant::now() + Duration::from_secs(secs);
    let mut cases = 0u64;
    let mut codec = BatchCodec::default();
    codec.enable_compression(1);
    while Instant::now() < end {
        let _ = codec.decode(batch(&mut rng));
        let input = bytes(&mut rng);
        let _ = Nbt::decode(&mut Reader::new(input.clone()));
        let _ = Tag::read_network(&mut Reader::new(input.clone()));
        let _ = Tag::read_le(&mut Reader::new(input.clone()));
        let _ = manual::auth_input(input.clone());
        let _ = inventory::item_stack_requests(input.clone());
        let _ = inventory::inventory_transaction(input.clone());
        let _ = manual::BookEditPacket::decode(&mut Reader::new(input));
        cases += 1;
    }
    eprintln!("fuzzed {cases} inputs in {secs} s");
}
