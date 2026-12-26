//! Hub central: histórico limitado, fan-out para os clientes autenticados, timestamps
//! monotônicos, agrupamento de deltas, snapshot de jogadores e heartbeat.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use tokio::sync::{mpsc, watch};
use tokio::time::MissedTickBehavior;

use crate::config::{BridgeConfig, MAX_DELTAS_PER_BATCH};
use crate::wire::{encode_server, BlockDelta, PlayerEntry, ServerMessage};

/// Entrada enviada pelo adaptador para o hub.
#[derive(Debug)]
pub(crate) enum HubInput {
    /// Um delta de bloco ainda sem timestamp.
    Delta(BlockDelta),
    /// Lista completa de jogadores online no momento da consulta.
    Players(Vec<PlayerEntry>),
}

/// Relógio Unix em milissegundos.
pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

struct Subscriber {
    id: u64,
    tx: mpsc::UnboundedSender<String>,
}

struct HubState {
    config: BridgeConfig,
    last_ts: i64,
    history: VecDeque<BlockDelta>,
    latest_players: Vec<PlayerEntry>,
    subscribers: Vec<Subscriber>,
    next_subscriber_id: u64,
}

impl HubState {
    fn world_info(&self, timestamp_ms: i64) -> String {
        encode_server(
            timestamp_ms,
            ServerMessage::WorldInfo {
                server_name: self.config.server_name.clone(),
                seed: self.config.seed,
                default_dimension: "minecraft:overworld".to_string(),
                bedrock_version: self.config.bedrock_version.clone(),
            },
        )
    }

    fn player_snapshot(&self, timestamp_ms: i64) -> String {
        encode_server(
            timestamp_ms,
            ServerMessage::PlayerSnapshot {
                players: self.latest_players.clone(),
            },
        )
    }

    /// Envia um frame já serializado a todos os assinantes, descartando os que sumiram.
    fn broadcast_frame(&mut self, frame: String) {
        self.subscribers
            .retain(|subscriber| subscriber.tx.send(frame.clone()).is_ok());
    }

    fn broadcast_message(&mut self, timestamp_ms: i64, payload: ServerMessage) {
        let frame = encode_server(timestamp_ms, payload);
        self.broadcast_frame(frame);
    }

    /// Registra um assinante e devolve os frames iniciais (world_info, snapshot, histórico).
    /// Tudo é feito sob o mesmo lock, então nenhum delta ao vivo se perde nem chega antes
    /// do world_info; duplicatas entre histórico e live são inofensivas (LWW).
    fn subscribe(
        &mut self,
        since_timestamp_ms: Option<i64>,
    ) -> (u64, mpsc::UnboundedReceiver<String>, Vec<String>) {
        let (tx, rx) = mpsc::unbounded_channel();
        let id = self.next_subscriber_id;
        self.next_subscriber_id = self.next_subscriber_id.wrapping_add(1);
        self.subscribers.push(Subscriber { id, tx });

        let now = now_ms();
        let mut frames = Vec::new();
        frames.push(self.world_info(now));
        frames.push(self.player_snapshot(now));
        let retained: Vec<BlockDelta> = self
            .history
            .iter()
            .filter(|delta| match since_timestamp_ms {
                Some(cursor) => delta.updated_at_ms > cursor,
                None => true,
            })
            .cloned()
            .collect();
        for chunk in retained.chunks(MAX_DELTAS_PER_BATCH) {
            frames.push(encode_server(
                now,
                ServerMessage::DeltaBatch {
                    deltas: chunk.to_vec(),
                },
            ));
        }
        (id, rx, frames)
    }

    fn unsubscribe(&mut self, id: u64) {
        self.subscribers.retain(|subscriber| subscriber.id != id);
    }
}

/// Estado compartilhado entre o hub, o accept loop e as conexões WebSocket.
pub(crate) struct HubShared {
    state: Mutex<HubState>,
}

impl HubShared {
    pub(crate) fn new(config: BridgeConfig) -> Self {
        Self {
            state: Mutex::new(HubState {
                config,
                last_ts: 0,
                history: VecDeque::new(),
                latest_players: Vec::new(),
                subscribers: Vec::new(),
                next_subscriber_id: 1,
            }),
        }
    }

    pub(crate) fn max_connections(&self) -> usize {
        self.lock().config.max_connections
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HubState> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Token esperado, exposto só para a verificação de autenticação.
    pub(crate) fn token_matches(&self, candidate: &str) -> bool {
        self.lock().config.token.matches(candidate)
    }

    /// Consulta a config para o handshake não segurar o lock durante I/O.
    pub(crate) fn config_snapshot(&self) -> BridgeConfig {
        self.lock().config.clone()
    }

    pub(crate) fn subscribe(
        &self,
        since_timestamp_ms: Option<i64>,
    ) -> (u64, mpsc::UnboundedReceiver<String>, Vec<String>) {
        self.lock().subscribe(since_timestamp_ms)
    }

    pub(crate) fn unsubscribe(&self, id: u64) {
        self.lock().unsubscribe(id);
    }

    /// Frames de `request_snapshot`: world_info + player_snapshot atuais.
    pub(crate) fn snapshot_frames(&self) -> Vec<String> {
        let state = self.lock();
        let now = now_ms();
        vec![state.world_info(now), state.player_snapshot(now)]
    }

    /// Publica a lista de jogadores se ela mudou desde a última consulta.
    fn publish_players(&self, players: Vec<PlayerEntry>) {
        let mut state = self.lock();
        if state.latest_players == players {
            return;
        }
        state.latest_players = players;
        let now = now_ms();
        let frame = state.player_snapshot(now);
        state.broadcast_frame(frame);
    }

    /// Atribui timestamps monotônicos, guarda no histórico e transmite em lotes.
    fn publish_deltas(&self, deltas: &mut Vec<BlockDelta>) {
        if deltas.is_empty() {
            return;
        }
        let mut state = self.lock();
        let now = now_ms();
        for delta in deltas.iter_mut() {
            let timestamp = now.max(state.last_ts.saturating_add(1));
            state.last_ts = timestamp;
            delta.updated_at_ms = timestamp;
        }
        for delta in deltas.iter() {
            if state.history.len() >= state.config.max_history {
                state.history.pop_front();
            }
            state.history.push_back(delta.clone());
        }
        for chunk in deltas.chunks(MAX_DELTAS_PER_BATCH) {
            let frame = encode_server(now, ServerMessage::DeltaBatch { deltas: chunk.to_vec() });
            state.broadcast_frame(frame);
        }
    }

    fn heartbeat(&self) {
        let mut state = self.lock();
        let now = now_ms();
        state.broadcast_message(now, ServerMessage::Heartbeat);
    }

    /// Encerra os assinantes (as conexões fecham com 1001 ao ver o sinal de stop).
    pub(crate) fn close_all(&self) {
        let mut state = self.lock();
        state.subscribers.clear();
    }
}

/// Laço do hub: agrupa deltas até `flush_interval`/1024, publica jogadores e heartbeat.
pub(crate) async fn run_hub(
    shared: std::sync::Arc<HubShared>,
    mut input_rx: mpsc::UnboundedReceiver<HubInput>,
    mut stop_rx: watch::Receiver<bool>,
) {
    let config = shared.config_snapshot();
    let mut pending: Vec<BlockDelta> = Vec::new();
    let mut flush = tokio::time::interval(config.flush_interval);
    flush.set_missed_tick_behavior(MissedTickBehavior::Skip);
    flush.tick().await; // primeiro tick é imediato
    let mut heartbeat = tokio::time::interval(config.heartbeat_interval);
    heartbeat.set_missed_tick_behavior(MissedTickBehavior::Skip);
    heartbeat.tick().await;

    loop {
        tokio::select! {
            biased;
            _ = stop_rx.changed() => break,
            input = input_rx.recv() => match input {
                Some(HubInput::Delta(delta)) => {
                    pending.push(delta);
                    if pending.len() >= MAX_DELTAS_PER_BATCH {
                        shared.publish_deltas(&mut pending);
                        pending.clear();
                    }
                }
                Some(HubInput::Players(players)) => shared.publish_players(players),
                None => break,
            },
            _ = flush.tick() => {
                if !pending.is_empty() {
                    shared.publish_deltas(&mut pending);
                    pending.clear();
                }
            }
            _ = heartbeat.tick() => shared.heartbeat(),
        }
    }

    // Publica o que restou antes de sair, para não perder deltas já aceitos.
    if !pending.is_empty() {
        shared.publish_deltas(&mut pending);
    }
    shared.close_all();
}
