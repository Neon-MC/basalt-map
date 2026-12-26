//! Pool de trabalhadores em background para geração e cache em disco de tiles 2D.
//!
//! A geração de cada tile usa o mesmo `WorldGenerator` compartilhado entre os
//! trabalhadores (o motor Bedrock do Basalt já é seguro para várias threads).
//! A gravação dos tiles em disco acontece numa thread própria, fora do caminho
//! crítico de geração, e pedidos de uma época antiga (nível, seed ou dimensão
//! que mudou) são descartados antes de gastar CPU.

use bm_core::BlockDelta;
use bm_map::{compose_tile, TileBuffer, TileKey};
use bm_storage::FileTileDiskCache;
#[cfg(feature = "basalt-2d")]
use bm_worldgen::Basalt2dGenerator;
#[cfg(not(feature = "basalt-2d"))]
use bm_worldgen::PlaceholderWorldGenerator;
use bm_worldgen::WorldGenerator;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

/// Máximo de trabalhadores de geração de tiles em paralelo.
pub const MAX_TILE_WORKERS: usize = 4;

/// Capacidade da fila de gravação em disco (cada tile tem 256 KiB).
///
/// Quando a fila enche, a gravação é descartada: o tile continua sendo
/// entregue à UI e será gerado de novo no próximo uso se não estiver em cache.
const DISK_WRITE_QUEUE: usize = 32;

/// Pedido enviado pela UI para geração fora da thread principal.
pub struct TileJob {
    /// Identificação do tile desejado.
    pub key: TileKey,
    /// Deltas do servidor pertencentes a este tile.
    pub deltas: Vec<BlockDelta>,
}

/// Pedido com a época em que foi enviado, usado para descartar trabalho velho.
struct QueuedJob {
    epoch: u64,
    job: TileJob,
}

/// Resultado retornado pelo pool de trabalhadores.
pub struct TileResult {
    /// Chave do tile concluído.
    pub key: TileKey,
    /// Buffer RGBA pronto para uso no cache em memória; `None` quando o pedido
    /// foi cancelado por uma troca de época antes de começar.
    pub buffer: Option<TileBuffer>,
}

/// Trabalho de gravação assíncrona de um tile em disco.
struct DiskWrite {
    key: TileKey,
    rgba: Vec<u8>,
}

/// Quantos trabalhadores usar para `cores` núcleos lógicos: deixa pelo menos
/// um núcleo livre para a UI e o sync, e limita o total a [`MAX_TILE_WORKERS`].
pub fn worker_count_for_cores(cores: usize) -> usize {
    cores.saturating_sub(1).clamp(1, MAX_TILE_WORKERS)
}

fn detected_cores() -> usize {
    thread::available_parallelism().map_or(2, |n| n.get())
}

fn make_generator() -> Arc<dyn WorldGenerator> {
    #[cfg(feature = "basalt-2d")]
    {
        Arc::new(Basalt2dGenerator::new())
    }
    #[cfg(not(feature = "basalt-2d"))]
    {
        Arc::new(PlaceholderWorldGenerator)
    }
}

/// Gera um tile ou o lê do cache em disco. Tiles novos sem deltas são
/// enviados para gravação assíncrona; tiles com deltas não poluem o cache base.
fn generate_tile(
    generator: &dyn WorldGenerator,
    disk_cache: &FileTileDiskCache,
    job: &TileJob,
    disk_writes: &SyncSender<DiskWrite>,
) -> TileBuffer {
    if !job.deltas.is_empty() {
        return compose_tile(generator, job.key, &job.deltas);
    }
    if let Some(raw) =
        disk_cache.load_at_level(job.key.seed, job.key.dimension, job.key.pos, job.key.level)
    {
        if let Some(buffer) = TileBuffer::from_raw(raw) {
            return buffer;
        }
    }
    let fresh = compose_tile(generator, job.key, &[]);
    let _ = disk_writes.try_send(DiskWrite {
        key: job.key,
        rgba: fresh.as_bytes().to_vec(),
    });
    fresh
}

fn run_worker(
    generator: Arc<dyn WorldGenerator>,
    disk_cache: FileTileDiskCache,
    jobs: Arc<Mutex<Receiver<QueuedJob>>>,
    results: Sender<TileResult>,
    epoch: Arc<AtomicU64>,
    disk_writes: SyncSender<DiskWrite>,
) {
    loop {
        let queued = {
            let Ok(receiver) = jobs.lock() else {
                break;
            };
            match receiver.recv() {
                Ok(queued) => queued,
                Err(_) => break,
            }
        };
        let buffer = if queued.epoch != epoch.load(Ordering::Acquire) {
            None
        } else {
            Some(generate_tile(
                generator.as_ref(),
                &disk_cache,
                &queued.job,
                &disk_writes,
            ))
        };
        if results
            .send(TileResult {
                key: queued.job.key,
                buffer,
            })
            .is_err()
        {
            break;
        }
    }
}

fn run_disk_writer(disk_cache: FileTileDiskCache, writes: Receiver<DiskWrite>) {
    while let Ok(write) = writes.recv() {
        let _ = disk_cache.save_at_level(
            write.key.seed,
            write.key.dimension,
            write.key.pos,
            write.key.level,
            &write.rgba,
        );
    }
}

/// Pool de trabalhadores de geração de tiles e do gravador em disco.
pub struct TileWorker {
    tx: Sender<QueuedJob>,
    rx: Receiver<TileResult>,
    epoch: Arc<AtomicU64>,
    workers: usize,
    _handles: Vec<JoinHandle<()>>,
}

impl TileWorker {
    /// Inicia o pool com a quantidade de trabalhadores adequada aos núcleos
    /// disponíveis, usando `disk_cache` para persistir apenas o terreno base.
    pub fn spawn(disk_cache: FileTileDiskCache) -> Self {
        Self::spawn_with_generator(
            disk_cache,
            make_generator(),
            worker_count_for_cores(detected_cores()),
        )
    }

    fn spawn_with_generator(
        disk_cache: FileTileDiskCache,
        generator: Arc<dyn WorldGenerator>,
        workers: usize,
    ) -> Self {
        let requested_workers = workers.max(1);
        let (job_tx, job_rx) = mpsc::channel::<QueuedJob>();
        let (res_tx, res_rx) = mpsc::channel::<TileResult>();
        let (disk_tx, disk_rx) = mpsc::sync_channel::<DiskWrite>(DISK_WRITE_QUEUE);
        let epoch = Arc::new(AtomicU64::new(0));
        let job_rx = Arc::new(Mutex::new(job_rx));
        let mut handles = Vec::with_capacity(workers + 1);

        match thread::Builder::new()
            .name("bm-tile-disk".to_string())
            .spawn({
                let disk_cache = disk_cache.clone();
                move || run_disk_writer(disk_cache, disk_rx)
            }) {
            Ok(handle) => handles.push(handle),
            Err(_) => {
                // Sem thread de disco, os trabalhadores apenas não persistem
                // tiles novos; a geração e a entrega à UI continuam funcionando.
            }
        }

        let mut spawned_workers = 0usize;
        for index in 0..requested_workers {
            let generator = Arc::clone(&generator);
            let disk_cache = disk_cache.clone();
            let job_rx = Arc::clone(&job_rx);
            let res_tx = res_tx.clone();
            let epoch = Arc::clone(&epoch);
            let disk_tx = disk_tx.clone();
            let spawned = thread::Builder::new()
                .name(format!("bm-tile-worker-{index}"))
                .spawn(move || {
                    run_worker(generator, disk_cache, job_rx, res_tx, epoch, disk_tx);
                });
            if let Ok(handle) = spawned {
                handles.push(handle);
                spawned_workers += 1;
            }
        }
        drop(res_tx);
        drop(disk_tx);

        Self {
            tx: job_tx,
            rx: res_rx,
            epoch,
            // Se alguma thread não pôde ser criada, o limite de pedidos em voo
            // segue os trabalhadores que existem de fato.
            workers: spawned_workers,
            _handles: handles,
        }
    }

    /// Quantidade máxima de pedidos em voo para manter todos os trabalhadores
    /// ocupados mesmo entre duas drenagens de resultados.
    pub fn max_in_flight(&self) -> usize {
        self.workers.saturating_mul(2).max(1)
    }

    /// Marca o início de uma nova época: pedidos já na fila ou em voo deixam
    /// de gerar tiles e retornam cancelados, liberando espaço para os novos.
    pub fn bump_epoch(&self) -> u64 {
        self.epoch.fetch_add(1, Ordering::AcqRel) + 1
    }

    /// Envia um trabalho de tile para a fila do pool, carimbando a época atual.
    ///
    /// Devolve `false` quando nenhum trabalhador foi criado, para a UI devolver
    /// o tile à fila em vez de esperar por um resultado que não viria.
    pub fn submit(&self, job: TileJob) -> bool {
        if self.workers == 0 {
            return false;
        }
        let queued = QueuedJob {
            epoch: self.epoch.load(Ordering::Acquire),
            job,
        };
        self.tx.send(queued).is_ok()
    }

    /// Coleta todos os tiles já finalizados sem bloquear a thread de UI.
    pub fn drain_ready(&self) -> Vec<TileResult> {
        let mut ready = Vec::new();
        loop {
            match self.rx.try_recv() {
                Ok(item) => ready.push(item),
                Err(TryRecvError::Empty) | Err(TryRecvError::Disconnected) => break,
            }
        }
        ready
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bm_core::{Dimension, Seed, TilePos};
    use bm_map::MAX_TILE_LEVEL;
    use bm_worldgen::SurfaceSample;
    use std::sync::atomic::{AtomicBool, AtomicUsize};
    use std::sync::Condvar;
    use std::time::{Duration, Instant};

    fn tile_key(tx: i32, tz: i32) -> TileKey {
        TileKey::new(Seed(7), Dimension::Overworld, TilePos::new(tx, tz))
    }

    #[test]
    fn worker_count_leaves_a_core_for_ui_and_caps_at_four() {
        assert_eq!(worker_count_for_cores(1), 1);
        assert_eq!(worker_count_for_cores(2), 1);
        assert_eq!(worker_count_for_cores(4), 3);
        assert_eq!(worker_count_for_cores(8), 4);
        assert_eq!(worker_count_for_cores(16), 4);
    }

    struct CountedGenerator {
        cells: AtomicUsize,
    }

    impl WorldGenerator for CountedGenerator {
        fn sample_surface(
            &self,
            _seed: Seed,
            _dimension: Dimension,
            _x: i32,
            _z: i32,
        ) -> SurfaceSample {
            SurfaceSample {
                biome_id: 1,
                height: 64,
                base_color_rgba: 0x4080_40FF,
            }
        }

        fn sample_surface_cell(
            &self,
            _seed: Seed,
            _dimension: Dimension,
            _cell_x: i32,
            _cell_z: i32,
        ) -> SurfaceSample {
            self.cells.fetch_add(1, Ordering::Relaxed);
            SurfaceSample {
                biome_id: 1,
                height: 64,
                base_color_rgba: 0x4080_40FF,
            }
        }
    }

    fn temp_cache(name: &str) -> FileTileDiskCache {
        let dir = std::env::temp_dir().join(format!(
            "bm-app-worker-test-{}-{}-{}",
            name,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        FileTileDiskCache::new(dir, "test")
    }

    fn recv_with_timeout(worker: &TileWorker, timeout: Duration) -> Vec<TileResult> {
        let deadline = Instant::now() + timeout;
        loop {
            let ready = worker.drain_ready();
            if !ready.is_empty() {
                return ready;
            }
            if Instant::now() >= deadline {
                panic!("tempo esgotado esperando resultado do pool");
            }
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn pool_generates_tiles_in_parallel_and_persists_them() {
        // Dois trabalhadores precisam amostrar ao mesmo tempo; com um único
        // trabalhador a espera estoura e `saw_parallel` fica falso.
        struct RendezvousGenerator {
            waiting: AtomicUsize,
            saw_parallel: AtomicBool,
            wake_lock: Mutex<()>,
            wake: Condvar,
        }

        impl WorldGenerator for RendezvousGenerator {
            fn sample_surface(
                &self,
                _seed: Seed,
                _dimension: Dimension,
                _x: i32,
                _z: i32,
            ) -> SurfaceSample {
                SurfaceSample {
                    biome_id: 1,
                    height: 64,
                    base_color_rgba: 0x4080_40FF,
                }
            }

            fn sample_surface_cell(
                &self,
                _seed: Seed,
                _dimension: Dimension,
                _cell_x: i32,
                _cell_z: i32,
            ) -> SurfaceSample {
                let waiting = self.waiting.fetch_add(1, Ordering::AcqRel) + 1;
                if waiting >= 2 {
                    self.saw_parallel.store(true, Ordering::Release);
                    let _guard = self.wake_lock.lock().unwrap();
                    self.wake.notify_all();
                } else {
                    let deadline = Instant::now() + Duration::from_secs(2);
                    let mut guard = self.wake_lock.lock().unwrap();
                    while !self.saw_parallel.load(Ordering::Acquire) {
                        let left = deadline.saturating_duration_since(Instant::now());
                        if left.is_zero() {
                            break;
                        }
                        let (next, _) = self.wake.wait_timeout(guard, left).unwrap();
                        guard = next;
                    }
                }
                self.waiting.fetch_sub(1, Ordering::AcqRel);
                SurfaceSample {
                    biome_id: 1,
                    height: 64,
                    base_color_rgba: 0x4080_40FF,
                }
            }
        }

        let concrete = Arc::new(RendezvousGenerator {
            waiting: AtomicUsize::new(0),
            saw_parallel: AtomicBool::new(false),
            wake_lock: Mutex::new(()),
            wake: Condvar::new(),
        });
        let generator: Arc<dyn WorldGenerator> = concrete.clone();
        let cache = temp_cache("parallel");
        let worker = TileWorker::spawn_with_generator(cache.clone(), generator, 2);
        assert_eq!(worker.max_in_flight(), 4);

        let keys = [tile_key(0, 0), tile_key(1, 0)];
        for key in keys {
            assert!(worker.submit(TileJob {
                key,
                deltas: Vec::new(),
            }));
        }
        let mut received = Vec::new();
        while received.len() < keys.len() {
            received.extend(recv_with_timeout(&worker, Duration::from_secs(5)));
        }
        assert!(
            concrete.saw_parallel.load(Ordering::Acquire),
            "os dois trabalhadores devem amostrar em paralelo"
        );
        for item in &received {
            assert!(item.buffer.is_some());
        }

        // A gravação em disco é assíncrona; espera o arquivo aparecer.
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let persisted = keys
                .iter()
                .all(|key| cache.load(key.seed, key.dimension, key.pos).is_some());
            if persisted {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "tile não foi persistido pelo gravador assíncrono"
            );
            thread::sleep(Duration::from_millis(5));
        }
    }

    /// Benchmark manual do gerador real (fora do CI por ser sensível à máquina):
    /// `cargo test --release -p bm-app --features desktop,basalt-2d --lib \
    ///  worker::tests::benchmark_real_generator_throughput -- --ignored --nocapture`
    #[cfg(feature = "basalt-2d")]
    #[test]
    #[ignore = "benchmark manual; rodar com --release --ignored --nocapture"]
    fn benchmark_real_generator_throughput() {
        let seed = Seed(123_456_789);
        let keys: Vec<TileKey> = (0..32)
            .map(|i| {
                TileKey::with_level(
                    seed,
                    Dimension::Overworld,
                    TilePos::new(i, 0),
                    MAX_TILE_LEVEL,
                )
            })
            .collect();
        for workers in [1usize, 2, 3, 4] {
            let cache = temp_cache(&format!("bench-{workers}"));
            let worker = TileWorker::spawn_with_generator(cache, make_generator(), workers);
            // Aquece a carga preguiçosa do motor (dados embutidos) fora da medição.
            let warmup = TileKey::with_level(seed, Dimension::Overworld, TilePos::new(0, 99), 0);
            assert!(worker.submit(TileJob {
                key: warmup,
                deltas: Vec::new(),
            }));
            recv_with_timeout(&worker, Duration::from_secs(180));
            let started = Instant::now();
            for key in &keys {
                assert!(worker.submit(TileJob {
                    key: *key,
                    deltas: Vec::new(),
                }));
            }
            let mut done = 0usize;
            while done < keys.len() {
                done += recv_with_timeout(&worker, Duration::from_secs(180)).len();
            }
            let seconds = started.elapsed().as_secs_f64();
            println!(
                "pool: {workers} trabalhador(es), {} tiles em {seconds:.2} s = {:.2} tiles/s ({:.1} ms/tile)",
                keys.len(),
                keys.len() as f64 / seconds,
                seconds * 1000.0 / keys.len() as f64
            );
        }
    }

    #[test]
    fn stale_epoch_jobs_are_cancelled_without_sampling() {
        let generator = Arc::new(CountedGenerator {
            cells: AtomicUsize::new(0),
        });
        let raw_generator = Arc::clone(&generator) as Arc<dyn WorldGenerator>;
        let cache = temp_cache("epoch");
        let worker = TileWorker::spawn_with_generator(cache, raw_generator, 1);

        // Simula um pedido enfileirado antes da troca de nível/seed.
        let old_epoch = worker.epoch.load(Ordering::Acquire);
        worker
            .tx
            .send(QueuedJob {
                epoch: old_epoch,
                job: TileJob {
                    key: tile_key(0, 0),
                    deltas: Vec::new(),
                },
            })
            .unwrap();
        worker.bump_epoch();
        let mut received = Vec::new();
        while received.is_empty() {
            received.extend(recv_with_timeout(&worker, Duration::from_secs(3)));
        }
        assert!(received[0].buffer.is_none());
        assert_eq!(generator.cells.load(Ordering::Relaxed), 0);

        // Pedido novo, após a troca, é gerado normalmente.
        assert!(worker.submit(TileJob {
            key: tile_key(2, 0),
            deltas: Vec::new(),
        }));
        let mut received = Vec::new();
        while received.is_empty() {
            received.extend(recv_with_timeout(&worker, Duration::from_secs(3)));
        }
        assert!(received[0].buffer.is_some());
        assert_eq!(generator.cells.load(Ordering::Relaxed), 65 * 65);
    }
}
