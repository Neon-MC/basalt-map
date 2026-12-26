//! Tipos do protocolo `v1` entre o plugin e o app `basalt-map`.
//!
//! O crate é standalone (não depende dos crates do workspace `basalt-map`), então os
//! tipos wire são duplicados aqui. O formato JSON deve permanecer idêntico ao de
//! `crates/bm-protocol/src/lib.rs`.

use serde::{Deserialize, Serialize};

/// Posição discreta de um bloco no mundo.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct BlockPos {
    /// Coordenada X.
    pub x: i32,
    /// Coordenada Y (altura).
    pub y: i32,
    /// Coordenada Z.
    pub z: i32,
}

impl BlockPos {
    /// Cria uma posição de bloco.
    pub const fn new(x: i32, y: i32, z: i32) -> Self {
        Self { x, y, z }
    }
}

/// Alteração de bloco. `updated_at_ms` é atribuído pelo hub do plugin ao publicar.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BlockDelta {
    /// Dimensão no formato canônico (`minecraft:overworld`, `minecraft:nether`, ...).
    pub dimension: String,
    /// Posição do bloco.
    pub pos: BlockPos,
    /// Novo identificador do bloco (ex.: `minecraft:stone_bricks`).
    pub block_id: String,
    /// Timestamp Unix em ms, estritamente crescente no servidor.
    pub updated_at_ms: i64,
}

impl BlockDelta {
    /// Cria um delta com timestamp zerado; o hub preenche `updated_at_ms`.
    pub fn new(dimension: impl Into<String>, pos: BlockPos, block_id: impl Into<String>) -> Self {
        Self {
            dimension: dimension.into(),
            pos,
            block_id: block_id.into(),
            updated_at_ms: 0,
        }
    }
}

/// Estado instantâneo de um jogador online (mesmos campos de `PlayerState` no app).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlayerEntry {
    /// Identificador estável do jogador.
    pub id: String,
    /// Nome exibido.
    pub name: String,
    /// Dimensão atual.
    pub dimension: String,
    /// Coordenada X contínua.
    pub x: f64,
    /// Coordenada Y contínua.
    pub y: f64,
    /// Coordenada Z contínua.
    pub z: f64,
    /// Rotação horizontal em graus, quando disponível.
    pub yaw: Option<f32>,
}

/// Envelope versionado de qualquer mensagem trocada.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Envelope<T> {
    /// Versão do esquema (`PROTOCOL_VERSION`).
    pub version: u16,
    /// Timestamp Unix em milissegundos no emissor.
    pub timestamp_ms: i64,
    /// Carga útil tipada.
    pub payload: T,
}

impl<T> Envelope<T> {
    /// Cria um envelope na versão atual do protocolo.
    pub const fn new(timestamp_ms: i64, payload: T) -> Self {
        Self {
            version: super::PROTOCOL_VERSION,
            timestamp_ms,
            payload,
        }
    }
}

/// Mensagens enviadas pelo plugin para o app.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerMessage {
    /// Metadados iniciais do mundo.
    WorldInfo {
        /// Nome exibido do servidor.
        server_name: String,
        /// Seed de 64 bits do mundo.
        seed: i64,
        /// Dimensão padrão ao abrir o mapa.
        default_dimension: String,
        /// Versão alvo do Bedrock.
        bedrock_version: String,
    },
    /// Lote incremental de alterações de bloco.
    DeltaBatch {
        /// Lista de alterações.
        deltas: Vec<BlockDelta>,
    },
    /// Snapshot de jogadores online.
    PlayerSnapshot {
        /// Jogadores atualmente online.
        players: Vec<PlayerEntry>,
    },
    /// Sinal de vida (keepalive).
    Heartbeat,
}

/// Mensagens enviadas pelo app para o plugin.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientMessage {
    /// Autenticação inicial na sessão WebSocket.
    Hello {
        /// Token de pareamento.
        token: String,
        /// Cursor do último delta já salvo localmente.
        since_timestamp_ms: Option<i64>,
    },
    /// Solicita o reenvio de `world_info` e `player_snapshot`.
    RequestSnapshot,
}

/// Serializa uma mensagem do servidor em um frame JSON de texto.
pub(crate) fn encode_server(timestamp_ms: i64, payload: ServerMessage) -> String {
    let envelope = Envelope::new(timestamp_ms, payload);
    serde_json::to_string(&envelope).expect("ServerMessage sempre serializa para JSON")
}
