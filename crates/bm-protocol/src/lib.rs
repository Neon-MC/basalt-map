//! Protocolo de comunicação versionado (`v1`) do `basalt-map`.
//!
//! Define o envelope de mensagens JSON trafegadas entre:
//! - Addon Basalt (TypeScript) -> Relay ou App (LAN)
//! - Relay -> App Android (Rust + Slint)
//!
//! Todo token de autenticação usa [`AuthToken`], que mascara seu valor em `Debug`
//! para evitar vazamento acidental em logs.

use bm_core::{BlockDelta, Dimension, PlayerState, Seed};
use serde::{Deserialize, Serialize};
use std::fmt;
use thiserror::Error;

/// Versão atual do protocolo JSON.
pub const PROTOCOL_VERSION: u16 = 1;

/// Quantidade máxima de deltas aceita em uma única mensagem `delta_batch`.
pub const MAX_DELTAS_PER_BATCH: usize = 1024;

/// Tamanho máximo, em bytes, de um quadro JSON recebido ou enviado.
pub const MAX_FRAME_BYTES: usize = 1024 * 1024;

/// Erros de codificação, versão ou validação do protocolo.
#[derive(Debug, Error)]
pub enum ProtocolError {
    /// Falha ao serializar ou desserializar JSON.
    #[error("erro de JSON: {0}")]
    Json(#[from] serde_json::Error),

    /// Versão de protocolo incompatível com este cliente.
    #[error("versão de protocolo não suportada: {0} (esperado {PROTOCOL_VERSION})")]
    UnsupportedVersion(u16),

    /// Token vazio ou muito curto.
    #[error("token de autenticação inválido")]
    InvalidToken,

    /// Lote com mais deltas do que o limite do protocolo.
    #[error("lote grande demais: {found} deltas (máximo {max})")]
    BatchTooLarge {
        /// Quantidade recebida.
        found: usize,
        /// Limite permitido.
        max: usize,
    },

    /// Quadro JSON acima do tamanho máximo.
    #[error("quadro grande demais: {found} bytes (máximo {max})")]
    FrameTooLarge {
        /// Tamanho recebido.
        found: usize,
        /// Limite permitido.
        max: usize,
    },
}

/// Token de pareamento entre addon Basalt, relay e aplicativo.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct AuthToken(String);

impl AuthToken {
    /// Tamanho mínimo aceito para tokens de pareamento.
    pub const MIN_LEN: usize = 16;

    /// Valida e encapsula um token bruto.
    pub fn parse(raw: impl Into<String>) -> Result<Self, ProtocolError> {
        let token = raw.into().trim().to_string();
        if token.len() < Self::MIN_LEN {
            return Err(ProtocolError::InvalidToken);
        }
        Ok(Self(token))
    }

    /// Expõe o valor bruto (usar apenas no header HTTP/WebSocket).
    pub fn expose_secret(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for AuthToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AuthToken([REDACTED])")
    }
}

/// Envelope versionado de qualquer mensagem trocada no protocolo.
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
            version: PROTOCOL_VERSION,
            timestamp_ms,
            payload,
        }
    }

    /// Valida a versão do envelope.
    pub fn validate(&self) -> Result<(), ProtocolError> {
        if self.version != PROTOCOL_VERSION {
            return Err(ProtocolError::UnsupportedVersion(self.version));
        }
        Ok(())
    }
}

/// Mensagens enviadas do addon Basalt (ou relay) para o app.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerMessage {
    /// Metadados iniciais do servidor/mundo, incluindo a seed para geração local.
    WorldInfo {
        /// Nome exibido do servidor.
        server_name: String,
        /// Seed de 64 bits do mundo.
        seed: Seed,
        /// Dimensão padrão ao abrir o mapa.
        default_dimension: Dimension,
        /// Versão alvo do Bedrock (ex.: `1.26.70`).
        bedrock_version: String,
    },
    /// Lote incremental de alterações de bloco na superfície.
    DeltaBatch {
        /// Lista de alterações.
        deltas: Vec<BlockDelta>,
    },
    /// Snapshot periódico de jogadores online.
    PlayerSnapshot {
        /// Jogadores atualmente online.
        players: Vec<PlayerState>,
    },
    /// Sinal de vida (keepalive).
    Heartbeat,
}

/// Mensagens enviadas pelo aplicativo para autenticar ou filtrar dados.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientMessage {
    /// Autenticação inicial na sessão WebSocket ou LAN.
    Hello {
        /// Token de pareamento.
        token: AuthToken,
        /// Cursor do último delta já salvo localmente.
        since_timestamp_ms: Option<i64>,
    },
    /// Solicita o reenvio de `WorldInfo` e jogadores.
    RequestSnapshot,
}

/// Valida limites de tamanho e de lote de uma carga útil do servidor.
fn validate_server_payload(payload: &ServerMessage) -> Result<(), ProtocolError> {
    match payload {
        ServerMessage::DeltaBatch { deltas } if deltas.len() > MAX_DELTAS_PER_BATCH => {
            Err(ProtocolError::BatchTooLarge {
                found: deltas.len(),
                max: MAX_DELTAS_PER_BATCH,
            })
        }
        _ => Ok(()),
    }
}

/// Decodifica e valida a versão e os limites de um envelope recebido em JSON.
pub fn decode_server_message(json: &str) -> Result<Envelope<ServerMessage>, ProtocolError> {
    if json.len() > MAX_FRAME_BYTES {
        return Err(ProtocolError::FrameTooLarge {
            found: json.len(),
            max: MAX_FRAME_BYTES,
        });
    }
    let envelope: Envelope<ServerMessage> = serde_json::from_str(json)?;
    envelope.validate()?;
    validate_server_payload(&envelope.payload)?;
    Ok(envelope)
}

/// Codifica um envelope do app para envio, respeitando o tamanho máximo de quadro.
pub fn encode_client_message(
    envelope: &Envelope<ClientMessage>,
) -> Result<String, ProtocolError> {
    let raw = serde_json::to_string(envelope)?;
    if raw.len() > MAX_FRAME_BYTES {
        return Err(ProtocolError::FrameTooLarge {
            found: raw.len(),
            max: MAX_FRAME_BYTES,
        });
    }
    Ok(raw)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bm_core::BlockPos;

    #[test]
    fn auth_token_is_redacted_in_debug_output() {
        let token = AuthToken::parse("bm_secret_token_123456").unwrap();
        assert_eq!(format!("{token:?}"), "AuthToken([REDACTED])");
        assert!(AuthToken::parse("short").is_err());
    }

    #[test]
    fn round_trips_server_delta_batch() {
        let msg = Envelope::new(
            1_700_000_000_000,
            ServerMessage::DeltaBatch {
                deltas: vec![BlockDelta {
                    dimension: Dimension::Overworld,
                    pos: BlockPos::new(10, 64, -20),
                    block_id: "minecraft:stone_bricks".to_string(),
                    updated_at_ms: 1_700_000_000_000,
                }],
            },
        );
        let raw = serde_json::to_string(&msg).unwrap();
        let decoded = decode_server_message(&raw).unwrap();
        assert_eq!(decoded, msg);
    }

    #[test]
    fn rejects_unsupported_protocol_version() {
        let raw = r#"{"version":99,"timestamp_ms":1,"payload":{"type":"heartbeat"}}"#;
        assert!(matches!(
            decode_server_message(raw),
            Err(ProtocolError::UnsupportedVersion(99))
        ));
    }

    #[test]
    fn encodes_client_hello_with_cursor() {
        let token = AuthToken::parse("bm_secret_token_123456").unwrap();
        let envelope = Envelope::new(
            1_700_000_000_000,
            ClientMessage::Hello {
                token,
                since_timestamp_ms: Some(42),
            },
        );
        let raw = encode_client_message(&envelope).unwrap();
        assert!(raw.contains(r#""type":"hello""#));
        assert!(raw.contains(r#""since_timestamp_ms":42"#));
    }

    #[test]
    fn rejects_batch_above_limit() {
        use bm_core::BlockDelta;
        let deltas = (0..=MAX_DELTAS_PER_BATCH)
            .map(|i| BlockDelta {
                dimension: Dimension::Overworld,
                pos: BlockPos::new(i as i32, 64, 0),
                block_id: "minecraft:stone".to_string(),
                updated_at_ms: i as i64,
            })
            .collect();
        let raw = serde_json::to_string(&Envelope::new(
            1,
            ServerMessage::DeltaBatch { deltas },
        ))
        .unwrap();
        assert!(matches!(
            decode_server_message(&raw),
            Err(ProtocolError::BatchTooLarge { .. })
        ));
    }

    #[test]
    fn rejects_frame_above_limit() {
        let raw = " ".repeat(MAX_FRAME_BYTES + 1);
        assert!(matches!(
            decode_server_message(&raw),
            Err(ProtocolError::FrameTooLarge { .. })
        ));
    }
}
