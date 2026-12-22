//! Where generation's time goes, for the benches. Off until a bench turns it on, when each
//! stage's own time, without the stages it waited on, adds up across threads.

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Stage {
    Climate,
    Density,
    Fill,
    Biomes,
    Surface,
    Carvers,
    Structures,
    Features,
    Finish,
    Pack,
    Store,
}

pub const STAGES: [Stage; 11] = [
    Stage::Climate,
    Stage::Density,
    Stage::Fill,
    Stage::Biomes,
    Stage::Surface,
    Stage::Carvers,
    Stage::Structures,
    Stage::Features,
    Stage::Finish,
    Stage::Pack,
    Stage::Store,
];

static ON: AtomicBool = AtomicBool::new(false);
static NANOS: [AtomicU64; STAGES.len()] = [const { AtomicU64::new(0) }; STAGES.len()];
static RUNS: [AtomicU64; STAGES.len()] = [const { AtomicU64::new(0) }; STAGES.len()];

thread_local! {
    /// The time the stages inside the running one have taken.
    static INNER: Cell<u64> = const { Cell::new(0) };
    /// The stage running on this thread, as `Stage as usize + 1`, 0 outside every stage.
    static CURRENT: Cell<usize> = const { Cell::new(0) };
}

/// The time threads spent waiting for a result another thread was building.
static WAITED: AtomicU64 = AtomicU64::new(0);
static WAITS: AtomicU64 = AtomicU64::new(0);

/// The per-chunk results the generator keeps, whose builds are counted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kept {
    /// Carved terrain, without structures.
    Raw,
    /// Terrain with its structures, which decoration starts from.
    Base,
    /// A chunk after the origins of phase 0, 1 or 2.
    Staged(u8),
    /// One origin's placements.
    Writes,
}

/// How many times each result was built, by chunk.
static BUILT: Mutex<Option<HashMap<(Kept, (i32, i32)), u32>>> = Mutex::new(None);

/// Turns the timers on or off, from zero.
pub fn measure(on: bool) {
    ON.store(on, Ordering::Relaxed);
    NANOS.iter().chain(&RUNS).for_each(|count| count.store(0, Ordering::Relaxed));
    WAITED.store(0, Ordering::Relaxed);
    WAITS.store(0, Ordering::Relaxed);
    *WAITS_BY.lock().unwrap_or_else(|poison| poison.into_inner()) = None;
    *BUILT.lock().unwrap_or_else(|poison| poison.into_inner()) = on.then(HashMap::new);
}

/// Whether the benches are measuring.
pub fn measuring() -> bool {
    ON.load(Ordering::Relaxed)
}

/// Counts a build of a kept result.
pub fn built(kept: Kept, chunk: (i32, i32)) {
    if !ON.load(Ordering::Relaxed) {
        return;
    }
    let mut built = BUILT.lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(built) = built.as_mut() {
        *built.entry((kept, chunk)).or_default() += 1;
    }
}

/// Each chunk's builds of each kept result so far.
pub fn builds() -> HashMap<(Kept, (i32, i32)), u32> {
    BUILT.lock().unwrap_or_else(|poison| poison.into_inner()).clone().unwrap_or_default()
}

/// Builds of `kept` against the chunks built: 1.00 when none was built twice.
pub fn rebuilds(kept: Kept) -> (usize, u32) {
    let builds = builds();
    let mine = builds.iter().filter(|((k, _), _)| *k == kept);
    let (chunks, total) = mine.fold((0, 0), |(chunks, total), (_, n)| (chunks + 1, total + n));
    (chunks, total)
}

/// Runs `wait`, a thread waiting for another's result, timed apart from the stage it's in.
pub fn waiting<R>(wait: impl FnOnce() -> R) -> R {
    if !ON.load(Ordering::Relaxed) {
        return wait();
    }
    let start = Instant::now();
    let result = wait();
    let nanos = start.elapsed().as_nanos() as u64;
    WAITED.fetch_add(nanos, Ordering::Relaxed);
    WAITS.fetch_add(1, Ordering::Relaxed);
    INNER.set(INNER.get() + nanos);
    result
}

/// The waits by the stage the waiting thread was in and what it waited for.
static WAITS_BY: Mutex<Option<HashMap<(Option<Stage>, &'static str), (u64, u64)>>> = Mutex::new(None);

/// As [`waiting`], noting what the thread waited for.
pub fn waiting_for<R>(what: &'static str, wait: impl FnOnce() -> R) -> R {
    if !ON.load(Ordering::Relaxed) {
        return wait();
    }
    let start = Instant::now();
    let result = waiting(wait);
    let nanos = start.elapsed().as_nanos() as u64;
    let mut by = WAITS_BY.lock().unwrap_or_else(|poison| poison.into_inner());
    let entry = by.get_or_insert_with(HashMap::new).entry((current(), what)).or_default();
    entry.0 += nanos;
    entry.1 += 1;
    result
}

/// The waits so far by the waiting thread's stage and what it waited for: time and count, the
/// longest first.
pub fn waits_by() -> Vec<(Option<Stage>, &'static str, Duration, u64)> {
    let by = WAITS_BY.lock().unwrap_or_else(|poison| poison.into_inner());
    let mut waits: Vec<_> =
        by.iter().flatten().map(|(&(stage, what), &(nanos, n))| (stage, what, Duration::from_nanos(nanos), n)).collect();
    waits.sort_by(|a, b| b.2.cmp(&a.2));
    waits
}

/// The time spent waiting on other threads, and how many waits.
pub fn waited() -> (Duration, u64) {
    (Duration::from_nanos(WAITED.load(Ordering::Relaxed)), WAITS.load(Ordering::Relaxed))
}

/// The stage running on this thread, for a bench's allocation counts. Never allocates.
pub fn current() -> Option<Stage> {
    CURRENT.try_with(Cell::get).ok().and_then(|n| n.checked_sub(1)).map(|n| STAGES[n])
}

/// Each stage's time so far, and how many times it ran.
pub fn totals() -> Vec<(Stage, Duration, u64)> {
    let time = |stage: Stage| Duration::from_nanos(NANOS[stage as usize].load(Ordering::Relaxed));
    let runs = |stage: Stage| RUNS[stage as usize].load(Ordering::Relaxed);
    STAGES.iter().map(|&stage| (stage, time(stage), runs(stage))).collect()
}

/// The totals as a line, in milliseconds a chunk and runs a chunk over `chunks` chunks.
pub fn summary(chunks: usize) -> String {
    let chunks = chunks as f64;
    let stages: Vec<String> = (totals().iter())
        .filter(|(_, _, runs)| *runs > 0)
        .map(|(stage, time, runs)| {
            format!("{stage:?} {:.2} x{:.1}", time.as_secs_f64() * 1000.0 / chunks, *runs as f64 / chunks)
        })
        .collect();
    stages.join(", ")
}

/// Times a stage until it's dropped.
pub struct Timed {
    stage: Stage,
    start: Instant,
    outer: u64,
    outer_stage: usize,
}

pub fn time(stage: Stage) -> Option<Timed> {
    if !ON.load(Ordering::Relaxed) {
        return None;
    }
    let outer_stage = CURRENT.replace(stage as usize + 1);
    Some(Timed { stage, start: Instant::now(), outer: INNER.replace(0), outer_stage })
}

impl Drop for Timed {
    fn drop(&mut self) {
        let whole = self.start.elapsed().as_nanos() as u64;
        let own = whole.saturating_sub(INNER.get());
        NANOS[self.stage as usize].fetch_add(own, Ordering::Relaxed);
        RUNS[self.stage as usize].fetch_add(1, Ordering::Relaxed);
        INNER.set(self.outer + whole);
        CURRENT.set(self.outer_stage);
    }
}

/// Which sections of each chunk decoration read or wrote, for the bench that asks how much of
/// the terrain beyond the view is ever looked at. Off unless a bench turns it on; one thread's.
pub mod sections {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicBool, Ordering};

    static ON: AtomicBool = AtomicBool::new(false);

    thread_local! {
        /// Each chunk's sections read and written, a bit a section.
        static TOUCHED: RefCell<HashMap<(i32, i32), (u32, u32)>> = RefCell::new(HashMap::new());
    }

    pub fn record(on: bool) {
        ON.store(on, Ordering::Relaxed);
        TOUCHED.with(|touched| touched.borrow_mut().clear());
    }

    #[inline]
    pub fn read(chunk: (i32, i32), section: usize) {
        if ON.load(Ordering::Relaxed) {
            TOUCHED.with(|touched| touched.borrow_mut().entry(chunk).or_default().0 |= 1 << section);
        }
    }

    #[inline]
    pub fn wrote(chunk: (i32, i32), section: usize) {
        if ON.load(Ordering::Relaxed) {
            TOUCHED.with(|touched| touched.borrow_mut().entry(chunk).or_default().1 |= 1 << section);
        }
    }

    /// This thread's sections read and written so far, by chunk.
    pub fn touched() -> HashMap<(i32, i32), (u32, u32)> {
        TOUCHED.with(|touched| touched.borrow().clone())
    }
}

/// Time by name inside a stage, as by feature rule within the decoration, for a bench to say
/// what a stage's time is made of. Off unless a bench turns it on.
pub mod profile {
    use std::collections::HashMap;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    static ON: AtomicBool = AtomicBool::new(false);
    static TIMES: Mutex<Option<HashMap<String, (Duration, u64)>>> = Mutex::new(None);

    pub fn record(on: bool) {
        ON.store(on, Ordering::Relaxed);
        *TIMES.lock().unwrap_or_else(|poison| poison.into_inner()) = on.then(HashMap::new);
    }

    pub struct Timed<'a> {
        name: &'a str,
        start: Instant,
    }

    pub fn time(name: &str) -> Option<Timed<'_>> {
        ON.load(Ordering::Relaxed).then(|| Timed { name, start: Instant::now() })
    }

    impl Drop for Timed<'_> {
        fn drop(&mut self) {
            let took = self.start.elapsed();
            let mut times = TIMES.lock().unwrap_or_else(|poison| poison.into_inner());
            if let Some(times) = times.as_mut() {
                let entry = times.entry(self.name.to_string()).or_default();
                entry.0 += took;
                entry.1 += 1;
            }
        }
    }

    /// Every name's time and runs, the longest first.
    pub fn times() -> Vec<(String, Duration, u64)> {
        let times = TIMES.lock().unwrap_or_else(|poison| poison.into_inner());
        let mut times: Vec<_> = (times.iter().flatten())
            .map(|(name, &(time, runs))| (name.clone(), time, runs))
            .collect();
        times.sort_by(|a, b| b.1.cmp(&a.1));
        times
    }
}
