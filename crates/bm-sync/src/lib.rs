//! Motor de sincronização desacoplado de rede concreta.
//!
//! O transporte real (HTTP/WebSocket via `reqwest` / `tokio-tungstenite`) entra
//! nas próximas etapas atrás do trait [`SyncTransport`], mantendo a lógica de
//! estado, reconexão e aplicação de deltas totalmente testável sem internet.

use bm_core::{Dimension, PlayerState, Seed, TilePos};
use bm_protocol::{AuthToken, Envelope, ProtocolError, ServerMessage};
use bm_storage::{ConnectionMode, InMemoryDeltaStore};
use thiserror::Error;

/// Erros de sincronização.
#[derive(Debug, Error)]
pub enum SyncError {
    /// Erro de protocolo ou versão incompatível.
    #[error(transparent)]
    Protocol(#[from] ProtocolError),

    /// Falha de transporte/rede.
    #[error("falha de transporte: {0}")]
    Transport(String),
}

/// Estado visível da conexão na interface do app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConnectionState {
    /// Sem conexão ativa.
    Disconnected,
    /// Tentando autenticar/conectar.
    Connecting,
    /// Sessão ativa com o servidor/relay.
    Connected,
    /// Erro recente exibido ao usuário.
    Error(String),
}

/// Configuração necessária para iniciar uma sessão de sincronização.
#[derive(Clone, Debug)]
pub struct SyncConfig {
    /// Modo Relay ou LAN direta.
    pub mode: ConnectionMode,
    /// URL base do relay ou endpoint LAN.
    pub endpoint_url: String,
    /// Token de pareamento.
    pub token: AuthToken,
}

/// Contrato abstrato de transporte para receber envelopes do servidor/relay.
pub trait SyncTransport: Send {
    /// Retira a próxima mensagem JSON disponível, se houver.
    fn poll_raw(&mut self) -> Result<Option<String>, SyncError>;
}

/// Estado consolidado mantido pelo cliente a partir das mensagens recebidas.
#[derive(Debug)]
pub struct SyncState {
    /// Estado da conexão.
    pub connection: ConnectionState,
    /// Nome do servidor recebido em `WorldInfo`.
    pub server_name: Option<String>,
    /// Seed ativa do mundo.
    pub seed: Option<Seed>,
    /// Dimensão padrão informada pelo servidor.
    pub default_dimension: Dimension,
    /// Jogadores online no último snapshot.
    pub players: Vec<PlayerState>,
    /// Deltas acumulados.
    pub deltas: InMemoryDeltaStore,
    /// Tiles que precisam ser re-renderizados após novos deltas.
    pub dirty_tiles: Vec<(Dimension, TilePos)>,
}

impl Default for SyncState {
    fn default() -> Self {
        Self {
            connection: ConnectionState::Disconnected,
            server_name: None,
            seed: None,
            default_dimension: Dimension::Overworld,
            players: Vec::new(),
            deltas: InMemoryDeltaStore::default(),
            dirty_tiles: Vec::new(),
        }
    }
}

impl SyncState {
    /// Aplica um envelope já validado ao estado local.
    pub fn apply(&mut self, envelope: Envelope<ServerMessage>) -> Result<(), SyncError> {
        envelope.validate()?;
        match envelope.payload {
            ServerMessage::WorldInfo {
                server_name,
                seed,
                default_dimension,
                ..
            } => {
                self.server_name = Some(server_name);
                self.seed = Some(seed);
                self.default_dimension = default_dimension;
                self.connection = ConnectionState::Connected;
            }
            ServerMessage::DeltaBatch { deltas } => {
                for delta in deltas {
                    let tile = (delta.dimension, delta.pos.tile());
                    if self.deltas.upsert(delta) && !self.dirty_tiles.contains(&tile) {
                        self.dirty_tiles.push(tile);
                    }
                }
            }
            ServerMessage::PlayerSnapshot { players } => {
                self.players = players;
            }
            ServerMessage::Heartbeat => {
                self.connection = ConnectionState::Connected;
            }
        }
        Ok(())
    }

    /// Consome todas as mensagens pendentes de um transporte.
    pub fn poll_all(&mut self, transport: &mut dyn SyncTransport) -> Result<usize, SyncError> {
        let mut count = 0;
        while let Some(raw) = transport.poll_raw()? {
            let envelope = bm_protocol::decode_server_message(&raw)?;
            self.apply(envelope)?;
            count += 1;
        }
        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bm_core::{BlockDelta, BlockPos};
    use std::collections::VecDeque;

    struct MockTransport(VecDeque<String>);

    impl SyncTransport for MockTransport {
        fn poll_raw(&mut self) -> Result<Option<String>, SyncError> {
            Ok(self.0.pop_front())
        }
    }

    #[test]
    fn applies_world_info_and_marks_dirty_tile_on_delta() {
        let info = serde_json::to_string(&Envelope::new(
            1,
            ServerMessage::WorldInfo {
                server_name: "Servidor Basalt".to_string(),
                seed: Seed(999),
                default_dimension: Dimension::Overworld,
                bedrock_version: "1.26.70".to_string(),
            },
        ))
        .unwrap();

        let batch = serde_json::to_string(&Envelope::new(
            2,
            ServerMessage::DeltaBatch {
                deltas: vec![BlockDelta {
                    dimension: Dimension::Overworld,
                    pos: BlockPos::new(300, 65, -10),
                    block_id: "minecraft:cobblestone".to_string(),
                    updated_at_ms: 2,
                }],
            },
        ))
        .unwrap();

        let mut transport = MockTransport(VecDeque::from([info, batch]));
        let mut state = SyncState::default();
        let processed = state.poll_all(&mut transport).unwrap();

        assert_eq!(processed, 2);
        assert_eq!(state.connection, ConnectionState::Connected);
        assert_eq!(state.seed, Some(Seed(999)));
        assert_eq!(
            state.dirty_tiles,
            vec![(Dimension::Overworld, TilePos::new(1, -1))]
        );
    }
}
