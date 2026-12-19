//! Modelos de dados centrais: seed, alterações de bloco (deltas), jogadores e waypoints.

use crate::coords::BlockPos;
use crate::dimension::Dimension;
use crate::error::{CoreError, Result};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

/// Seed de 64 bits do mundo Bedrock.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Seed(pub i64);

impl Seed {
    /// Retorna o valor numérico bruto de 64 bits.
    pub const fn as_i64(self) -> i64 {
        self.0
    }
}

impl fmt::Display for Seed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl FromStr for Seed {
    type Err = CoreError;

    fn from_str(raw: &str) -> Result<Self> {
        let trimmed = raw.trim();
        trimmed
            .parse::<i64>()
            .map(Seed)
            .map_err(|_| CoreError::InvalidSeed(trimmed.to_string()))
    }
}

/// Alteração incremental de um bloco na superfície enviada pelo servidor.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockDelta {
    /// Dimensão onde ocorreu a alteração.
    pub dimension: Dimension,
    /// Posição do bloco alterado.
    pub pos: BlockPos,
    /// Novo identificador do bloco (ex.: `minecraft:stone_bricks`).
    pub block_id: String,
    /// Timestamp Unix em milissegundos para ordenação LWW (last-write-wins).
    pub updated_at_ms: i64,
}

/// Estado instantâneo de um jogador conectado ao servidor.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlayerState {
    /// Identificador único estável do jogador (XUID ou ID do servidor).
    pub id: String,
    /// Nome exibido do jogador.
    pub name: String,
    /// Dimensão atual.
    pub dimension: Dimension,
    /// Coordenada X contínua.
    pub x: f64,
    /// Coordenada Y contínua.
    pub y: f64,
    /// Coordenada Z contínua.
    pub z: f64,
    /// Rotação horizontal opcional em graus.
    pub yaw: Option<f32>,
}

/// Marcador salvo localmente pelo usuário no aplicativo.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Waypoint {
    /// Identificador local único.
    pub id: String,
    /// Nome escolhido pelo usuário.
    pub name: String,
    /// Dimensão do marcador.
    pub dimension: Dimension,
    /// Posição do marcador.
    pub pos: BlockPos,
    /// Cor RGBA empacotada (`0xRRGGBBAA`).
    pub color_rgba: u32,
}

/// Camadas visíveis no mapa do aplicativo.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MapLayer {
    /// Terreno/biomas gerados localmente pela seed.
    SeedTerrain,
    /// Construções e edições reais (deltas) vindas do servidor.
    LiveDeltas,
    /// Jogadores online.
    Players,
    /// Marcadores locais.
    Waypoints,
    /// Estruturas estimadas pela seed (fase futura).
    Structures,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_positive_and_negative_seeds() {
        assert_eq!("0".parse::<Seed>().unwrap(), Seed(0));
        assert_eq!(
            "-1234567890123".parse::<Seed>().unwrap(),
            Seed(-1234567890123)
        );
        assert!("not-a-number".parse::<Seed>().is_err());
    }
}
