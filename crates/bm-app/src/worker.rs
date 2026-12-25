//! Worker thread em background para geração e cache em disco de tiles 2D.

use bm_core::BlockDelta;
use bm_map::{compose_tile, TileBuffer, TileKey};
use bm_storage::FileTileDiskCache;
#[cfg(feature = "basalt-2d")]
use bm_worldgen::Basalt2dGenerator;
#[cfg(not(feature = "basalt-2d"))]
use bm_worldgen::PlaceholderWorldGenerator;
use bm_worldgen::WorldGenerator;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread::{self, JoinHandle};

/// Pedido enviado pela UI para geração fora da thread principal.
pub struct TileJob {
    /// Identificação do tile desejado.
    pub key: TileKey,
    /// Deltas do servidor pertencentes a este tile.
    pub deltas: Vec<BlockDelta>,
}

/// Resultado retornado pela worker thread.
pub struct TileResult {
    /// Chave do tile concluído.
    pub key: TileKey,
    /// Buffer RGBA pronto para uso no cache em memória.
    pub buffer: TileBuffer,
}

/// Gerenciador de thread única de geração de tiles (evita travar a UI em pan/zoom).
pub struct TileWorker {
    tx: Sender<TileJob>,
    rx: Receiver<TileResult>,
    _handle: Option<JoinHandle<()>>,
}

fn make_generator() -> Box<dyn WorldGenerator> {
    #[cfg(feature = "basalt-2d")]
    {
        Box::new(Basalt2dGenerator::new())
    }
    #[cfg(not(feature = "basalt-2d"))]
    {
        Box::new(PlaceholderWorldGenerator)
    }
}

impl TileWorker {
    /// Inicia a worker thread usando `disk_cache` para persistir apenas o terreno base da seed.
    pub fn spawn(disk_cache: FileTileDiskCache) -> Self {
        let (job_tx, job_rx) = mpsc::channel::<TileJob>();
        let (res_tx, res_rx) = mpsc::channel::<TileResult>();

        let handle = thread::Builder::new()
            .name("bm-tile-worker".to_string())
            .spawn(move || {
                let generator = make_generator();
                while let Ok(job) = job_rx.recv() {
                    let buffer = if job.deltas.is_empty() {
                        if let Some(raw) = disk_cache.load_at_level(
                            job.key.seed,
                            job.key.dimension,
                            job.key.pos,
                            job.key.level,
                        ) {
                            TileBuffer::from_raw(raw).unwrap_or_else(|| {
                                let fresh = compose_tile(generator.as_ref(), job.key, &[]);
                                let _ = disk_cache.save_at_level(
                                    job.key.seed,
                                    job.key.dimension,
                                    job.key.pos,
                                    job.key.level,
                                    fresh.as_bytes(),
                                );
                                fresh
                            })
                        } else {
                            let fresh = compose_tile(generator.as_ref(), job.key, &[]);
                            let _ = disk_cache.save_at_level(
                                job.key.seed,
                                job.key.dimension,
                                job.key.pos,
                                job.key.level,
                                fresh.as_bytes(),
                            );
                            fresh
                        }
                    } else {
                        // Quando há deltas, compõe sobre a seed sem poluir o cache base em disco.
                        compose_tile(generator.as_ref(), job.key, &job.deltas)
                    };

                    if res_tx
                        .send(TileResult {
                            key: job.key,
                            buffer,
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .ok();

        Self {
            tx: job_tx,
            rx: res_rx,
            _handle: handle,
        }
    }

    /// Envia um trabalho de tile para a fila da thread de background.
    pub fn submit(&self, job: TileJob) -> bool {
        self.tx.send(job).is_ok()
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
