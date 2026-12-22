//! How long a fresh world takes to generate. Run with
//! `cargo test -j 2 -p basalt-worldgen --test bench -- --ignored --nocapture`.

use std::path::Path;
use std::time::Instant;

use basalt_worldgen::end::End;
use basalt_worldgen::generator::Generator;
use basalt_worldgen::nether::Nether;
use basalt_worldgen::timing::{self, Kept};

/// Counts allocations by the stage running when they're made, to find heap churn.
mod counting {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::sync::atomic::{AtomicU64, Ordering};

    use basalt_worldgen::timing::{self, STAGES};

    pub struct Counting;

    const SLOTS: usize = STAGES.len() + 1;
    static CALLS: [AtomicU64; SLOTS] = [const { AtomicU64::new(0) }; SLOTS];
    static BYTES: [AtomicU64; SLOTS] = [const { AtomicU64::new(0) }; SLOTS];

    // SAFETY: every call goes straight to the system allocator; counting never allocates.
    unsafe impl GlobalAlloc for Counting {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            let slot = timing::current().map_or(0, |stage| stage as usize + 1);
            CALLS[slot].fetch_add(1, Ordering::Relaxed);
            BYTES[slot].fetch_add(layout.size() as u64, Ordering::Relaxed);
            unsafe { System.alloc(layout) }
        }

        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            unsafe { System.dealloc(ptr, layout) }
        }

        unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
            let slot = timing::current().map_or(0, |stage| stage as usize + 1);
            CALLS[slot].fetch_add(1, Ordering::Relaxed);
            BYTES[slot].fetch_add(new_size as u64, Ordering::Relaxed);
            unsafe { System.realloc(ptr, layout, new_size) }
        }
    }

    pub fn reset() {
        CALLS.iter().chain(&BYTES).for_each(|count| count.store(0, Ordering::Relaxed));
    }

    /// Allocations and kilobytes a chunk, by stage, outside every stage first.
    pub fn summary(chunks: usize) -> String {
        let chunks = chunks as f64;
        (0..SLOTS)
            .filter(|&slot| CALLS[slot].load(Ordering::Relaxed) > 0)
            .map(|slot| {
                let name = if slot == 0 { "Other".to_string() } else { format!("{:?}", STAGES[slot - 1]) };
                let calls = CALLS[slot].load(Ordering::Relaxed) as f64 / chunks;
                let kb = BYTES[slot].load(Ordering::Relaxed) as f64 / chunks / 1024.0;
                format!("{name} {calls:.0} ({kb:.0} KB)")
            })
            .collect::<Vec<_>>()
            .join(", ")
    }
}

#[global_allocator]
static COUNTING: counting::Counting = counting::Counting;

/// Each kept result's builds against the chunks it was built for, and the waits, as a line.
fn rebuild_summary(sent: usize) -> String {
    let kinds = [Kept::Raw, Kept::Base, Kept::Staged(0), Kept::Staged(1), Kept::Staged(2), Kept::Writes];
    let mut parts: Vec<String> = kinds
        .iter()
        .map(|&kept| {
            let (chunks, builds) = timing::rebuilds(kept);
            format!("{kept:?} {chunks} built {:.2}x", f64::from(builds) / chunks.max(1) as f64)
        })
        .collect();
    let (raw, raw_builds) = timing::rebuilds(Kept::Raw);
    parts.push(format!(
        "terrain a chunk sent: {:.2} needed x {:.2} rebuilt = {:.2}",
        raw as f64 / sent as f64,
        f64::from(raw_builds) / raw.max(1) as f64,
        f64::from(raw_builds) / sent as f64
    ));
    let (waited, waits) = timing::waited();
    parts.push(format!("{waits} waits, {:.1} ms a chunk sent", waited.as_secs_f64() * 1000.0 / sent as f64));
    parts.join(", ")
}

#[test]
#[ignore = "a timing, not a check"]
fn generate_a_square_of_chunks() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/1.26.70");
    let generator = Generator::new(12345, &data).unwrap();
    let start = Instant::now();
    let side = std::env::var("SIDE").map_or(16, |side| side.parse().unwrap());
    for x in 0..side {
        for z in 0..side {
            generator.generate(x - side / 2, z - side / 2);
        }
    }
    let per_chunk = start.elapsed().as_secs_f64() * 1000.0 / f64::from(side * side);
    println!("{per_chunk:.1} ms per chunk over {side} x {side} chunks");
}

#[test]
#[ignore = "a timing, not a check"]
fn generate_a_square_of_nether_chunks() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/1.26.70");
    let nether = Nether::new(12345, &data).unwrap();
    let start = Instant::now();
    let side = 16;
    for x in 0..side {
        for z in 0..side {
            nether.generate(x - side / 2, z - side / 2);
        }
    }
    let per_chunk = start.elapsed().as_secs_f64() * 1000.0 / f64::from(side * side);
    println!("{per_chunk:.1} ms per Nether chunk over {side} x {side} chunks");
}

#[test]
#[ignore = "a timing, not a check"]
fn generate_a_square_of_end_chunks() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/1.26.70");
    let end = End::new(12345, &data).unwrap();
    // Outer chunks, with islands, chorus and a city near.
    let start = Instant::now();
    let side = 16;
    for x in 0..side {
        for z in 0..side {
            end.generate(x - 120, z - 66);
        }
    }
    let per_chunk = start.elapsed().as_secs_f64() * 1000.0 / f64::from(side * side);
    println!("{per_chunk:.1} ms per End chunk over {side} x {side} chunks");
}

/// A player walking east with a view radius of 8 chunks: the square around them first, then the
/// column each step brings into view, which is the cost of live generation.
#[test]
#[ignore = "a timing, not a check"]
fn generate_a_walk() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/1.26.70");
    let generator = Generator::new(12345, &data).unwrap();
    let (radius, steps) = (8, 48);
    let start = Instant::now();
    for x in -radius..=radius {
        for z in -radius..=radius {
            generator.generate(x, z);
        }
    }
    let square = start.elapsed().as_secs_f64() * 1000.0 / f64::from((2 * radius + 1).pow(2));
    timing::measure(true);
    let start = Instant::now();
    for step in 1..=steps {
        for z in -radius..=radius {
            generator.generate(step + radius, z);
        }
    }
    let walk = start.elapsed().as_secs_f64() * 1000.0 / f64::from(steps * (2 * radius + 1));
    let stages = timing::summary((steps * (2 * radius + 1)) as usize);
    timing::measure(false);
    println!("{square:.1} ms per chunk in view at first, then {walk:.1} ms per chunk walking: {stages}");
}

/// The walk above with every core generating, as the server's chunk workers do: the chunks in
/// the order the walk asks for them, each taken by whichever thread is free.
#[test]
#[ignore = "a timing, not a check"]
fn generate_a_walk_on_every_core() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/1.26.70");
    let generator = Generator::new(12345, &data).unwrap();
    let (radius, steps) = (8, 48);
    let mut chunks = Vec::new();
    for x in -radius..=radius {
        for z in -radius..=radius {
            chunks.push((x, z));
        }
    }
    for step in 1..=steps {
        for z in -radius..=radius {
            chunks.push((step + radius, z));
        }
    }
    let cores = std::thread::available_parallelism().map_or(1, |count| count.get());
    let threads = std::env::var("THREADS").map_or(cores, |threads| threads.parse().unwrap());
    let next = AtomicUsize::new(0);
    let apart = std::env::var("APART").is_ok();
    let start = Instant::now();
    std::thread::scope(|scope| {
        for t in 0..threads {
            let (chunks, next, generator) = (&chunks, &next, &generator);
            scope.spawn(move || {
                if apart {
                    for &(x, z) in &chunks[t * chunks.len() / threads..(t + 1) * chunks.len() / threads] {
                        generator.generate(x + t as i32 * 200, z);
                    }
                    return;
                }
                while let Some(&(x, z)) = chunks.get(next.fetch_add(1, Ordering::Relaxed)) {
                    generator.generate(x, z);
                }
            });
        }
    });
    let elapsed = start.elapsed().as_secs_f64();
    let per_second = chunks.len() as f64 / elapsed;
    println!(
        "{} chunks on {threads} threads in {elapsed:.2} s: {per_second:.0} chunks a second, {:.1} ms a chunk",
        chunks.len(),
        elapsed * 1000.0 / chunks.len() as f64
    );
}

/// Where a chunk's time goes: the terrain alone (noise, surface, caves) against the whole chunk
/// with its structures and features, over fresh squares on one thread.
#[test]
#[ignore = "a timing, not a check"]
fn generate_by_stage() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/1.26.70");
    let side = std::env::var("SIDE").map_or(12, |side| side.parse().unwrap());
    let generator = Generator::new(12345, &data).unwrap();
    timing::measure(true);
    let start = Instant::now();
    for x in 0..side {
        for z in 0..side {
            generator.generate_carved(x, z);
        }
    }
    let carved = start.elapsed().as_secs_f64() * 1000.0 / f64::from(side * side);
    println!("carved: {}", timing::summary((side * side) as usize));
    timing::measure(false);
    let generator = Generator::new(12345, &data).unwrap();
    let start = Instant::now();
    for x in 0..side {
        for z in 0..side {
            generator.generate(x, z);
        }
    }
    let whole = start.elapsed().as_secs_f64() * 1000.0 / f64::from(side * side);
    println!("{carved:.1} ms per chunk carved, {whole:.1} ms per whole chunk");
}

/// A digest of every block of a square of whole chunks, to check a speed-up changes nothing.
#[test]
#[ignore = "a check run by hand"]
fn digest_a_square() {
    use std::hash::{Hash, Hasher};
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/1.26.70");
    let generator = Generator::new(12345, &data).unwrap();
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for x in -3..3 {
        for z in -3..3 {
            let chunk = generator.generate(x * 7, z * 7);
            chunk.chunk.blocks.hash(&mut hasher);
            chunk.water.hash(&mut hasher);
        }
    }
    println!("digest {:016x}", hasher.finish());
}

/// The CPU time the process has used, in seconds, from the kernel's count of its ticks.
fn cpu_seconds() -> f64 {
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap_or_default();
    let fields: Vec<&str> = stat.rsplit(')').next().unwrap_or("").split_whitespace().collect();
    let ticks = |n: usize| fields.get(n).and_then(|field| field.parse::<f64>().ok()).unwrap_or(0.0);
    (ticks(11) + ticks(12)) / 100.0
}

/// A disc of chunks around a joining player, the nearest first, on one thread and then on
/// every core: where one thread's time goes, how much faster the cores make it, how busy they
/// were, and how much more work they did between them than one thread did alone. `fresh` gives
/// a new world's generator each time.
fn count_f(count: usize) -> f64 {
    count as f64
}

/// `ahead` builds one piece of terrain ahead, or waits a little for some, if the generator does.
fn disc<G: Sync>(
    name: &str,
    middle: (i32, i32),
    fresh: impl Fn() -> G,
    generate: impl Fn(&G, i32, i32) + Sync,
    ahead: Option<fn(&G)>,
) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let radius: i32 = std::env::var("RADIUS").map_or(8, |radius| radius.parse().unwrap());
    let mut chunks: Vec<(i32, i32)> = (-radius..=radius)
        .flat_map(|x| (-radius..=radius).map(move |z| (x, z)))
        .filter(|(x, z)| x * x + z * z <= radius * radius)
        .collect();
    chunks.sort_by_key(|(x, z)| x * x + z * z);
    chunks.iter_mut().for_each(|(x, z)| (*x, *z) = (*x + middle.0, *z + middle.1));
    let cores = std::thread::available_parallelism().map_or(1, |count| count.get());
    let threads = std::env::var("THREADS").map_or(cores, |threads| threads.parse().unwrap());
    let count = chunks.len() as f64;

    let generator = fresh();
    let (start, cpu) = (Instant::now(), cpu_seconds());
    timing::measure(true);
    for &(x, z) in &chunks {
        generate(&generator, x, z);
    }
    let stages = timing::summary(chunks.len());
    timing::measure(false);
    let (alone, alone_cpu) = (start.elapsed().as_secs_f64(), cpu_seconds() - cpu);
    println!(
        "{name}: {} chunks on 1 thread: {:.1} chunks a second, {:.2} ms a chunk: {stages}",
        chunks.len(),
        count / alone,
        alone * 1000.0 / count,
    );

    // As the server's chunk workers run: more threads than cores, of which as many as there are
    // cores generate at once, one that waits for another's result giving its turn up meanwhile.
    basalt_worldgen::on_wait(turns::give, turns::take_back);
    turns::set(threads);
    let generator = fresh();
    if std::env::var("WARM").is_ok_and(|warm| warm == "1") {
        let warm = Instant::now();
        generate(&generator, middle.0 + 4000, middle.1 + 4000);
        println!("{name}: warmed in {:.0} ms", warm.elapsed().as_secs_f64() * 1000.0);
    }
    let next = AtomicUsize::new(0);
    timing::measure(true);
    let (start, cpu) = (Instant::now(), cpu_seconds());
    let done = std::sync::Mutex::new(Vec::new());
    let took = std::sync::Mutex::new(Vec::new());
    // Every 50 ms: the time, the CPU used, the worker turns free, and the chunks taken.
    let samples = std::sync::Mutex::new(Vec::new());
    let spare = std::env::var("SPARE").map_or(3, |spare| spare.parse().unwrap());
    let running = AtomicUsize::new(threads * spare);
    std::thread::scope(|scope| {
        // As the server's: a thread a core building terrain ahead, run only when a core is idle.
        for _ in 0..if ahead.is_some() { threads } else { 0 } {
            scope.spawn(|| {
                #[cfg(target_os = "linux")]
                // SAFETY: changes only this thread's own scheduling.
                unsafe {
                    let param = libc::sched_param { sched_priority: 0 };
                    libc::sched_setscheduler(0, libc::SCHED_IDLE, &param);
                }
                while running.load(Ordering::Relaxed) > 0 {
                    ahead.inspect(|ahead| ahead(&generator));
                }
            });
        }
        scope.spawn(|| {
            while running.load(Ordering::Relaxed) > 0 {
                let taken = next.load(Ordering::Relaxed).min(chunks.len());
                samples.lock().unwrap().push((start.elapsed().as_secs_f64(), cpu_seconds() - cpu, turns::free().max(0), taken));
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        });
        for _ in 0..threads * spare {
            scope.spawn(|| {
                loop {
                    turns::take();
                    let chunk = chunks.get(next.fetch_add(1, Ordering::Relaxed));
                    if let Some(&(x, z)) = chunk {
                        let asked = Instant::now();
                        generate(&generator, x, z);
                        took.lock().unwrap().push(asked.elapsed().as_secs_f64() * 1000.0);
                        done.lock().unwrap().push(start.elapsed().as_secs_f64());
                    }
                    turns::give();
                    if chunk.is_none() {
                        break;
                    }
                }
                running.fetch_sub(1, Ordering::Relaxed);
            });
        }
    });
    let (together, together_cpu) = (start.elapsed().as_secs_f64(), cpu_seconds() - cpu);
    let rebuilt = rebuild_summary(chunks.len());
    let waits = timing::waits_by();
    timing::measure(false);
    let mut took = took.into_inner().unwrap();
    took.sort_by(f64::total_cmp);
    let share = |share: usize| took[(took.len() * share / 100).min(took.len() - 1)];
    println!(
        "{name}: a chunk from asking to made: p50 {:.0} ms, p99 {:.0} ms, most {:.0} ms",
        share(50),
        share(99),
        took[took.len() - 1]
    );
    println!("{name}: {rebuilt}");
    let done = done.into_inner().unwrap();
    // Busy and idle by part of the run: before the first chunk is done, the wavefront round the
    // first asked; up to 90% done, the steady part; and the tail.
    let samples = samples.into_inner().unwrap();
    let marks = [0.0, done[0], done[(done.len() * 9 / 10).min(done.len() - 1)], f64::INFINITY];
    for (part, bounds) in ["before the first chunk", "steady, to 90% done", "the tail"].iter().zip(marks.windows(2)) {
        let inside: Vec<_> = samples.iter().filter(|sample| sample.0 >= bounds[0] && sample.0 < bounds[1]).collect();
        let (Some(first), Some(last)) = (inside.first(), inside.last()) else { continue };
        let wall = last.0 - first.0;
        let busy = if wall > 0.0 { (last.1 - first.1) * 100.0 / (wall * threads as f64) } else { 0.0 };
        let idle = inside.iter().map(|sample| sample.2 as f64).sum::<f64>() / inside.len() as f64;
        let starved = inside.iter().filter(|sample| sample.2 > 0 && sample.3 < chunks.len()).count();
        println!(
            "{name}: {part}: {wall:.2} s, {busy:.0}% busy, {idle:.2} worker turns free on average, free with chunks still to take in {starved} of {} samples",
            inside.len()
        );
    }
    let all: f64 = waits.iter().map(|wait| wait.2.as_secs_f64()).sum();
    for (stage, what, time, count) in waits.iter().take(12) {
        let stage = stage.map_or("outside a stage".to_string(), |stage| format!("{stage:?}"));
        println!(
            "{name}:   waits in {stage} for {what}: {:.0} ms a chunk sent, {:.0}%, {count} waits",
            time.as_secs_f64() * 1000.0 / count_f(chunks.len()),
            time.as_secs_f64() * 100.0 / all.max(1e-9),
        );
    }
    let at = |share: usize| done[(done.len() * share / 100).min(done.len() - 1)];
    println!(
        "{name}: the first chunk after {:.2} s, half after {:.2} s, 90% after {:.2} s, all after {:.2} s",
        done[0],
        at(50),
        at(90),
        done[done.len() - 1],
    );
    println!(
        "{name}: {} chunks on {threads} threads: {:.1} chunks a second, {:.2} times one thread, {:.0}% busy, {:.2} times the work",
        chunks.len(),
        count / together,
        alone / together,
        together_cpu * 100.0 / (together * threads as f64),
        together_cpu / alone_cpu,
    );
}

/// The turns the disc bench's threads generate by.
mod turns {
    use std::sync::{Condvar, Mutex};

    static FREE: Mutex<isize> = Mutex::new(0);
    static FREED: Condvar = Condvar::new();

    pub fn set(turns: usize) {
        *FREE.lock().unwrap() = turns as isize;
    }

    pub fn take() {
        let mut free = FREED.wait_while(FREE.lock().unwrap(), |free| *free <= 0).unwrap();
        *free -= 1;
    }

    pub fn give() {
        *FREE.lock().unwrap() += 1;
        FREED.notify_one();
    }

    /// A thread that waited goes on at once, a turn over the count until the next one ends.
    pub fn take_back() {
        *FREE.lock().unwrap() -= 1;
    }

    /// The turns no thread holds: cores with nothing to run.
    pub fn free() -> isize {
        *FREE.lock().unwrap()
    }
}

/// The walk with every count on, on one thread: how often each kept result was built, the
/// terrain made a chunk sent split into what the decoration margin needs and what was built
/// again, the allocations by stage, and, by how far a chunk lies beyond the chunks sent, which
/// of its sections decoration read and wrote. `RADIUS` and `STEPS` change the walk.
#[test]
#[ignore = "a count, not a check"]
fn count_a_walk() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/1.26.70");
    let generator = Generator::new(12345, &data).unwrap();
    let radius: i32 = std::env::var("RADIUS").map_or(8, |radius| radius.parse().unwrap());
    let steps: i32 = std::env::var("STEPS").map_or(48, |steps| steps.parse().unwrap());
    generator.make_room(1, radius);
    timing::measure(true);
    timing::sections::record(true);
    counting::reset();
    let mut sent = 0;
    for x in -radius..=radius + steps {
        for z in -radius..=radius {
            generator.generate(x, z);
            sent += 1;
        }
    }
    println!("{sent} chunks sent walking {steps} east with a view of {radius}");
    println!("builds: {}", rebuild_summary(sent));
    println!("allocations a chunk sent: {}", counting::summary(sent));

    // How far each chunk lies outside the rectangle of chunks sent.
    let beyond = |(x, z): (i32, i32)| {
        let dx = (-radius - x).max(x - (radius + steps)).max(0);
        let dz = (-radius - z).max(z - radius).max(0);
        dx.max(dz) as usize
    };
    let touched = timing::sections::touched();
    let built = timing::builds();
    let mut rings = vec![(0usize, 0usize, 0u32, 0u32, [0usize; 24]); 12];
    for (&(kept, chunk), _) in &built {
        if kept != Kept::Raw {
            continue;
        }
        let ring = &mut rings[beyond(chunk).min(11)];
        let (read, wrote) = touched.get(&chunk).copied().unwrap_or_default();
        ring.0 += 1;
        ring.1 += usize::from(read | wrote != 0);
        ring.2 += read.count_ones();
        ring.3 += wrote.count_ones();
        for (section, count) in ring.4.iter_mut().enumerate() {
            *count += ((read | wrote) >> section & 1) as usize;
        }
    }
    println!("beyond  chunks  touched  sections read  written  each section touched, bottom first, in tenths");
    for (ring, (chunks, any, read, wrote, by_section)) in rings.iter().enumerate().filter(|(_, ring)| ring.0 > 0) {
        let tenths: String = by_section
            .iter()
            .map(|&n| char::from_digit((n * 10 / chunks).min(9) as u32, 10).unwrap())
            .collect();
        println!(
            "{ring:>6}  {chunks:>6}  {:>6.0}%  {:>13.1}  {:>7.1}  {tenths}",
            *any as f64 * 100.0 / *chunks as f64,
            f64::from(*read) / *chunks as f64,
            f64::from(*wrote) / *chunks as f64,
        );
    }
    timing::sections::record(false);
    timing::measure(false);
}

#[test]
#[ignore = "a timing, not a check"]
fn generate_a_disc_on_every_core() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/1.26.70");
    let radius: i32 = std::env::var("RADIUS").map_or(8, |radius| radius.parse().unwrap());
    // As the server tells it: one player in the middle, making their view, its terrain ring
    // built ahead. `AHEAD=0` leaves the ring out, as before.
    let ahead = std::env::var("AHEAD").map_or(true, |ahead| ahead != "0");
    let fresh = || {
        let generator = Generator::new(12345, &data).unwrap();
        if ahead {
            generator.build_ahead_of(&[((0, 0), radius)], &|_| true);
        }
        generator
    };
    let ahead: fn(&Generator) = |generator| {
        let built = generator.build_ahead();
        if !built {
            generator.wait_to_build_ahead(std::time::Duration::from_millis(20));
        }
    };
    disc("overworld", (0, 0), fresh, |generator, x, z| {
        generator.generate(x, z);
    }, Some(ahead));
}

#[test]
#[ignore = "a timing, not a check"]
fn generate_a_nether_disc_on_every_core() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/1.26.70");
    disc("nether", (0, 0), || Nether::new(12345, &data).unwrap(), |nether, x, z| {
        nether.generate(x, z);
    }, None);
}

#[test]
#[ignore = "a timing, not a check"]
fn generate_an_end_disc_on_every_core() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/1.26.70");
    // Outer islands, with chorus and a city near.
    disc("end", (-112, -58), || End::new(12345, &data).unwrap(), |end, x, z| {
        end.generate(x, z);
    }, None);
}

/// Pumpkin's `chunk_gen_concurrent` bench in Basalt's terms: a 4 x 4 grid of whole chunks on 4
/// threads, from a fresh world each time, the world's setup not timed. Basalt's chunks need
/// their terrain 8 chunks out for BDS's four decoration phases where Java's need 1, so this
/// grid makes 20 x 20 terrain chunks to Pumpkin's 16 standalone 3 x 3s.
#[test]
#[ignore = "a timing, not a check"]
fn generate_a_grid_like_pumpkin() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/1.26.70");
    let runs: usize = std::env::var("RUNS").map_or(3, |runs| runs.parse().unwrap());
    let chunks: Vec<(i32, i32)> = (0..4).flat_map(|x| (0..4).map(move |z| (x, z))).collect();
    let mut times = Vec::new();
    for _ in 0..runs {
        let generator = Generator::new(12345, &data).unwrap();
        let next = AtomicUsize::new(0);
        let start = Instant::now();
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    while let Some(&(x, z)) = chunks.get(next.fetch_add(1, Ordering::Relaxed)) {
                        generator.generate(x, z);
                    }
                });
            }
        });
        times.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    times.sort_by(f64::total_cmp);
    println!("16 whole chunks on 4 threads: {:.0} ms at best, {:.0} ms median over {runs}", times[0], times[runs / 2]);
}

/// What keeping every result until no chunk in view can need it again costs: a walk east with
/// caches that never fill, letting go only of what lies more than the view and the 8 chunks of
/// decoration margin (and one spare) behind the player. Prints the memory each cache holds at the
/// end and at its most, and the builds, which should all be 1.00x. `RADIUS` (16) and `STEPS` (32).
#[test]
#[ignore = "a count, not a check"]
fn size_a_walk() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/1.26.70");
    let generator = Generator::new(12345, &data).unwrap();
    let radius: i32 = std::env::var("RADIUS").map_or(16, |radius| radius.parse().unwrap());
    let steps: i32 = std::env::var("STEPS").map_or(32, |steps| steps.parse().unwrap());
    // Room for far more than a walk keeps, so only the distance lets anything go.
    generator.make_room(256, radius);
    timing::measure(true);
    let total = |kept: &[(&str, usize, usize)]| kept.iter().map(|(_, _, bytes)| bytes).sum::<usize>();
    let (mut most, mut most_at) = (0, 0);
    let mut sent = 0;
    for step in 0..=steps {
        let columns = if step == 0 { -radius..=radius } else { radius + step..=radius + step };
        for x in columns {
            for z in -radius..=radius {
                generator.generate(x, z);
                sent += 1;
            }
        }
        let kept = generator.kept_memory();
        if total(&kept) > most {
            (most, most_at) = (total(&kept), step);
        }
        generator.forget_far(|(x, _)| x >= step - radius - 9);
    }
    let kept = generator.kept_memory();
    let mb = |bytes: usize| bytes as f64 / (1024.0 * 1024.0);
    println!("a view of {radius} walking {steps} east, {sent} chunks sent, nothing let go but by distance:");
    for (name, results, bytes) in &kept {
        println!("  {name:>8}: {results:>6} kept, {:>7.1} MB", mb(*bytes));
    }
    println!("  at the end {:.0} MB, at most {:.0} MB (step {most_at})", mb(total(&kept)), mb(most));
    println!("builds: {}", rebuild_summary(sent));
    timing::measure(false);
}

/// What the decoration's time is made of: the walk on one thread, the Features stage broken
/// down into structure pieces, lakes and dungeons, and each biome rule, the longest first.
#[test]
#[ignore = "a profile, not a check"]
fn profile_the_features() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/1.26.70");
    let generator = Generator::new(12345, &data).unwrap();
    let (radius, steps) = (8, 32);
    let mut sent = 0;
    timing::measure(true);
    timing::profile::record(true);
    for x in -radius..=radius + steps {
        for z in -radius..=radius {
            generator.generate(x, z);
            sent += 1;
        }
    }
    let features = timing::totals().into_iter().find(|(stage, _, _)| *stage == timing::Stage::Features);
    let features = features.map_or(0.0, |(_, time, _)| time.as_secs_f64() * 1000.0 / f64::from(sent));
    let times = timing::profile::times();
    let profiled: f64 = times.iter().map(|(_, time, _)| time.as_secs_f64() * 1000.0 / f64::from(sent)).sum();
    println!("Features {features:.2} ms a chunk sent, {profiled:.2} of it named:");
    for (name, time, runs) in times.iter().take(25) {
        let ms = time.as_secs_f64() * 1000.0 / f64::from(sent);
        println!("  {ms:>6.3} ms {:>5.1}%  {:>7} runs  {name}", ms * 100.0 / features, runs);
    }
    timing::profile::record(false);
    timing::measure(false);
}
