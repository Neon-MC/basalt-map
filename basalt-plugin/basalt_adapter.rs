//! `basalt-map-net`: plugin nativo do Basalt BDS para o `basalt-map`.
//!
//! Este arquivo é copiado para `crates/basalt-server/src/plugin/basalt_map.rs` pelo
//! script `scripts/build-basalt-plugin.sh` e registrado em `plugin::builtin()`.
//!
//! Responsabilidades:
//! - ler `basalt-map.toml` no diretório de trabalho do processo;
//! - iniciar o [`Bridge`] (servidor WebSocket em task Tokio no mesmo processo);
//! - traduzir eventos do Basalt (colocação, quebra, explosão, líquidos) em deltas;
//! - consultar jogadores online a cada 2 s e publicar um `player_snapshot`.
//!
//! `PistonActivateEvent` não é disparado pelo nível atual do Basalt e não carrega os
//! blocos movidos; por isso não gera deltas.

use std::path::Path;
use std::time::Duration;

use bm_basalt_plugin::{
    BlockDelta, BlockPos, Bridge, BridgeConfig, BridgeConfigError, BridgeHandle, PlayerEntry,
    RunningBridge,
};
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tokio::time::timeout;
use tracing::{info, warn};

use super::event::{
    self, BlockBrokenEvent, BlockExplodeEvent, BlockPlaceEvent, LiquidFlowEvent, Priority,
};
use super::{Plugin, Server};

/// Nome do plugin no barramento de eventos e nos logs.
pub const PLUGIN_NAME: &str = "basalt-map-net";

/// Caminho do arquivo de configuração, relativo ao diretório de trabalho do Basalt.
const CONFIG_PATH: &str = "basalt-map.toml";

/// Intervalo entre consultas da lista de jogadores online.
const PLAYER_POLL_INTERVAL: Duration = Duration::from_secs(2);

/// Tempo máximo de espera pela resposta de `player.info().get()`.
const PLAYER_INFO_TIMEOUT: Duration = Duration::from_millis(300);

/// Plugin nativo que expõe o mundo ao app `basalt-map`.
pub struct BasaltMap {
    running: Option<RunningBridge>,
    poller: Option<JoinHandle<()>>,
}

impl BasaltMap {
    /// Cria o plugin desabilitado; a configuração é lida em `on_enable`.
    pub fn new() -> Self {
        Self {
            running: None,
            poller: None,
        }
    }
}

impl Default for BasaltMap {
    fn default() -> Self {
        Self::new()
    }
}

/// Converte o nome canônico de dimensão do Basalt para o identificador do protocolo.
///
/// - `overworld`/`minecraft:overworld` → `minecraft:overworld`
/// - `nether`/`minecraft:nether` → `minecraft:nether`
/// - `the_end`/`minecraft:the_end` → `minecraft:the_end`
/// - Dimensão customizada com namespace fica como está; sem namespace recebe `minecraft:`.
pub fn dimension_from_basalt(dim_name: &str) -> String {
    match dim_name {
        "overworld" | "minecraft:overworld" => "minecraft:overworld".to_string(),
        "nether" | "minecraft:nether" => "minecraft:nether".to_string(),
        "the_end" | "minecraft:the_end" => "minecraft:the_end".to_string(),
        "" => "minecraft:overworld".to_string(),
        other if other.contains(':') => other.to_string(),
        other => format!("minecraft:{other}"),
    }
}

fn dimension_now() -> String {
    dimension_from_basalt(event::dimension().name())
}

fn pos_from(position: [i32; 3]) -> BlockPos {
    BlockPos::new(position[0], position[1], position[2])
}

/// Ouve o barramento de eventos do Basalt e traduz cada um em um delta de bloco.
fn register_listeners(handle: BridgeHandle) {
    let place = handle.clone();
    event::listen::<BlockPlaceEvent>(PLUGIN_NAME, Priority::Monitor, true, move |event| {
        place.delta(BlockDelta::new(
            dimension_now(),
            pos_from(event.position),
            event.block.clone(),
        ));
    });

    // O bloco quebrado vira ar; `BlockBrokenEvent.block` é o bloco antigo.
    let broken = handle.clone();
    event::listen::<BlockBrokenEvent>(PLUGIN_NAME, Priority::Monitor, true, move |event| {
        broken.delta(BlockDelta::new(
            dimension_now(),
            pos_from(event.position),
            "minecraft:air",
        ));
    });

    // A explosão remove o bloco atingido; os blocos ao redor têm seus próprios eventos.
    let exploded = handle.clone();
    event::listen::<BlockExplodeEvent>(PLUGIN_NAME, Priority::Monitor, true, move |event| {
        exploded.delta(BlockDelta::new(
            dimension_now(),
            pos_from(event.position),
            "minecraft:air",
        ));
    });

    // O líquido que ocupa a posição destino é registrado com o nome do bloco resultante.
    let liquid = handle;
    event::listen::<LiquidFlowEvent>(PLUGIN_NAME, Priority::Monitor, true, move |event| {
        liquid.delta(BlockDelta::new(
            dimension_now(),
            pos_from(event.position),
            event.block.name.clone(),
        ));
    });
}

fn player_entry(info: super::PlayerInfo) -> PlayerEntry {
    let id = if info.xuid.is_empty() {
        format!("runtime:{}", info.runtime_id)
    } else {
        info.xuid.clone()
    };
    PlayerEntry {
        id,
        name: info.name,
        dimension: dimension_from_basalt(info.dimension.name()),
        x: f64::from(info.position[0]),
        y: f64::from(info.position[1]),
        z: f64::from(info.position[2]),
        yaw: Some(info.yaw),
    }
}

/// Consulta periódica dos jogadores online até o plugin ser desabilitado.
async fn player_poll_loop(
    server: Server,
    handle: BridgeHandle,
    mut shutdown: watch::Receiver<bool>,
) {
    let mut ticker = tokio::time::interval(PLAYER_POLL_INTERVAL);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            biased;
            _ = shutdown.changed() => break,
            _ = ticker.tick() => {
                let mut entries = Vec::new();
                for player in server.players() {
                    // `PlayerRef` só traz identidade; posição/dimensão vêm de `PlayerHandle::info`.
                    let player_handle = server.player_handle(player.runtime_id);
                    match timeout(PLAYER_INFO_TIMEOUT, player_handle.info().get()).await {
                        Ok(Some(info)) => entries.push(player_entry(info)),
                        Ok(None) => {}
                        Err(_) => warn!(
                            runtime_id = player.runtime_id,
                            "basalt-map-net: timeout ao consultar jogador"
                        ),
                    }
                }
                handle.players(entries);
            }
        }
    }
}

impl Plugin for BasaltMap {
    fn name(&self) -> &str {
        PLUGIN_NAME
    }

    fn on_enable(&mut self, server: &Server) {
        let mut config = match BridgeConfig::load(Path::new(CONFIG_PATH)) {
            Ok(config) => config,
            Err(BridgeConfigError::NotConfigured(_)) => {
                warn!(
                    "basalt-map-net: {CONFIG_PATH} não encontrado; plugin desativado (copie basalt-map.toml.example)"
                );
                return;
            }
            Err(error) => {
                // A mensagem de erro nunca inclui o token.
                warn!(%error, "basalt-map-net: configuração inválida; plugin desativado");
                return;
            }
        };

        match server.world().get_seed() {
            Some(seed) => config.seed = seed,
            None => {
                warn!("basalt-map-net: seed do mundo indisponível; usando 0");
                config.seed = 0;
            }
        }

        let bridge = match Bridge::new(config) {
            Ok(bridge) => bridge,
            Err(error) => {
                warn!(%error, "basalt-map-net: não foi possível criar o bridge; plugin desativado");
                return;
            }
        };
        let handle = bridge.handle();
        let running = match bridge.start() {
            Ok(running) => running,
            Err(error) => {
                warn!(%error, "basalt-map-net: não foi possível iniciar o WebSocket; plugin desativado");
                return;
            }
        };
        info!(
            addr = %running.local_addr(),
            "basalt-map-net: WebSocket do basalt-map ouvindo (use wss:// via proxy reverso fora da LAN/VPN)"
        );

        register_listeners(handle.clone());

        let runtime = match tokio::runtime::Handle::try_current() {
            Ok(runtime) => runtime,
            Err(_) => {
                warn!("basalt-map-net: runtime Tokio indisponível; plugin desativado");
                running.stop();
                return;
            }
        };
        let shutdown = running.shutdown_signal();
        let server = server.clone();
        self.poller = Some(runtime.spawn(player_poll_loop(server, handle, shutdown)));
        self.running = Some(running);
    }

    fn on_disable(&mut self, _server: &Server) {
        if let Some(poller) = self.poller.take() {
            poller.abort();
        }
        if let Some(running) = self.running.take() {
            running.stop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::dimension_from_basalt;

    #[test]
    fn maps_basalt_dimensions_to_protocol_ids() {
        assert_eq!(dimension_from_basalt("overworld"), "minecraft:overworld");
        assert_eq!(dimension_from_basalt("minecraft:overworld"), "minecraft:overworld");
        assert_eq!(dimension_from_basalt("nether"), "minecraft:nether");
        assert_eq!(dimension_from_basalt("the_end"), "minecraft:the_end");
        assert_eq!(dimension_from_basalt("my_pack:sky"), "my_pack:sky");
        assert_eq!(dimension_from_basalt("custom"), "minecraft:custom");
        assert_eq!(dimension_from_basalt(""), "minecraft:overworld");
    }
}
