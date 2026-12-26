//! Motor de sincronização desacoplado de rede concreta.
//!
//! O transporte real (WebSocket via `tokio-tungstenite` e `rustls`) roda em thread própria
//! atrás do trait [`SyncTransport`]. O estado, a reconexão e a aplicação de deltas são
//! testáveis sem internet. As regras seguem a ADR 0007.

use bm_core::{Dimension, PlayerState, Seed, TilePos};
use bm_protocol::{
    decode_server_message, encode_client_message, AuthToken, ClientMessage, Envelope,
    ProtocolError, ServerMessage,
};
use bm_storage::{ConnectionMode, InMemoryDeltaStore};
use thiserror::Error;

#[cfg(feature = "ws")]
mod ws;
#[cfg(feature = "ws")]
pub use ws::WebSocketTransport;

/// Intervalo esperado entre heartbeats do servidor, em milissegundos.
pub const DEFAULT_HEARTBEAT_INTERVAL_MS: i64 = 15_000;
/// Tempo sem nenhuma mensagem após o qual a sessão é considerada morta.
pub const DEFAULT_HEARTBEAT_TIMEOUT_MS: i64 = 45_000;
/// Atraso da primeira tentativa de reconexão.
pub const DEFAULT_RECONNECT_INITIAL_MS: i64 = 1_000;
/// Teto do atraso entre tentativas de reconexão.
pub const DEFAULT_RECONNECT_MAX_MS: i64 = 30_000;
/// Interval between `hello` retries while waiting for the server to answer.
pub const HELLO_RETRY_MS: i64 = 1_000;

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
    /// Erro recente exibido ao usuário (mensagem sem segredos).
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
    /// Intervalo esperado entre heartbeats, em milissegundos.
    pub heartbeat_interval_ms: i64,
    /// Tempo máximo sem mensagens antes de considerar a sessão morta.
    pub heartbeat_timeout_ms: i64,
    /// Atraso da primeira reconexão, em milissegundos.
    pub reconnect_initial_ms: i64,
    /// Teto do atraso de reconexão, em milissegundos.
    pub reconnect_max_ms: i64,
}

impl SyncConfig {
    /// Cria uma configuração com os padrões da ADR 0007.
    pub fn new(mode: ConnectionMode, endpoint_url: impl Into<String>, token: AuthToken) -> Self {
        Self {
            mode,
            endpoint_url: endpoint_url.into(),
            token,
            heartbeat_interval_ms: DEFAULT_HEARTBEAT_INTERVAL_MS,
            heartbeat_timeout_ms: DEFAULT_HEARTBEAT_TIMEOUT_MS,
            reconnect_initial_ms: DEFAULT_RECONNECT_INITIAL_MS,
            reconnect_max_ms: DEFAULT_RECONNECT_MAX_MS,
        }
    }
}

/// Contrato abstrato de transporte de mensagens para o servidor/relay.
pub trait SyncTransport: Send {
    /// Retira a próxima mensagem JSON disponível, se houver.
    fn poll_raw(&mut self) -> Result<Option<String>, SyncError>;

    /// Envia uma mensagem JSON ao servidor/relay.
    fn send_raw(&mut self, raw: &str) -> Result<(), SyncError>;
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
    /// Cursor do último delta aplicado, enviado como `since_timestamp_ms` no `hello`.
    pub last_delta_timestamp_ms: Option<i64>,
    /// Quantidade de falhas consecutivas desde o último sucesso.
    pub reconnect_attempts: u32,
    /// Instante, em milissegundos do emissor, da próxima tentativa de conexão.
    pub next_retry_at_ms: Option<i64>,
    /// Instante da última mensagem recebida ou do último `hello` enviado.
    pub last_rx_at_ms: Option<i64>,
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
            last_delta_timestamp_ms: None,
            reconnect_attempts: 0,
            next_retry_at_ms: None,
            last_rx_at_ms: None,
        }
    }
}

impl SyncState {
    /// Aplica um envelope já validado ao estado local.
    pub fn apply(&mut self, envelope: Envelope<ServerMessage>) -> Result<(), SyncError> {
        envelope.validate()?;
        let timestamp_ms = envelope.timestamp_ms;
        match envelope.payload {
            ServerMessage::WorldInfo {
                server_name,
                seed,
                default_dimension,
                ..
            } => {
                if self.seed.is_some() && self.seed != Some(seed) {
                    self.reset_world_data();
                }
                self.server_name = Some(server_name);
                self.seed = Some(seed);
                self.default_dimension = default_dimension;
            }
            ServerMessage::DeltaBatch { deltas } => {
                for delta in deltas {
                    let tile = (delta.dimension, delta.pos.tile());
                    let updated_at_ms = delta.updated_at_ms;
                    if self.deltas.upsert(delta) {
                        if !self.dirty_tiles.contains(&tile) {
                            self.dirty_tiles.push(tile);
                        }
                        self.last_delta_timestamp_ms = Some(
                            self.last_delta_timestamp_ms
                                .map_or(updated_at_ms, |cur| cur.max(updated_at_ms)),
                        );
                    }
                }
            }
            ServerMessage::PlayerSnapshot { players } => {
                self.players = players;
            }
            ServerMessage::Heartbeat => {}
        }
        self.note_alive(timestamp_ms);
        Ok(())
    }

    /// Limpa dados derivados de um mundo quando a seed muda.
    fn reset_world_data(&mut self) {
        self.players.clear();
        self.deltas = InMemoryDeltaStore::default();
        self.dirty_tiles.clear();
        self.last_delta_timestamp_ms = None;
    }

    /// Marca a sessão como viva após uma mensagem válida.
    fn note_alive(&mut self, timestamp_ms: i64) {
        self.connection = ConnectionState::Connected;
        self.last_rx_at_ms = Some(
            self.last_rx_at_ms
                .map_or(timestamp_ms, |cur| cur.max(timestamp_ms)),
        );
        self.reconnect_attempts = 0;
        self.next_retry_at_ms = None;
    }

    /// Registra uma falha, agenda a próxima tentativa e devolve o erro para propagação.
    fn note_failure(&mut self, now_ms: i64, config: &SyncConfig, message: String) {
        self.connection = ConnectionState::Error(message.clone());
        self.reconnect_attempts = self.reconnect_attempts.saturating_add(1);
        self.next_retry_at_ms = Some(now_ms.saturating_add(self.reconnect_delay_ms(config)));
    }

    /// Atraso até a próxima tentativa: dobra a cada falha, com teto de `reconnect_max_ms`.
    pub fn reconnect_delay_ms(&self, config: &SyncConfig) -> i64 {
        let initial = config.reconnect_initial_ms.max(1);
        let exponent = self.reconnect_attempts.saturating_sub(1).min(30);
        initial
            .saturating_mul(1i64 << exponent)
            .min(config.reconnect_max_ms.max(initial))
    }

    /// Monta o `hello` com o token atual e o cursor de deltas.
    pub fn hello_message(&self, token: AuthToken, now_ms: i64) -> Envelope<ClientMessage> {
        Envelope::new(
            now_ms,
            ClientMessage::Hello {
                token,
                since_timestamp_ms: self.last_delta_timestamp_ms,
            },
        )
    }

    /// Monta um pedido de snapshot completo.
    pub fn request_snapshot_message(&self, now_ms: i64) -> Envelope<ClientMessage> {
        Envelope::new(now_ms, ClientMessage::RequestSnapshot)
    }

    /// Envia `hello` pelo transporte informado.
    pub fn send_hello(
        &mut self,
        transport: &mut dyn SyncTransport,
        config: &SyncConfig,
        now_ms: i64,
    ) -> Result<(), SyncError> {
        let raw = encode_client_message(&self.hello_message(config.token.clone(), now_ms))?;
        self.send_encoded(transport, config, now_ms, &raw)
    }

    /// Envia `request_snapshot` pelo transporte informado.
    pub fn send_request_snapshot(
        &mut self,
        transport: &mut dyn SyncTransport,
        config: &SyncConfig,
        now_ms: i64,
    ) -> Result<(), SyncError> {
        let raw = encode_client_message(&self.request_snapshot_message(now_ms))?;
        self.send_encoded(transport, config, now_ms, &raw)
    }

    fn send_encoded(
        &mut self,
        transport: &mut dyn SyncTransport,
        config: &SyncConfig,
        now_ms: i64,
        raw: &str,
    ) -> Result<(), SyncError> {
        match transport.send_raw(raw) {
            Ok(()) => {
                self.last_rx_at_ms = Some(now_ms);
                Ok(())
            }
            Err(err) => {
                let message = err.to_string();
                self.note_failure(now_ms, config, message);
                Err(err)
            }
        }
    }

    /// Consome todas as mensagens pendentes de um transporte.
    ///
    /// Para no primeiro erro, marca a sessão como falha e agenda a reconexão.
    pub fn poll_all(
        &mut self,
        transport: &mut dyn SyncTransport,
        config: &SyncConfig,
        now_ms: i64,
    ) -> Result<usize, SyncError> {
        let mut count = 0;
        loop {
            let raw = match transport.poll_raw() {
                Ok(Some(raw)) => raw,
                Ok(None) => return Ok(count),
                Err(err) => {
                    let message = err.to_string();
                    self.note_failure(now_ms, config, message);
                    return Err(err);
                }
            };
            let envelope = match decode_server_message(&raw) {
                Ok(envelope) => envelope,
                Err(err) => {
                    let err = SyncError::from(err);
                    let message = err.to_string();
                    self.note_failure(now_ms, config, message);
                    return Err(err);
                }
            };
            if let Err(err) = self.apply(envelope) {
                let message = err.to_string();
                self.note_failure(now_ms, config, message);
                return Err(err);
            }
            count += 1;
        }
    }

    /// Avança a máquina de conexão: envia `hello` quando é hora de tentar de novo.
    ///
    /// Se a sessão está conectada e o timeout de heartbeat estourou, registra a falha
    /// e agenda a reconexão. Não bloqueia nem dorme.
    pub fn tick(
        &mut self,
        transport: &mut dyn SyncTransport,
        config: &SyncConfig,
        now_ms: i64,
    ) -> Result<(), SyncError> {
        if self.connection == ConnectionState::Connected {
            let timed_out = self
                .last_rx_at_ms
                .is_some_and(|last| now_ms.saturating_sub(last) > config.heartbeat_timeout_ms);
            if timed_out {
                self.note_failure(now_ms, config, "timeout de heartbeat".to_string());
            }
            return Ok(());
        }
        let due = self
            .next_retry_at_ms
            .is_none_or(|retry_at| now_ms >= retry_at);
        if due {
            self.connection = ConnectionState::Connecting;
            self.send_hello(transport, config, now_ms)?;
            self.next_retry_at_ms = Some(now_ms.saturating_add(HELLO_RETRY_MS));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bm_core::{BlockDelta, BlockPos};
    use bm_protocol::{MAX_DELTAS_PER_BATCH, MAX_FRAME_BYTES};
    use std::collections::VecDeque;

    struct MockTransport {
        incoming: VecDeque<String>,
        outgoing: Vec<String>,
        errors: VecDeque<String>,
        fail_send: bool,
    }

    impl MockTransport {
        fn with(messages: impl IntoIterator<Item = String>) -> Self {
            Self {
                incoming: messages.into_iter().collect(),
                outgoing: Vec::new(),
                errors: VecDeque::new(),
                fail_send: false,
            }
        }
    }

    impl SyncTransport for MockTransport {
        fn poll_raw(&mut self) -> Result<Option<String>, SyncError> {
            if let Some(message) = self.errors.pop_front() {
                return Err(SyncError::Transport(message));
            }
            Ok(self.incoming.pop_front())
        }

        fn send_raw(&mut self, raw: &str) -> Result<(), SyncError> {
            if self.fail_send {
                return Err(SyncError::Transport("sem rede".to_string()));
            }
            self.outgoing.push(raw.to_string());
            Ok(())
        }
    }

    fn test_config() -> SyncConfig {
        let token = AuthToken::parse("bm_secret_token_123456").unwrap();
        SyncConfig::new(ConnectionMode::Relay, "wss://relay.example/ws", token)
    }

    fn world_info(ts: i64, seed: i64) -> String {
        serde_json::to_string(&Envelope::new(
            ts,
            ServerMessage::WorldInfo {
                server_name: "Servidor Basalt".to_string(),
                seed: Seed(seed),
                default_dimension: Dimension::Overworld,
                bedrock_version: "1.26.70".to_string(),
            },
        ))
        .unwrap()
    }

    fn batch(ts: i64, deltas: Vec<BlockDelta>) -> String {
        serde_json::to_string(&Envelope::new(ts, ServerMessage::DeltaBatch { deltas })).unwrap()
    }

    fn delta(x: i32, block: &str, updated_at_ms: i64) -> BlockDelta {
        BlockDelta {
            dimension: Dimension::Overworld,
            pos: BlockPos::new(x, 65, -10),
            block_id: block.to_string(),
            updated_at_ms,
        }
    }

    #[test]
    fn applies_world_info_and_marks_dirty_tile_on_delta() {
        let info = world_info(1, 999);
        let batch = batch(2, vec![delta(300, "minecraft:cobblestone", 2)]);

        let mut transport = MockTransport::with([info, batch]);
        let mut state = SyncState::default();
        let config = test_config();
        let processed = state.poll_all(&mut transport, &config, 2).unwrap();

        assert_eq!(processed, 2);
        assert_eq!(state.connection, ConnectionState::Connected);
        assert_eq!(state.seed, Some(Seed(999)));
        assert_eq!(
            state.dirty_tiles,
            vec![(Dimension::Overworld, TilePos::new(1, -1))]
        );
        assert_eq!(state.last_delta_timestamp_ms, Some(2));
    }

    #[test]
    fn ignores_delta_with_equal_timestamp() {
        let mut state = SyncState::default();
        let config = test_config();
        let mut transport = MockTransport::with([
            world_info(1, 5),
            batch(2, vec![delta(300, "minecraft:stone", 10)]),
            batch(3, vec![delta(300, "minecraft:dirt", 10)]),
        ]);
        state.poll_all(&mut transport, &config, 3).unwrap();

        let stored = state
            .deltas
            .for_tile(Dimension::Overworld, TilePos::new(1, -1));
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].block_id, "minecraft:stone");
        assert_eq!(state.dirty_tiles.len(), 1);
    }

    #[test]
    fn hello_carries_last_delta_cursor() {
        let mut state = SyncState::default();
        let config = test_config();
        let mut transport = MockTransport::with([
            world_info(1, 5),
            batch(4, vec![delta(300, "minecraft:stone", 42)]),
        ]);
        state.poll_all(&mut transport, &config, 5).unwrap();

        let hello = state.hello_message(config.token.clone(), 100);
        match hello.payload {
            ClientMessage::Hello {
                since_timestamp_ms, ..
            } => assert_eq!(since_timestamp_ms, Some(42)),
            other => panic!("esperado hello, veio {other:?}"),
        }

        state.send_hello(&mut transport, &config, 100).unwrap();
        let sent = transport.outgoing.last().unwrap();
        assert!(sent.contains(r#""type":"hello""#));
        assert!(sent.contains(r#""since_timestamp_ms":42"#));
        assert!(!format!("{state:?}").contains("bm_secret_token_123456"));
    }

    #[test]
    fn backoff_doubles_and_caps() {
        let mut state = SyncState::default();
        let mut config = test_config();
        config.reconnect_initial_ms = 1_000;
        config.reconnect_max_ms = 30_000;

        let mut now = 0;
        let expected = [1_000, 2_000, 4_000, 8_000, 16_000, 30_000, 30_000];
        for delay in expected {
            let message = "falha".to_string();
            state.note_failure(now, &config, message);
            assert_eq!(state.reconnect_delay_ms(&config), delay);
            assert_eq!(state.next_retry_at_ms, Some(now + delay));
            now += delay;
        }
    }

    #[test]
    fn heartbeat_timeout_schedules_reconnect_and_tick_resends_hello() {
        let mut state = SyncState::default();
        let config = test_config();
        let mut transport = MockTransport::with([world_info(1_000, 5)]);
        state.poll_all(&mut transport, &config, 1_000).unwrap();
        assert_eq!(state.connection, ConnectionState::Connected);

        // Dentro do timeout nada acontece.
        state.tick(&mut transport, &config, 20_000).unwrap();
        assert_eq!(state.connection, ConnectionState::Connected);
        assert!(transport.outgoing.is_empty());

        // 45 s sem mensagens: derruba e agenda para +1 s.
        state.tick(&mut transport, &config, 46_001).unwrap();
        assert!(matches!(state.connection, ConnectionState::Error(_)));
        assert_eq!(state.next_retry_at_ms, Some(47_001));
        assert_eq!(state.reconnect_attempts, 1);

        // Antes da hora, não envia.
        state.tick(&mut transport, &config, 47_000).unwrap();
        assert!(transport.outgoing.is_empty());

        // Na hora, envia hello novamente.
        state.tick(&mut transport, &config, 47_001).unwrap();
        assert_eq!(state.connection, ConnectionState::Connecting);
        assert_eq!(transport.outgoing.len(), 1);

        // Resposta reencontra a sessão e zera o backoff.
        transport.incoming.push_back(world_info(47_500, 5));
        state.poll_all(&mut transport, &config, 47_500).unwrap();
        assert_eq!(state.connection, ConnectionState::Connected);
        assert_eq!(state.reconnect_attempts, 0);
        assert_eq!(state.next_retry_at_ms, None);
    }

    #[test]
    fn connecting_tick_sends_one_hello_until_retry_interval_expires() {
        let mut state = SyncState::default();
        let config = test_config();
        let mut transport = MockTransport::with([]);

        state.tick(&mut transport, &config, 100).unwrap();
        for now_ms in [200, 500, 1_099] {
            state.tick(&mut transport, &config, now_ms).unwrap();
        }

        assert_eq!(transport.outgoing.len(), 1);
        assert_eq!(state.next_retry_at_ms, Some(100 + HELLO_RETRY_MS));
    }

    #[test]
    fn connecting_tick_retries_hello_after_interval() {
        let mut state = SyncState::default();
        let config = test_config();
        let mut transport = MockTransport::with([]);

        state.tick(&mut transport, &config, 100).unwrap();
        state
            .tick(&mut transport, &config, 100 + HELLO_RETRY_MS - 1)
            .unwrap();
        assert_eq!(transport.outgoing.len(), 1);
        state
            .tick(&mut transport, &config, 100 + HELLO_RETRY_MS)
            .unwrap();

        assert_eq!(transport.outgoing.len(), 2);
        assert_eq!(state.next_retry_at_ms, Some(100 + 2 * HELLO_RETRY_MS));
    }

    #[test]
    fn world_info_stops_connecting_hello_retries() {
        let mut state = SyncState::default();
        let config = test_config();
        let mut transport = MockTransport::with([]);

        state.tick(&mut transport, &config, 100).unwrap();
        transport.incoming.push_back(world_info(200, 5));
        state.poll_all(&mut transport, &config, 200).unwrap();
        state
            .tick(&mut transport, &config, 100 + HELLO_RETRY_MS * 10)
            .unwrap();

        assert_eq!(state.connection, ConnectionState::Connected);
        assert_eq!(transport.outgoing.len(), 1);
        assert_eq!(state.next_retry_at_ms, None);
    }

    #[test]
    fn world_change_clears_deltas_and_cursor() {
        let mut state = SyncState::default();
        let config = test_config();
        let mut transport = MockTransport::with([
            world_info(1, 5),
            batch(2, vec![delta(300, "minecraft:stone", 10)]),
            world_info(3, 6),
        ]);
        state.poll_all(&mut transport, &config, 3).unwrap();

        assert_eq!(state.seed, Some(Seed(6)));
        assert!(state.deltas.is_empty());
        assert!(state.dirty_tiles.is_empty());
        assert_eq!(state.last_delta_timestamp_ms, None);

        // Mesma seed não limpa nada.
        let mut same = MockTransport::with([world_info(4, 6)]);
        state.poll_all(&mut same, &config, 4).unwrap();
        assert_eq!(state.seed, Some(Seed(6)));
    }

    #[test]
    fn protocol_error_stops_poll_and_marks_error_without_token() {
        let mut state = SyncState::default();
        let config = test_config();
        let mut transport = MockTransport::with([
            r#"{"version":99,"timestamp_ms":1,"payload":{"type":"heartbeat"}}"#.to_string(),
            world_info(2, 5),
        ]);
        let result = state.poll_all(&mut transport, &config, 10);
        assert!(matches!(result, Err(SyncError::Protocol(_))));
        assert!(matches!(state.connection, ConnectionState::Error(_)));
        assert_eq!(state.reconnect_attempts, 1);
        assert_eq!(state.next_retry_at_ms, Some(1_010));
        // A mensagem seguinte não foi consumida.
        assert_eq!(transport.incoming.len(), 1);
        assert!(!format!("{:?}", state.connection).contains("bm_secret_token_123456"));
    }

    #[test]
    fn send_failure_is_recorded() {
        let mut state = SyncState::default();
        let config = test_config();
        let mut transport = MockTransport::with([]);
        transport.fail_send = true;
        assert!(state.send_hello(&mut transport, &config, 500).is_err());
        assert!(matches!(state.connection, ConnectionState::Error(_)));
        assert_eq!(state.next_retry_at_ms, Some(1_500));
    }

    #[test]
    fn transport_error_schedules_retry_and_hello_resends_cursor() {
        let mut state = SyncState::default();
        let mut config = test_config();
        config.reconnect_initial_ms = 1_000;
        let mut transport = MockTransport::with([
            world_info(1_000, 5),
            batch(1_010, vec![delta(300, "minecraft:stone", 42)]),
        ]);
        state.poll_all(&mut transport, &config, 1_010).unwrap();
        assert_eq!(state.last_delta_timestamp_ms, Some(42));

        transport
            .errors
            .push_back("conexão encerrada pelo servidor".to_string());
        let err = state.poll_all(&mut transport, &config, 2_000).unwrap_err();
        assert!(matches!(err, SyncError::Transport(_)));
        assert!(matches!(state.connection, ConnectionState::Error(_)));
        assert_eq!(state.next_retry_at_ms, Some(3_000));

        // Antes da hora não reenvia; na hora, manda hello com o cursor salvo.
        state.tick(&mut transport, &config, 2_999).unwrap();
        assert!(transport.outgoing.is_empty());
        state.tick(&mut transport, &config, 3_000).unwrap();
        let hello = transport.outgoing.last().unwrap();
        assert!(hello.contains(r#""type":"hello""#));
        assert!(hello.contains(r#""since_timestamp_ms":42"#));

        // A resposta reencontra a sessão, avança o cursor e zera o backoff.
        transport.incoming.push_back(world_info(3_050, 5));
        transport
            .incoming
            .push_back(batch(3_100, vec![delta(301, "minecraft:dirt", 50)]));
        state.poll_all(&mut transport, &config, 3_100).unwrap();
        assert_eq!(state.connection, ConnectionState::Connected);
        assert_eq!(state.last_delta_timestamp_ms, Some(50));
        assert_eq!(state.reconnect_attempts, 0);
        assert_eq!(state.next_retry_at_ms, None);
        assert!(!format!("{state:?}").contains("bm_secret_token_123456"));
    }

    #[test]
    fn out_of_order_deltas_keep_the_latest_timestamp() {
        let mut state = SyncState::default();
        let config = test_config();
        let mut transport = MockTransport::with([
            world_info(1, 5),
            batch(2, vec![delta(300, "minecraft:dirt", 100)]),
            batch(3, vec![delta(300, "minecraft:stone", 50)]),
            batch(4, vec![delta(301, "minecraft:stone", 50)]),
            batch(5, vec![delta(301, "minecraft:diamond_block", 120)]),
        ]);
        state.poll_all(&mut transport, &config, 5).unwrap();

        let tile = state
            .deltas
            .for_tile(Dimension::Overworld, TilePos::new(1, -1));
        assert_eq!(tile.len(), 2);
        let first = tile.iter().find(|d| d.pos.x == 300).unwrap();
        assert_eq!(first.block_id, "minecraft:dirt");
        assert_eq!(first.updated_at_ms, 100);
        let second = tile.iter().find(|d| d.pos.x == 301).unwrap();
        assert_eq!(second.block_id, "minecraft:diamond_block");
        assert_eq!(second.updated_at_ms, 120);
        assert_eq!(state.last_delta_timestamp_ms, Some(120));
    }

    #[test]
    fn short_token_is_rejected_before_any_connection() {
        assert!(AuthToken::parse("curto").is_err());
        assert!(AuthToken::parse("").is_err());
        let token = AuthToken::parse("bm_secret_token_123456").unwrap();
        assert_eq!(format!("{token:?}"), "AuthToken([REDACTED])");
    }

    #[test]
    fn oversized_batch_is_rejected_and_schedules_retry() {
        let mut state = SyncState::default();
        let config = test_config();
        let deltas: Vec<BlockDelta> = (0..=MAX_DELTAS_PER_BATCH)
            .map(|i| delta(i as i32, "minecraft:stone", 10))
            .collect();
        let mut transport = MockTransport::with([batch(1, deltas), world_info(2, 5)]);
        let result = state.poll_all(&mut transport, &config, 100);
        assert!(matches!(
            result,
            Err(SyncError::Protocol(ProtocolError::BatchTooLarge { .. }))
        ));
        assert!(matches!(state.connection, ConnectionState::Error(_)));
        assert_eq!(state.next_retry_at_ms, Some(1_100));
        assert_eq!(transport.incoming.len(), 1);
        assert!(state.deltas.is_empty());
    }

    #[test]
    fn oversized_frame_is_rejected_and_schedules_retry() {
        let mut state = SyncState::default();
        let config = test_config();
        let raw = " ".repeat(MAX_FRAME_BYTES + 1);
        let mut transport = MockTransport::with([raw]);
        let result = state.poll_all(&mut transport, &config, 50);
        assert!(matches!(
            result,
            Err(SyncError::Protocol(ProtocolError::FrameTooLarge { .. }))
        ));
        assert!(matches!(state.connection, ConnectionState::Error(_)));
        assert_eq!(state.next_retry_at_ms, Some(1_050));
    }
}
