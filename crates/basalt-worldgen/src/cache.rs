//! Per-chunk results that several threads may want at once. Each is built once, with the others
//! waiting for it rather than building their own copy, or, asking with `try_get`, going on to
//! something else they need first.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

/// What a thread calls before it sleeps until another thread's result is built, and once it
/// has it.
static WAITS: OnceLock<(fn(), fn())> = OnceLock::new();

/// Has every thread about to wait for a result another thread is building call `begin`, and
/// `end` once it has it, so whoever runs the threads can give its core to another meanwhile.
/// The first call sets them for good.
pub fn on_wait(begin: fn(), end: fn()) {
    let _ = WAITS.set((begin, end));
}

fn waiting<R>(what: &'static str, wait: impl FnOnce() -> R) -> R {
    let Some((begin, end)) = WAITS.get() else { return crate::timing::waiting_for(what, wait) };
    begin();
    let result = crate::timing::waiting_for(what, wait);
    end();
    result
}

/// One chunk's result, built by whichever thread asks first.
type Slot<T> = Arc<Cell<T>>;

struct Cell<T> {
    value: OnceLock<Arc<T>>,
    /// A thread has started building it.
    claimed: AtomicBool,
    /// The heap bytes its builder said it holds, beyond what it shares with results it was
    /// made from. Only changed under its shard's lock.
    bytes: AtomicUsize,
}

impl<T> Default for Cell<T> {
    fn default() -> Self {
        Self { value: OnceLock::new(), claimed: AtomicBool::new(false), bytes: AtomicUsize::new(0) }
    }
}

struct Entry<T> {
    slot: Slot<T>,
    /// How many more readers are known to want it, `usize::MAX` when nobody counts.
    uses: usize,
}

/// Results in two generations: once the newer holds half the limit it becomes the older and the
/// old older is dropped, so whatever was asked for lately stays.
struct Generations<T> {
    newer: HashMap<(i32, i32), Entry<T>>,
    older: HashMap<(i32, i32), Entry<T>>,
}

/// Split over several locks by chunk, as every thread generating asks all the time.
pub(crate) struct ChunkCache<T> {
    shards: [Mutex<Generations<T>>; SHARDS],
    /// The bytes every entry kept holds: its own size and what its builder weighed.
    total: AtomicUsize,
    /// While the benches measure, why each chunk let go was let go, and how many built again
    /// after each reason.
    gone: Mutex<(HashMap<(i32, i32), Gone>, [u64; 4])>,
    /// What the benches' wait counts call it.
    name: &'static str,
}

/// Why a result was let go, for the benches to say what a rebuild came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gone {
    /// The cache's older generation was dropped: it had no room.
    Room,
    /// `forget_far`: no player or chunk on its way was near.
    Far,
    /// Its counted readers were all done.
    Read,
    /// The budget trimmed it.
    Budget,
}

const SHARDS: usize = 16;

impl<T> Default for ChunkCache<T> {
    fn default() -> Self {
        Self {
            shards: std::array::from_fn(|_| {
                Mutex::new(Generations { newer: HashMap::new(), older: HashMap::new() })
            }),
            total: AtomicUsize::new(0),
            gone: Mutex::new((HashMap::new(), [0; 4])),
            name: "",
        }
    }
}

impl<T> ChunkCache<T> {
    /// A cache the benches' wait counts call `name`.
    pub(crate) fn named(name: &'static str) -> Self {
        Self { name, ..Self::default() }
    }
}

/// The bytes an entry counts for.
fn weight<T>(entry: &Entry<T>) -> usize {
    size_of::<Entry<T>>() + size_of::<T>() + entry.slot.bytes.load(Ordering::Relaxed)
}

impl<T> ChunkCache<T> {
    /// The result for `key`, building it if no thread has. At most `limit` results are kept.
    pub(crate) fn get(&self, key: (i32, i32), limit: usize, build: impl FnOnce() -> T) -> Arc<T> {
        self.get_shared(key, limit, || Arc::new(build()))
    }

    /// As `get`, for a result that may be shared with another cache.
    pub(crate) fn get_shared(
        &self,
        key: (i32, i32),
        limit: usize,
        build: impl FnOnce() -> Arc<T>,
    ) -> Arc<T> {
        self.get_counted(key, limit, usize::MAX, build)
    }

    /// As `get_shared`, but none while another thread is building it: see `try_get_counted`.
    pub(crate) fn try_get_shared(
        &self,
        key: (i32, i32),
        limit: usize,
        build: impl FnOnce() -> Arc<T>,
    ) -> Option<Arc<T>> {
        self.try_get_counted(key, limit, usize::MAX, build)
    }

    /// As `get_shared`, for a result `uses` readers will `release`, after which it's dropped.
    pub(crate) fn get_counted(
        &self,
        key: (i32, i32),
        limit: usize,
        uses: usize,
        build: impl FnOnce() -> Arc<T>,
    ) -> Arc<T> {
        let cell = self.cell(key, limit, uses);
        if cell.value.get().is_none() && cell.claimed.swap(true, Ordering::Relaxed) {
            return waiting(self.name, || cell.value.get_or_init(build).clone());
        }
        cell.value.get_or_init(build).clone()
    }

    /// Whether `key`'s result is built or being built, without keeping a place for it.
    pub(crate) fn has(&self, key: (i32, i32)) -> bool {
        let cache = self.shard(key);
        let entry = cache.newer.get(&key).or_else(|| cache.older.get(&key));
        entry.is_some_and(|entry| entry.slot.value.get().is_some() || entry.slot.claimed.load(Ordering::Relaxed))
    }

    /// As `get_counted`, but none while another thread is building it, rather than waiting:
    /// the caller makes what else it needs first, and asks again with `get_counted` after.
    pub(crate) fn try_get_counted(
        &self,
        key: (i32, i32),
        limit: usize,
        uses: usize,
        build: impl FnOnce() -> Arc<T>,
    ) -> Option<Arc<T>> {
        let cell = self.cell(key, limit, uses);
        if let Some(value) = cell.value.get() {
            return Some(value.clone());
        }
        if cell.claimed.swap(true, Ordering::Relaxed) {
            return None;
        }
        Some(cell.value.get_or_init(build).clone())
    }

    fn shard(&self, key: (i32, i32)) -> std::sync::MutexGuard<'_, Generations<T>> {
        let shard = key.0.wrapping_mul(5).wrapping_add(key.1) as usize % SHARDS;
        self.shards[shard].lock().unwrap_or_else(|poison| poison.into_inner())
    }

    fn cell(&self, key: (i32, i32), limit: usize, uses: usize) -> Slot<T> {
        let mut cache = self.shard(key);
        if let Some(entry) = cache.newer.get(&key) {
            return entry.slot.clone();
        }
        let entry = match cache.older.remove(&key) {
            Some(entry) => entry,
            None => {
                let entry = Entry { slot: Slot::default(), uses };
                self.total.fetch_add(weight(&entry), Ordering::Relaxed);
                self.rebuilding(key);
                entry
            }
        };
        if cache.newer.len() >= (limit / SHARDS / 2).max(1) {
            let dropped: usize = cache.older.values().map(weight).sum();
            self.total.fetch_sub(dropped, Ordering::Relaxed);
            self.went(cache.older.keys().copied(), Gone::Room);
            cache.older = std::mem::take(&mut cache.newer);
        }
        let slot = entry.slot.clone();
        cache.newer.insert(key, entry);
        slot
    }

    /// Every result built and still kept.
    pub(crate) fn values(&self) -> Vec<Arc<T>> {
        let mut values = Vec::new();
        for shard in &self.shards {
            let cache = shard.lock().unwrap_or_else(|poison| poison.into_inner());
            for entry in cache.newer.values().chain(cache.older.values()) {
                values.extend(entry.slot.value.get().cloned());
            }
        }
        values
    }

    /// Notes why `keys` were let go, while the benches measure.
    fn went(&self, keys: impl Iterator<Item = (i32, i32)>, why: Gone) {
        if !crate::timing::measuring() {
            return;
        }
        let mut gone = self.gone.lock().unwrap_or_else(|poison| poison.into_inner());
        gone.0.extend(keys.map(|key| (key, why)));
    }

    /// A chunk is being made anew: counts why, if it was let go before.
    fn rebuilding(&self, key: (i32, i32)) {
        if !crate::timing::measuring() {
            return;
        }
        let mut gone = self.gone.lock().unwrap_or_else(|poison| poison.into_inner());
        if let Some(why) = gone.0.remove(&key) {
            gone.1[why as usize] += 1;
        }
    }

    /// How many results were built again after being let go for no room, for being far, for
    /// being read out, and by the budget.
    pub(crate) fn rebuild_causes(&self) -> [u64; 4] {
        self.gone.lock().unwrap_or_else(|poison| poison.into_inner()).1
    }

    /// Records what the result being built for `key` holds on the heap, for the budget.
    pub(crate) fn weigh(&self, key: (i32, i32), bytes: usize) {
        let cache = self.shard(key);
        let entry = cache.newer.get(&key).or_else(|| cache.older.get(&key));
        if let Some(entry) = entry {
            let before = entry.slot.bytes.swap(bytes, Ordering::Relaxed);
            self.total.fetch_add(bytes, Ordering::Relaxed);
            self.total.fetch_sub(before, Ordering::Relaxed);
        }
    }

    /// The bytes everything kept holds.
    pub(crate) fn len(&self) -> usize {
        let len = |shard: &Mutex<Generations<T>>| {
            let cache = shard.lock().unwrap_or_else(|poison| poison.into_inner());
            cache.newer.len() + cache.older.len()
        };
        self.shards.iter().map(len).sum()
    }

    pub(crate) fn bytes(&self) -> usize {
        self.total.load(Ordering::Relaxed)
    }

    /// Every chunk kept, with the bytes it counts for.
    pub(crate) fn weighted(&self) -> Vec<((i32, i32), usize)> {
        let mut weighted = Vec::new();
        for shard in &self.shards {
            let cache = shard.lock().unwrap_or_else(|poison| poison.into_inner());
            let entries = cache.newer.iter().chain(cache.older.iter());
            weighted.extend(entries.map(|(&key, entry)| (key, weight(entry))));
        }
        weighted
    }

    /// Forgets the results of the chunks `keep` turns down, and says the bytes they counted
    /// for. They're dropped once the lock is let go, so other threads needn't wait on the
    /// freeing.
    pub(crate) fn retain(&self, keep: impl Fn((i32, i32)) -> bool) -> usize {
        let mut freed = 0;
        for shard in &self.shards {
            let mut gone = Vec::new();
            let mut cache = shard.lock().unwrap_or_else(|poison| poison.into_inner());
            let Generations { newer, older } = &mut *cache;
            for generation in [newer, older] {
                gone.extend(generation.extract_if(|&key, _| !keep(key)));
            }
            let dropped: usize = gone.iter().map(|(_, entry)| weight(entry)).sum();
            self.total.fetch_sub(dropped, Ordering::Relaxed);
            self.went(gone.iter().map(|(key, _)| *key), Gone::Far);
            freed += dropped;
            drop(cache);
            drop(gone);
        }
        freed
    }

    /// Forgets the result of one chunk, and says the bytes it counted for.
    pub(crate) fn evict(&self, key: (i32, i32)) -> usize {
        let mut cache = self.shard(key);
        let gone = cache.newer.remove(&key).or_else(|| cache.older.remove(&key));
        let dropped = gone.as_ref().map_or(0, weight);
        self.total.fetch_sub(dropped, Ordering::Relaxed);
        drop(cache);
        if gone.is_some() {
            self.went(std::iter::once(key), Gone::Budget);
        }
        dropped
    }

    /// One reader of a counted result is done with it.
    pub(crate) fn release(&self, key: (i32, i32)) {
        let mut cache = self.shard(key);
        let Generations { newer, older } = &mut *cache;
        for generation in [newer, older] {
            if let Some(entry) = generation.get_mut(&key) {
                entry.uses = entry.uses.saturating_sub(1);
                if entry.uses == 0
                    && let Some(entry) = generation.remove(&key)
                {
                    self.total.fetch_sub(weight(&entry), Ordering::Relaxed);
                    self.went(std::iter::once(key), Gone::Read);
                }
                return;
            }
        }
    }
}
