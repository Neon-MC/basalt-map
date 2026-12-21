//! Sessão de rede isolada da thread de UI.

use bm_core::{Dimension, PlayerState, Seed, TilePos};
use bm_protocol::AuthToken;
use bm_storage::{ConnectionMode, InMemoryDeltaStore};
use bm_sync::{ConnectionState, SyncConfig, SyncState, SyncTransport, WebSocketTransport};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Estado de sync transferido para a thread de UI.
pub struct SyncUpdate {
    /// Situação atual da conexão.
    pub connection: ConnectionState,
    /// Seed informada pelo servidor, se recebida.
    pub seed: Option<Seed>,
    /// Dimensão padrão informada pelo servidor.
    pub default_dimension: Dimension,
    /// Nome amigável do servidor.
    pub server_name: Option<String>,
    /// Jogadores do snapshot mais recente.
    pub players: Vec<PlayerState>,
    /// Deltas consolidados.
    pub deltas: InMemoryDeltaStore,
    /// Tiles alterados desde a atualização anterior.
    pub dirty_tiles: Vec<(Dimension, TilePos)>,
}

enum Command {
    Configure(SyncConfig),
    Disconnect,
    Shutdown,
}

/// Worker que mantém `SyncState` e o transporte fora da thread de UI.
pub struct SyncWorker {
    tx: Sender<Command>,
    rx: Receiver<SyncUpdate>,
    thread: Option<JoinHandle<()>>,
}

impl SyncWorker {
    /// Inicia a thread de sessão, sem conexão até receber configuração válida.
    pub fn spawn() -> Self {
        let (tx, command_rx) = mpsc::channel();
        let (update_tx, rx) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("bm-sync-session".to_string())
            .spawn(move || run(command_rx, update_tx))
            .ok();
        Self { tx, rx, thread }
    }

    /// Configura uma sessão autenticada.
    pub fn configure(&self, mode: ConnectionMode, url: String, raw_token: String) {
        let Ok(token) = AuthToken::parse(raw_token) else {
            let _ = self.tx.send(Command::Disconnect);
            return;
        };
        let _ = self
            .tx
            .send(Command::Configure(SyncConfig::new(mode, url, token)));
    }

    /// Interrompe a sessão atual.
    pub fn disconnect(&self) {
        let _ = self.tx.send(Command::Disconnect);
    }

    /// Coleta atualizações sem bloquear a thread de UI.
    pub fn drain_updates(&self) -> Vec<SyncUpdate> {
        let mut updates = Vec::new();
        loop {
            match self.rx.try_recv() {
                Ok(update) => updates.push(update),
                Err(TryRecvError::Empty | TryRecvError::Disconnected) => return updates,
            }
        }
    }
}

impl Drop for SyncWorker {
    fn drop(&mut self) {
        let _ = self.tx.send(Command::Shutdown);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct FailedTransport;

impl SyncTransport for FailedTransport {
    fn poll_raw(&mut self) -> Result<Option<String>, bm_sync::SyncError> {
        Ok(None)
    }

    fn send_raw(&mut self, _raw: &str) -> Result<(), bm_sync::SyncError> {
        Err(bm_sync::SyncError::Transport(
            "não foi possível iniciar o WebSocket".to_string(),
        ))
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(i64::MAX as u128) as i64
}

fn snapshot(state: &SyncState, include_dirty: bool) -> SyncUpdate {
    SyncUpdate {
        connection: state.connection.clone(),
        seed: state.seed,
        default_dimension: state.default_dimension,
        server_name: state.server_name.clone(),
        players: state.players.clone(),
        deltas: state.deltas.clone(),
        dirty_tiles: if include_dirty {
            state.dirty_tiles.clone()
        } else {
            Vec::new()
        },
    }
}

fn run(commands: Receiver<Command>, updates: Sender<SyncUpdate>) {
    let mut config: Option<SyncConfig> = None;
    let mut state = SyncState::default();
    let mut transport: Option<WebSocketTransport> = None;
    let mut last_published = ConnectionState::Disconnected;
    let mut published_delta_timestamp = None;
    loop {
        match commands.recv_timeout(Duration::from_millis(100)) {
            Ok(Command::Configure(next)) => {
                transport = None;
                state = SyncState::default();
                published_delta_timestamp = None;
                config = Some(next);
                last_published = ConnectionState::Disconnected;
            }
            Ok(Command::Disconnect) => {
                transport = None;
                config = None;
                state = SyncState::default();
                let _ = updates.send(snapshot(&state, false));
                last_published = ConnectionState::Disconnected;
                published_delta_timestamp = None;
            }
            Ok(Command::Shutdown) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }

        let Some(config) = config.as_ref() else {
            continue;
        };
        let now = now_ms();
        if state.connection == ConnectionState::Connecting
            && state
                .last_rx_at_ms
                .is_some_and(|last| now.saturating_sub(last) > config.heartbeat_timeout_ms)
        {
            state.connection =
                ConnectionState::Error("tempo esgotado aguardando o servidor".to_string());
            state.reconnect_attempts = state.reconnect_attempts.saturating_add(1);
            state.next_retry_at_ms = Some(now.saturating_add(state.reconnect_delay_ms(config)));
            transport = None;
        }
        let retry_due = state
            .next_retry_at_ms
            .is_none_or(|retry_at| now >= retry_at);
        if transport.is_none() && state.connection != ConnectionState::Connected && retry_due {
            match WebSocketTransport::connect(config.endpoint_url.clone()) {
                Ok(connected) => transport = Some(connected),
                Err(_) => {
                    let mut failed = FailedTransport;
                    let _ = state.tick(&mut failed, config, now);
                }
            }
        }

        let mut received_messages = false;
        if let Some(active) = transport.as_mut() {
            if state.connection != ConnectionState::Connecting
                || state
                    .next_retry_at_ms
                    .is_some_and(|retry_at| now >= retry_at)
            {
                let _ = state.tick(active, config, now);
            }
            match state.poll_all(active, config, now) {
                Ok(count) => received_messages = count > 0,
                Err(_) => transport = None,
            }
        }

        if state.connection != last_published || received_messages {
            let delta_changed = state.last_delta_timestamp_ms != published_delta_timestamp;
            let _ = updates.send(snapshot(&state, delta_changed));
            published_delta_timestamp = state.last_delta_timestamp_ms;
            last_published = state.connection.clone();
        }
    }
    drop(transport);
}
