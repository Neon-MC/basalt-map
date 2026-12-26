//! Persistência local de configurações, waypoints, deltas e cache de tiles.
//!
//! Usa traits e estruturas enxutas para que testes usem memória pura e a build
//! Android/desktop persista no diretório privado do aplicativo com escrita atômica.

pub mod fs_util;
pub mod tile_cache;

use bm_core::{BlockDelta, BlockPos, Dimension, Seed, TilePos, Waypoint, TILE_BLOCKS};
use fs_util::atomic_write;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use thiserror::Error;

pub use tile_cache::{FileTileDiskCache, RAW_TILE_BYTES};

/// Erros de leitura/gravação no armazenamento local.
#[derive(Debug, Error)]
pub enum StorageError {
    /// Erro de sistema de arquivos.
    #[error("erro de I/O: {0}")]
    Io(#[from] std::io::Error),

    /// Erro ao serializar ou ler JSON.
    #[error("erro de JSON: {0}")]
    Json(#[from] serde_json::Error),

    /// Tamanho inválido de buffer RGBA ao salvar tile em disco.
    #[error("tamanho de tile inválido: esperado {expected} bytes, recebido {actual}")]
    InvalidTileSize {
        /// Tamanho esperado em bytes.
        expected: usize,
        /// Tamanho recebido em bytes.
        actual: usize,
    },
}

/// Modo de conexão salvo pelo usuário.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionMode {
    /// Conexão via relay intermediário (recomendado para hosts externas).
    #[default]
    Relay,
    /// Conexão direta em rede local (LAN/Tailscale).
    DirectLan,
}

/// Preferências persistidas do aplicativo.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppSettings {
    /// Modo de conexão selecionado.
    pub mode: ConnectionMode,
    /// Endpoint HTTP/WS do relay ou host local.
    pub endpoint_url: String,
    /// Token de pareamento (em produção Android, migrar para Android Keystore).
    pub token: String,
    /// Seed manual ou última seed recebida do servidor.
    pub seed: Option<Seed>,
    /// Lista de waypoints locais salvos.
    pub waypoints: Vec<Waypoint>,
}

/// Contrato de persistência das preferências do app.
pub trait SettingsStore: Send + Sync {
    /// Carrega as configurações (ou retorna o padrão se ainda não existir).
    fn load(&self) -> Result<AppSettings, StorageError>;
    /// Persiste as configurações completas.
    fn save(&mut self, settings: &AppSettings) -> Result<(), StorageError>;
}

/// Armazenamento JSON atômico em arquivo local.
#[derive(Clone, Debug)]
pub struct FileSettingsStore {
    path: PathBuf,
}

impl FileSettingsStore {
    /// Cria um store apontando para o caminho informado.
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }
}

impl SettingsStore for FileSettingsStore {
    fn load(&self) -> Result<AppSettings, StorageError> {
        if !self.path.exists() {
            return Ok(AppSettings::default());
        }
        let raw = fs::read_to_string(&self.path)?;
        Ok(serde_json::from_str(&raw)?)
    }

    fn save(&mut self, settings: &AppSettings) -> Result<(), StorageError> {
        let raw = serde_json::to_vec_pretty(settings)?;
        atomic_write(&self.path, &raw)
    }
}

/// Armazenamento em memória para deltas de bloco com ordenação LWW por `(dimension, pos)`.
#[derive(Clone, Debug, Default)]
pub struct InMemoryDeltaStore {
    entries: HashMap<(Dimension, BlockPos), BlockDelta>,
    last_timestamp_ms: Option<i64>,
}

impl InMemoryDeltaStore {
    /// Aplica um delta apenas se ele for mais novo que o já registrado (LWW).
    ///
    /// Empates no mesmo `updated_at_ms` são ignorados (ADR 0007).
    pub fn upsert(&mut self, delta: BlockDelta) -> bool {
        let key = (delta.dimension, delta.pos);
        if let Some(existing) = self.entries.get(&key) {
            if delta.updated_at_ms <= existing.updated_at_ms {
                return false;
            }
        }
        self.last_timestamp_ms = Some(
            self.last_timestamp_ms
                .map_or(delta.updated_at_ms, |cur| cur.max(delta.updated_at_ms)),
        );
        self.entries.insert(key, delta);
        true
    }

    /// Retorna todos os deltas que pertencem a um tile específico de nível `0`.
    pub fn for_tile(&self, dimension: Dimension, tile: TilePos) -> Vec<BlockDelta> {
        self.for_tile_at_level(dimension, tile, 0)
    }

    /// Retorna todos os deltas que caem na área de um tile do nível de escala
    /// informado (`level = 0` cobre `256` blocos; cada nível dobra o lado).
    pub fn for_tile_at_level(
        &self,
        dimension: Dimension,
        tile: TilePos,
        level: u8,
    ) -> Vec<BlockDelta> {
        let span = i64::from(TILE_BLOCKS) << u32::from(level.min(31));
        let x0 = i64::from(tile.x) * span;
        let z0 = i64::from(tile.z) * span;
        let x1 = x0 + span;
        let z1 = z0 + span;
        self.entries
            .values()
            .filter(|d| {
                if d.dimension != dimension {
                    return false;
                }
                let x = i64::from(d.pos.x);
                let z = i64::from(d.pos.z);
                x >= x0 && x < x1 && z >= z0 && z < z1
            })
            .cloned()
            .collect()
    }

    /// Exporta todos os deltas armazenados.
    pub fn all(&self) -> Vec<BlockDelta> {
        self.entries.values().cloned().collect()
    }

    /// Cursor temporal do último delta aplicado.
    pub const fn last_timestamp_ms(&self) -> Option<i64> {
        self.last_timestamp_ms
    }

    /// Quantidade total de colunas/blocos rastreados.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Indica se não há deltas armazenados.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Persistência JSON atômica dos deltas em disco, mantendo índice LWW em memória.
#[derive(Clone, Debug)]
pub struct FileDeltaStore {
    path: PathBuf,
    inner: InMemoryDeltaStore,
}

impl FileDeltaStore {
    /// Abre ou inicializa o store de deltas no caminho informado.
    pub fn open(path: impl Into<PathBuf>) -> Result<Self, StorageError> {
        let path = path.into();
        let mut inner = InMemoryDeltaStore::default();
        if path.exists() {
            let raw = fs::read_to_string(&path)?;
            let loaded: Vec<BlockDelta> = serde_json::from_str(&raw)?;
            for delta in loaded {
                inner.upsert(delta);
            }
        }
        Ok(Self { path, inner })
    }

    /// Aplica um delta no índice em memória.
    pub fn upsert(&mut self, delta: BlockDelta) -> bool {
        self.inner.upsert(delta)
    }

    /// Persiste todos os deltas no arquivo JSON usando escrita atômica.
    pub fn flush(&self) -> Result<(), StorageError> {
        let raw = serde_json::to_vec(&self.inner.all())?;
        atomic_write(&self.path, &raw)
    }

    /// Retorna todos os deltas que pertencem a um tile específico de nível `0`.
    pub fn for_tile(&self, dimension: Dimension, tile: TilePos) -> Vec<BlockDelta> {
        self.inner.for_tile(dimension, tile)
    }

    /// Retorna todos os deltas que caem na área de um tile do nível de escala
    /// informado.
    pub fn for_tile_at_level(
        &self,
        dimension: Dimension,
        tile: TilePos,
        level: u8,
    ) -> Vec<BlockDelta> {
        self.inner.for_tile_at_level(dimension, tile, level)
    }

    /// Caminho do arquivo JSON.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_file(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("bm_storage_{name}_{nanos}.json"))
    }

    #[test]
    fn delta_store_uses_last_write_wins() {
        let mut store = InMemoryDeltaStore::default();
        let pos = BlockPos::new(5, 64, 5);
        assert!(store.upsert(BlockDelta {
            dimension: Dimension::Overworld,
            pos,
            block_id: "minecraft:dirt".to_string(),
            updated_at_ms: 200,
        }));
        assert!(!store.upsert(BlockDelta {
            dimension: Dimension::Overworld,
            pos,
            block_id: "minecraft:grass_block".to_string(),
            updated_at_ms: 150,
        }));
        let found = store.for_tile(Dimension::Overworld, pos.tile());
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].block_id, "minecraft:dirt");
        assert_eq!(store.last_timestamp_ms(), Some(200));
        assert!(!store.upsert(BlockDelta {
            dimension: Dimension::Overworld,
            pos,
            block_id: "minecraft:stone".to_string(),
            updated_at_ms: 200,
        }));
        let found = store.for_tile(Dimension::Overworld, pos.tile());
        assert_eq!(found[0].block_id, "minecraft:dirt");
    }

    #[test]
    fn delta_store_filters_by_coarse_tile_area() {
        let mut store = InMemoryDeltaStore::default();
        for (x, z) in [(300, 260), (-1, 0), (512, 0)] {
            store.upsert(BlockDelta {
                dimension: Dimension::Overworld,
                pos: BlockPos::new(x, 64, z),
                block_id: "minecraft:stone_bricks".to_string(),
                updated_at_ms: 100,
            });
        }
        let level1_origin = store.for_tile_at_level(Dimension::Overworld, TilePos::new(0, 0), 1);
        assert_eq!(level1_origin.len(), 1);
        assert_eq!(level1_origin[0].pos, BlockPos::new(300, 64, 260));

        let level1_negative = store.for_tile_at_level(Dimension::Overworld, TilePos::new(-1, 0), 1);
        assert_eq!(level1_negative.len(), 1);
        assert_eq!(level1_negative[0].pos, BlockPos::new(-1, 64, 0));

        let level2 = store.for_tile_at_level(Dimension::Overworld, TilePos::new(0, 0), 2);
        assert_eq!(level2.len(), 2);
    }

    #[test]
    fn file_settings_store_persists_waypoints() {
        let path = temp_file("settings");
        let mut store = FileSettingsStore::new(&path);
        let settings = AppSettings {
            seed: Some(Seed(-777)),
            waypoints: vec![Waypoint {
                id: "wp_1".to_string(),
                name: "Base".to_string(),
                dimension: Dimension::Overworld,
                pos: BlockPos::new(100, 64, -200),
                color_rgba: 0x3BA5_5DFF,
            }],
            ..AppSettings::default()
        };
        store.save(&settings).unwrap();
        assert_eq!(store.load().unwrap(), settings);
        let _ = fs::remove_file(path);
    }

    #[test]
    fn file_delta_store_flushes_and_reloads() {
        let path = temp_file("deltas");
        let mut store = FileDeltaStore::open(&path).unwrap();
        let pos = BlockPos::new(12, 65, -8);
        assert!(store.upsert(BlockDelta {
            dimension: Dimension::Overworld,
            pos,
            block_id: "minecraft:oak_planks".to_string(),
            updated_at_ms: 500,
        }));
        store.flush().unwrap();

        let reloaded = FileDeltaStore::open(&path).unwrap();
        let found = reloaded.for_tile(Dimension::Overworld, pos.tile());
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].block_id, "minecraft:oak_planks");
        let _ = fs::remove_file(path);
    }
}
