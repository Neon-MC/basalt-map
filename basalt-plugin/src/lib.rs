//! `bm-basalt-plugin` — plugin nativo do Basalt BDS para o `basalt-map`.
//!
//! O crate é standalone (não depende dos crates do workspace `basalt-map`) e é copiado
//! como path dependency para o workspace do Basalt. Ele expõe:
//!
//! - [`BridgeConfig`] / [`SecretToken`]: configuração vinda de `basalt-map.toml`;
//! - [`Bridge`] / [`BridgeHandle`]: entrada de deltas e jogadores vinda do adaptador;
//! - [`RunningBridge`]: servidor WebSocket rodando como task Tokio;
//! - os tipos wire do protocolo `v1` ([`BlockDelta`], [`PlayerEntry`], [`Envelope`], ...).
//!
//! O `basalt_adapter.rs` (na raiz do crate) é a camada fina que usa a API interna do
//! Basalt para alimentar o [`BridgeHandle`].

mod config;
mod hub;
mod server;
mod wire;

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use thiserror::Error;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;

pub use config::{
    BridgeConfig, BridgeConfigError, SecretToken, DEFAULT_BEDROCK_VERSION, DEFAULT_FLUSH_INTERVAL_MS,
    DEFAULT_HEARTBEAT_SECONDS, DEFAULT_LISTEN, DEFAULT_MAX_CONNECTIONS, DEFAULT_MAX_HISTORY,
    DEFAULT_SERVER_NAME, MAX_DELTAS_PER_BATCH, MAX_FRAME_BYTES, MIN_TOKEN_LENGTH, PROTOCOL_VERSION,
};
pub use wire::{BlockDelta, BlockPos, ClientMessage, Envelope, PlayerEntry, ServerMessage};

use hub::{run_hub, HubInput, HubShared};

/// Erros ao criar ou iniciar o bridge.
#[derive(Debug, Error)]
pub enum BridgeError {
    /// Configuração inválida.
    #[error("configuração inválida: {0}")]
    Config(#[from] BridgeConfigError),

    /// Não foi possível abrir o endereço de escuta.
    #[error("falha ao abrir o endereço de escuta: {0}")]
    Bind(#[from] std::io::Error),

    /// É preciso estar dentro de um runtime Tokio para iniciar o bridge.
    #[error("é preciso estar dentro de um runtime Tokio para iniciar o bridge")]
    NoRuntime,
}

/// Alça clonável para o adaptador publicar deltas de bloco e jogadores.
#[derive(Clone)]
pub struct BridgeHandle {
    input_tx: mpsc::UnboundedSender<HubInput>,
}

impl BridgeHandle {
    /// Enfileira uma alteração de bloco. O hub atribui `updated_at_ms` e agrupa em lote.
    pub fn delta(&self, delta: BlockDelta) {
        let _ = self.input_tx.send(HubInput::Delta(delta));
    }

    /// Publica a lista completa de jogadores online (substitui a anterior).
    pub fn players(&self, players: Vec<PlayerEntry>) {
        let _ = self.input_tx.send(HubInput::Players(players));
    }
}

/// Ponto de entrada do plugin: configurar, obter a alça e iniciar o servidor.
pub struct Bridge {
    config: BridgeConfig,
    handle: BridgeHandle,
    input_rx: Option<mpsc::UnboundedReceiver<HubInput>>,
}

impl Bridge {
    /// Cria o bridge e sua alça. O bind TCP acontece em [`Bridge::start`].
    pub fn new(config: BridgeConfig) -> Result<Self, BridgeError> {
        if config.listen.trim().is_empty() {
            return Err(BridgeConfigError::InvalidListen.into());
        }
        let (input_tx, input_rx) = mpsc::unbounded_channel();
        Ok(Self {
            config,
            handle: BridgeHandle { input_tx },
            input_rx: Some(input_rx),
        })
    }

    /// Alça para o adaptador publicar eventos antes ou depois de [`Bridge::start`].
    pub fn handle(&self) -> BridgeHandle {
        self.handle.clone()
    }

    /// Faz o bind TCP e inicia o hub e o accept loop no runtime Tokio atual.
    ///
    /// `local_addr()` do [`RunningBridge`] informa a porta efetiva (útil com `:0`).
    pub fn start(mut self) -> Result<RunningBridge, BridgeError> {
        let runtime = tokio::runtime::Handle::try_current().map_err(|_| BridgeError::NoRuntime)?;
        let listener = std::net::TcpListener::bind(&self.config.listen)?;
        listener.set_nonblocking(true)?;
        let local_addr = listener.local_addr()?;
        let tokio_listener = {
            let _guard = runtime.enter();
            tokio::net::TcpListener::from_std(listener)?
        };

        let shared = Arc::new(HubShared::new(self.config.clone()));
        let (stop_tx, stop_rx) = watch::channel(false);
        let input_rx = self
            .input_rx
            .take()
            .expect("Bridge::start consome o bridge uma única vez");
        let hub_task = runtime.spawn(run_hub(Arc::clone(&shared), input_rx, stop_rx.clone()));
        let accept_task =
            runtime.spawn(server::accept_loop(tokio_listener, shared, stop_rx));
        Ok(RunningBridge {
            local_addr,
            stop_tx,
            tasks: Mutex::new(vec![accept_task, hub_task]),
        })
    }
}

/// Bridge em execução. `stop()` sinaliza e `shutdown()` aguarda as tasks terminarem.
pub struct RunningBridge {
    local_addr: SocketAddr,
    stop_tx: watch::Sender<bool>,
    tasks: Mutex<Vec<JoinHandle<()>>>,
}

impl RunningBridge {
    /// Endereço efetivo em que o WebSocket está escutando.
    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    /// Sinaliza o encerramento: novas conexões param e os clientes recebem Close 1001.
    /// Idempotente; não bloqueia.
    pub fn stop(&self) {
        let _ = self.stop_tx.send(true);
    }

    /// Sinal de encerramento para a task do adaptador (poller de jogadores).
    pub fn shutdown_signal(&self) -> watch::Receiver<bool> {
        self.stop_tx.subscribe()
    }

    /// Sinaliza e aguarda o hub e o accept loop terminarem (com timeout de segurança).
    pub async fn shutdown(self) {
        let _ = self.stop_tx.send(true);
        let tasks = std::mem::take(
            &mut *self
                .tasks
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
        );
        for task in tasks {
            let _ = tokio::time::timeout(Duration::from_secs(2), task).await;
        }
    }
}

impl Drop for RunningBridge {
    fn drop(&mut self) {
        let _ = self.stop_tx.send(true);
        if let Ok(mut tasks) = self.tasks.lock() {
            for task in tasks.drain(..) {
                task.abort();
            }
        }
    }
}
