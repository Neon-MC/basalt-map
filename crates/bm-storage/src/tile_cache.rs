//! Cache em disco de tiles `256×256` RGBA crus para carregamento instantâneo offline.

use crate::fs_util::atomic_write;
use crate::StorageError;
use bm_core::{Dimension, Seed, TilePos};
use std::fs;
use std::path::{Path, PathBuf};

/// Tamanho esperado em bytes de um tile RGBA `256×256`.
pub const RAW_TILE_BYTES: usize = 256 * 256 * 4;

/// Revisão do algoritmo de amostragem dos níveis mais grossos (`level > 0`).
///
/// Entra no caminho em disco dos níveis grossos para que tiles gerados por uma
/// amostragem antiga não sejam misturados com a atual, sem invalidar o cache
/// do nível `0`.
pub const COARSE_TILE_FORMAT: &str = "coarse-v2";

/// Cache em disco de tiles RGBA organizados por
/// `versão_gerador/seed/dimensão/[coarse-v2/lN/]tx_tz.rgba`.
///
/// O nível `0` mantém o layout antigo (`tx_tz.rgba` direto na dimensão), então
/// arquivos já gravados continuam válidos. Níveis mais grossos usam
/// `coarse-v2/lN` (`l1`, `l2`, ...) para não colidir com o nível base nem com
/// tiles de amostragem antiga.
#[derive(Clone, Debug)]
pub struct FileTileDiskCache {
    root: PathBuf,
    generator_version: String,
}

impl FileTileDiskCache {
    /// Cria um cache de disco usando `root` como diretório base e a versão do gerador para isolamento.
    pub fn new(root: impl Into<PathBuf>, generator_version: impl Into<String>) -> Self {
        Self {
            root: root.into(),
            generator_version: generator_version.into(),
        }
    }

    /// Caminho exato onde o tile de nível `0` é salvo.
    pub fn tile_path(&self, seed: Seed, dimension: Dimension, pos: TilePos) -> PathBuf {
        self.tile_path_at_level(seed, dimension, pos, 0)
    }

    /// Caminho exato onde o tile do nível de escala informado é salvo.
    ///
    /// O nível `0` fica em `dimensão/tx_tz.rgba` (layout antigo); níveis
    /// maiores ficam em `dimensão/coarse-v2/lN/tx_tz.rgba`.
    pub fn tile_path_at_level(
        &self,
        seed: Seed,
        dimension: Dimension,
        pos: TilePos,
        level: u8,
    ) -> PathBuf {
        let dim = match dimension {
            Dimension::Overworld => "overworld",
            Dimension::Nether => "nether",
            Dimension::TheEnd => "the_end",
        };
        let dir = self
            .root
            .join(&self.generator_version)
            .join(format!("seed_{}", seed.as_i64()))
            .join(dim);
        let dir = if level == 0 {
            dir
        } else {
            dir.join(COARSE_TILE_FORMAT).join(format!("l{level}"))
        };
        dir.join(format!("{}_{}.rgba", pos.x, pos.z))
    }

    /// Lê um tile RGBA de nível `0` salvo em disco, validando o tamanho esperado.
    pub fn load(&self, seed: Seed, dimension: Dimension, pos: TilePos) -> Option<Vec<u8>> {
        self.load_at_level(seed, dimension, pos, 0)
    }

    /// Lê um tile RGBA do nível de escala informado, validando o tamanho esperado.
    pub fn load_at_level(
        &self,
        seed: Seed,
        dimension: Dimension,
        pos: TilePos,
        level: u8,
    ) -> Option<Vec<u8>> {
        let path = self.tile_path_at_level(seed, dimension, pos, level);
        let bytes = fs::read(path).ok()?;
        (bytes.len() == RAW_TILE_BYTES).then_some(bytes)
    }

    /// Grava atomicamente um tile RGBA (`256×256×4` bytes) de nível `0`.
    pub fn save(
        &self,
        seed: Seed,
        dimension: Dimension,
        pos: TilePos,
        rgba: &[u8],
    ) -> Result<(), StorageError> {
        self.save_at_level(seed, dimension, pos, 0, rgba)
    }

    /// Grava atomicamente um tile RGBA (`256×256×4` bytes) no nível de escala informado.
    pub fn save_at_level(
        &self,
        seed: Seed,
        dimension: Dimension,
        pos: TilePos,
        level: u8,
        rgba: &[u8],
    ) -> Result<(), StorageError> {
        if rgba.len() != RAW_TILE_BYTES {
            return Err(StorageError::InvalidTileSize {
                expected: RAW_TILE_BYTES,
                actual: rgba.len(),
            });
        }
        let path = self.tile_path_at_level(seed, dimension, pos, level);
        atomic_write(&path, rgba)
    }

    /// Remove um tile de nível `0` do cache em disco (ex.: após receber novo delta).
    pub fn invalidate(
        &self,
        seed: Seed,
        dimension: Dimension,
        pos: TilePos,
    ) -> Result<(), StorageError> {
        self.invalidate_at_level(seed, dimension, pos, 0)
    }

    /// Remove um tile do nível de escala informado do cache em disco.
    pub fn invalidate_at_level(
        &self,
        seed: Seed,
        dimension: Dimension,
        pos: TilePos,
        level: u8,
    ) -> Result<(), StorageError> {
        let path = self.tile_path_at_level(seed, dimension, pos, level);
        if path.exists() {
            fs::remove_file(path)?;
        }
        Ok(())
    }

    /// Diretório raiz do cache.
    pub fn root(&self) -> &Path {
        &self.root
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("bm_tile_cache_{tag}_{nanos}"))
    }

    #[test]
    fn saves_loads_and_invalidates_raw_tile() {
        let dir = temp_dir("roundtrip");
        let cache = FileTileDiskCache::new(&dir, "v2");
        let pos = TilePos::new(-2, 3);
        let data = vec![0xABu8; RAW_TILE_BYTES];

        cache
            .save(Seed(42), Dimension::Overworld, pos, &data)
            .unwrap();
        let loaded = cache.load(Seed(42), Dimension::Overworld, pos).unwrap();
        assert_eq!(loaded, data);

        cache
            .invalidate(Seed(42), Dimension::Overworld, pos)
            .unwrap();
        assert!(cache.load(Seed(42), Dimension::Overworld, pos).is_none());

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn rejects_wrong_tile_byte_length() {
        let dir = temp_dir("badsize");
        let cache = FileTileDiskCache::new(&dir, "v2");
        let err = cache
            .save(Seed(1), Dimension::Nether, TilePos::new(0, 0), &[1, 2, 3])
            .unwrap_err();
        assert!(matches!(err, StorageError::InvalidTileSize { .. }));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn generator_version_isolates_cache() {
        let dir = temp_dir("versioned");
        let cache_v1 = FileTileDiskCache::new(&dir, "v1");
        let cache_v2 = FileTileDiskCache::new(&dir, "v2");
        let pos = TilePos::new(0, 0);
        let data_v1 = vec![0x11u8; RAW_TILE_BYTES];
        let data_v2 = vec![0x22u8; RAW_TILE_BYTES];

        // Salva tile no v1
        cache_v1
            .save(Seed(42), Dimension::Overworld, pos, &data_v1)
            .unwrap();
        // Salva tile diferente no v2
        cache_v2
            .save(Seed(42), Dimension::Overworld, pos, &data_v2)
            .unwrap();

        // v1 lê apenas seu tile
        let loaded_v1 = cache_v1.load(Seed(42), Dimension::Overworld, pos).unwrap();
        assert_eq!(loaded_v1, data_v1);

        // v2 lê apenas seu tile
        let loaded_v2 = cache_v2.load(Seed(42), Dimension::Overworld, pos).unwrap();
        assert_eq!(loaded_v2, data_v2);

        // Caminhos físicos são diferentes
        assert_ne!(
            cache_v1.tile_path(Seed(42), Dimension::Overworld, pos),
            cache_v2.tile_path(Seed(42), Dimension::Overworld, pos)
        );

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn level_paths_isolate_coarse_tiles_and_keep_level_zero_layout() {
        let dir = temp_dir("levels");
        let cache = FileTileDiskCache::new(&dir, "v2");
        let pos = TilePos::new(1, -2);

        // Nível 0 continua no layout antigo, sem subpasta de nível.
        let level0 = cache.tile_path_at_level(Seed(42), Dimension::Overworld, pos, 0);
        assert_eq!(level0, cache.tile_path(Seed(42), Dimension::Overworld, pos));
        assert_eq!(level0.file_name().unwrap(), "1_-2.rgba");

        let level2 = cache.tile_path_at_level(Seed(42), Dimension::Overworld, pos, 2);
        assert_ne!(level0, level2);
        let level2_dir = level2.parent().unwrap();
        assert_eq!(level2_dir.file_name().unwrap(), "l2");
        assert_eq!(
            level2_dir.parent().unwrap().file_name().unwrap(),
            COARSE_TILE_FORMAT
        );
        assert!(!level2.starts_with(level0.parent().unwrap().join("l2")));

        let data = vec![0xCDu8; RAW_TILE_BYTES];
        cache
            .save_at_level(Seed(42), Dimension::Overworld, pos, 2, &data)
            .unwrap();
        assert_eq!(
            cache
                .load_at_level(Seed(42), Dimension::Overworld, pos, 2)
                .unwrap(),
            data
        );
        assert!(cache
            .load_at_level(Seed(42), Dimension::Overworld, pos, 1)
            .is_none());
        assert!(cache.load(Seed(42), Dimension::Overworld, pos).is_none());

        cache
            .invalidate_at_level(Seed(42), Dimension::Overworld, pos, 2)
            .unwrap();
        assert!(cache
            .load_at_level(Seed(42), Dimension::Overworld, pos, 2)
            .is_none());

        let _ = fs::remove_dir_all(dir);
    }
}
