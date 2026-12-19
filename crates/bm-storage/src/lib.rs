//! Persistência local de configurações, waypoints e alterações de blocos (deltas).
//!
//! Usa traits para que testes usem memória pura e a build Android/desktop use
//! armazenamento em arquivo dentro do diretório privado do aplicativo.

use bm_core::{BlockDelta, BlockPos, Dimension, Seed, TilePos, Waypoint};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use thiserror::Error;

/// Erros de leitura/gravação no armazenamento local.
#[derive(Debug, Error)]
pub enum StorageError {
    /// Erro de sistema de arquivos.
    #[error("erro de I/O: {0}")]
    Io(#[from] std::io::Error),

    /// Erro ao serializar ou ler JSON.
    #[error("erro de JSON: {0}")]
    Json(#[from] serde_json::Error),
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

/// Armazenamento JSON simples em arquivo local.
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
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }
        let raw = serde_json::to_string_pretty(settings)?;
        fs::write(&self.path, raw)?;
        Ok(())
    }
}

/// Armazenamento em memória para deltas de bloco com ordenação LWW por `(dimension, pos)`.
#[derive(Clone, Debug, Default)]
pub struct InMemoryDeltaStore {
    entries: HashMap<(Dimension, BlockPos), BlockDelta>,
    last_timestamp_ms: Option<i64>,
}

impl InMemoryDeltaStore {
    /// Aplica um delta apenas se ele for mais novo (ou igual) ao já registrado.
    pub fn upsert(&mut self, delta: BlockDelta) -> bool {
        let key = (delta.dimension, delta.pos);
        if let Some(existing) = self.entries.get(&key) {
            if delta.updated_at_ms < existing.updated_at_ms {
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

    /// Retorna todos os deltas que pertencem a um tile específico.
    pub fn for_tile(&self, dimension: Dimension, tile: TilePos) -> Vec<BlockDelta> {
        self.entries
            .values()
            .filter(|d| d.dimension == dimension && d.pos.tile() == tile)
            .cloned()
            .collect()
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

#[cfg(test)]
mod tests {
    use super::*;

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
        // Mais antigo deve ser ignorado.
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
    }
}
