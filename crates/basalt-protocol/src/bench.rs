//! What rejecting bad input costs: for each attack, the bytes allocated and the time per
//! rejected packet. Run it with `cargo test -p basalt-protocol -- --ignored
//! --nocapture reject_cost`.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use bytes::{Bytes, BytesMut};

use crate::codec::{Reader, Wire, WriteExt};
use crate::manual::ResourcePackClientResponsePacket;
use crate::{BatchCodec, Tag, inventory, manual};

/// Counts what's allocated, for the cost of each rejection.
struct Counting;

static ALLOCATED: AtomicUsize = AtomicUsize::new(0);
static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATED.fetch_add(layout.size(), Ordering::Relaxed);
        let live = LIVE.fetch_add(layout.size(), Ordering::Relaxed) + layout.size();
        PEAK.fetch_max(live, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

/// Runs `reject` over `input` `rounds` times and prints its cost per packet: bytes allocated in
/// all, the most held at once over what was live before, and the time.
fn cost(name: &str, input: &Bytes, rounds: u32, reject: impl Fn(Bytes) -> bool) {
    let verdict = if reject(input.clone()) { "rejected" } else { "ACCEPTED" };
    let before = LIVE.load(Ordering::Relaxed);
    PEAK.store(before, Ordering::Relaxed);
    let allocated = ALLOCATED.load(Ordering::Relaxed);
    let start = Instant::now();
    for _ in 0..rounds {
        std::hint::black_box(reject(input.clone()));
    }
    let elapsed = start.elapsed() / rounds;
    let total = (ALLOCATED.load(Ordering::Relaxed) - allocated) / rounds as usize;
    let peak = PEAK.load(Ordering::Relaxed) - before;
    eprintln!(
        "{name:<46} {verdict}  {:>9} B in  {total:>11} B allocated  {peak:>11} B peak  {elapsed:>10.2?}",
        input.len()
    );
}

#[test]
#[ignore = "a benchmark: run it by name"]
fn reject_cost() {
    // A decompression bomb: Snappy claiming 4 GiB, and a megabyte of zeros that grows past the
    // batch limit.
    let mut bomb = BytesMut::from(&[0x01][..]);
    bomb.write_var_u32(u32::MAX);
    let bomb = bomb.freeze();
    let zeros = snap::raw::Encoder::new().compress_vec(&vec![0; 11 << 20]).unwrap();
    let zeros = Bytes::from([&[0x01][..], &zeros].concat());
    let batch = |input: Bytes| {
        let mut codec = BatchCodec::default();
        codec.enable_compression(1);
        codec.decode(input).is_err()
    };
    cost("snappy length claiming 4 GiB", &bomb, 1000, batch);
    cost("snappy bomb of 11 MiB zeros", &zeros, 20, batch);

    // Over a thousand packets in one batch.
    let mut many = BytesMut::from(&[0xff][..]);
    (0..2000).for_each(|_| many.extend_from_slice(&[1, 0x7f]));
    cost("2000 junk packets in one batch", &many.freeze(), 1000, batch);

    // A list count far past the bytes behind it, and a megabyte of empty pack names.
    let mut count = BytesMut::new();
    count.write_var_u32(manual::pack_response::DOWNLOADING);
    count.write_string(b"");
    count.write_var_u32(u32::MAX);
    let names = |input: Bytes| ResourcePackClientResponsePacket::decode(&mut Reader::new(input)).is_err();
    cost("pack list counting 4 billion", &count.freeze(), 1000, names);
    let mut empty = BytesMut::new();
    empty.write_var_u32(manual::pack_response::DOWNLOADING);
    empty.write_string(b"");
    empty.write_var_u32(1 << 20);
    empty.extend_from_slice(&vec![0; (1 << 20) - 1]);
    cost("pack list of a million empty names, cut short", &empty.freeze(), 20, names);

    // NBT: nested past the limit, and a list of a million compounds cut short.
    let mut deep = BytesMut::from(&[0x0a, 0x00][..]);
    (0..10_000).for_each(|_| deep.extend_from_slice(&[0x0a, 0x00]));
    let nbt = |input: Bytes| Tag::read_network(&mut Reader::new(input)).is_err();
    cost("NBT nested 10000 deep", &deep.freeze(), 1000, nbt);
    let mut wide = BytesMut::from(&[0x09, 0x00, 0x0a][..]);
    wide.write_var_i32(1 << 20);
    wide.extend_from_slice(&vec![0; (1 << 20) - 1]);
    cost("NBT list of a million compounds, cut short", &wide.freeze(), 20, nbt);

    // Input and inventory packets past BDS's checks.
    let mut nan = BytesMut::new();
    [f32::NAN, 0.0, 1.0, 70.0, 2.0].iter().for_each(|&v| nan.write_f32(v));
    cost("PlayerAuthInput with a NaN pitch", &nan.freeze(), 100_000, |input| {
        manual::auth_input(input).is_err()
    });
    let mut actions = BytesMut::new();
    actions.write_var_i32(0);
    actions.write_bool(false);
    actions.write_var_u32(0);
    actions.write_var_u32(1 << 20);
    actions.extend_from_slice(&vec![0; 1 << 20]);
    cost("transaction claiming a million actions", &actions.freeze(), 1000, |input| {
        inventory::inventory_transaction(input).is_err()
    });
    let mut requests = BytesMut::new();
    requests.write_var_u32(1);
    requests.write_var_i32(-1);
    requests.write_var_u32(1 << 20);
    requests.extend_from_slice(&vec![0; 1 << 20]);
    cost("stack request claiming a million actions", &requests.freeze(), 1000, |input| {
        inventory::item_stack_requests(input).is_err()
    });
}
