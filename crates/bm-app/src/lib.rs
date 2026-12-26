//! Casca da aplicação `basalt-map` integrando Slint aos crates de domínio.
//!
//! No Android, o ponto de entrada é `android_main` (com feature `android`).
//! No desktop, o binário `src/main.rs` chama [`run_desktop`] (com feature `desktop`).

#![allow(missing_docs)]

mod perf;
mod sync_worker;
mod tile_store;
mod worker;

use bm_core::{BlockPos, Dimension, PlayerState, Seed, TilePos, Waypoint, TILE_BLOCKS};
use bm_map::{
    recommended_cache_capacity, tile_base_factor, tile_level_for_zoom, tile_span_blocks,
    visible_tiles_at_level, Camera, PinchAnchor, TileBuffer, TileKey, TileRequestQueue,
    MAX_TILE_LEVEL, TILE_SIDE,
};
use bm_storage::{
    AppSettings, ConnectionMode, FileSettingsStore, FileTileDiskCache, SettingsStore,
};
use bm_sync::{ConnectionState, SyncState};
use perf::PerfProbe;
use slint::{
    Color, ComponentHandle, Image, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, Timer, TimerMode,
    VecModel,
};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;
use sync_worker::{SyncUpdate, SyncWorker};
use tile_store::TileImageCache;
use worker::{TileJob, TileWorker};

slint::include_modules!();

const DEFAULT_VIEWPORT_W: u32 = 384;
const DEFAULT_VIEWPORT_H: u32 = 512;
const MAX_VIEWPORT_DIM: u32 = 2048;
/// Anel de tiles considerado no dimensionamento do cache.
const PREFETCH_RING_TILES: usize = 1;
/// Fator de capacidade durante a troca de nível: o nível anterior continua
/// visível como fallback enquanto os tiles do novo nível são gerados.
const LEVEL_TRANSITION_CAPACITY_FACTOR: usize = 2;
const PLAYER_RGBA: u32 = 0x3BA5_5DFF;

fn viewport_dim(value: f32) -> Option<u32> {
    (value.is_finite() && value >= 1.0).then(|| (value.round() as u32).clamp(1, MAX_VIEWPORT_DIM))
}

/// Capacidade do cache de imagens para um nível de escala na viewport atual,
/// no zoom mínimo, já incluindo o anel de prefetch.
fn cache_capacity_for_viewport(width: u32, height: u32) -> usize {
    recommended_cache_capacity(f64::from(width), f64::from(height), PREFETCH_RING_TILES)
}

/// Capacidade durante a troca de nível (nível ativo + fallback do anterior).
fn transition_cache_capacity(base: usize) -> usize {
    base.saturating_mul(LEVEL_TRANSITION_CAPACITY_FACTOR)
}

fn map_tile_item(key: &TileKey, image: Image) -> MapTile {
    MapTile {
        tx: key.pos.x,
        tz: key.pos.z,
        factor: key.base_factor(),
        img: image,
    }
}

fn remove_from_model(keys: &mut Vec<TileKey>, model: &Rc<VecModel<MapTile>>, key: &TileKey) {
    if let Some(idx) = keys.iter().position(|k| k == key) {
        keys.remove(idx);
        let _ = model.remove(idx);
    }
}

/// Separa uma coordenada de mundo em índice de tile e posição local `[0, 256)`,
/// evitando perda de precisão do `f32` do Slint em coordenadas muito distantes.
fn split_world_coord(value: f64) -> (i32, f32) {
    let tile_blocks = f64::from(TILE_BLOCKS);
    let tile = (value / tile_blocks).floor();
    let local = (value - tile * tile_blocks) as f32;
    (tile as i32, local)
}

fn tile_image(buffer: &TileBuffer) -> Image {
    let pixels = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
        buffer.as_bytes(),
        TILE_SIDE as u32,
        TILE_SIDE as u32,
    );
    Image::from_rgba8(pixels)
}

fn marker_color(rgba: u32) -> Color {
    let [r, g, b, a] = rgba.to_be_bytes();
    Color::from_argb_u8(a, r, g, b)
}

/// Entradas que determinam os marcadores da camada de overlay; enquanto não
/// mudarem, os modelos Slint de jogadores e waypoints são reaproveitados.
#[derive(Clone, Debug, PartialEq)]
struct OverlayKey {
    dimension: Dimension,
    players: Vec<PlayerState>,
    waypoints: Vec<Waypoint>,
}

fn default_data_dir() -> PathBuf {
    #[cfg(target_os = "android")]
    {
        std::env::temp_dir().join("basalt_map")
    }
    #[cfg(not(target_os = "android"))]
    {
        PathBuf::from("data")
    }
}

/// Estado principal da aplicação coordenado pela thread de UI.
pub struct AppController {
    camera: Camera,
    dimension: Dimension,
    seed: Seed,
    show_terrain: bool,
    tile_level: u8,
    tiles: TileImageCache,
    map_tiles: Rc<VecModel<MapTile>>,
    tile_model_keys: Vec<TileKey>,
    fallback_tiles: Rc<VecModel<MapTile>>,
    fallback_model_keys: Vec<TileKey>,
    queue: TileRequestQueue,
    in_flight: usize,
    tile_revisions: HashMap<TileKey, u64>,
    job_revisions: HashMap<TileKey, u64>,
    worker: TileWorker,
    sync_worker: SyncWorker,
    sync: SyncState,
    players_ui_cache: Vec<PlayerState>,
    settings_store: FileSettingsStore,
    settings: AppSettings,
    next_waypoint_id: u64,
    viewport_w: u32,
    viewport_h: u32,
    pinch_anchor: Option<PinchAnchor>,
    overlay_inputs: Option<OverlayKey>,
    sync_world_initialized: bool,
    status_ui_cache: Option<String>,
    dimension_ui_cache: Option<Dimension>,
    seed_ui_cache: Option<Seed>,
    perf: PerfProbe,
}

/// Versão do cache em disco; o gerador real usa um namespace próprio para não
/// reaproveitar tiles gerados pelo placeholder.
#[cfg(feature = "basalt-2d")]
const GENERATOR_CACHE_VERSION: &str = "basalt-1.26.70-v2";
#[cfg(not(feature = "basalt-2d"))]
const GENERATOR_CACHE_VERSION: &str = "v2";

impl AppController {
    /// Inicializa o estado, carrega preferências locais e inicia a worker thread de tiles.
    pub fn new() -> Self {
        let data_dir = default_data_dir();
        let settings_store = FileSettingsStore::new(data_dir.join("settings.json"));
        let settings = settings_store.load().unwrap_or_default();
        let seed = settings.seed.unwrap_or(Seed(0));
        let disk_cache =
            FileTileDiskCache::new(data_dir.join("tile_cache"), GENERATOR_CACHE_VERSION);
        let next_waypoint_id = settings
            .waypoints
            .iter()
            .filter_map(|wp| wp.id.strip_prefix("wp_")?.parse::<u64>().ok())
            .max()
            .unwrap_or(0)
            + 1;
        let capacity = cache_capacity_for_viewport(DEFAULT_VIEWPORT_W, DEFAULT_VIEWPORT_H);

        Self {
            camera: Camera::default(),
            dimension: Dimension::Overworld,
            seed,
            show_terrain: true,
            tile_level: 0,
            tiles: TileImageCache::new(capacity),
            map_tiles: Rc::new(VecModel::from(Vec::<MapTile>::new())),
            tile_model_keys: Vec::new(),
            fallback_tiles: Rc::new(VecModel::from(Vec::<MapTile>::new())),
            fallback_model_keys: Vec::new(),
            queue: TileRequestQueue::default(),
            in_flight: 0,
            tile_revisions: HashMap::new(),
            job_revisions: HashMap::new(),
            worker: TileWorker::spawn(disk_cache),
            sync_worker: SyncWorker::spawn(),
            sync: SyncState::default(),
            players_ui_cache: Vec::new(),
            settings_store,
            settings,
            next_waypoint_id,
            viewport_w: DEFAULT_VIEWPORT_W,
            viewport_h: DEFAULT_VIEWPORT_H,
            pinch_anchor: None,
            overlay_inputs: None,
            sync_world_initialized: false,
            status_ui_cache: None,
            dimension_ui_cache: None,
            seed_ui_cache: None,
            perf: PerfProbe::new(),
        }
    }

    fn dispatch_pending(&mut self) {
        let span = f64::from(tile_span_blocks(self.tile_level));
        let center_tx = self.camera.center_x / span;
        let center_tz = self.camera.center_z / span;

        let max_in_flight = self.worker.max_in_flight();
        while self.in_flight < max_in_flight {
            let Some(key) = self.queue.pop_nearest(center_tx, center_tz) else {
                break;
            };
            let deltas = self
                .sync
                .deltas
                .for_tile_at_level(key.dimension, key.pos, key.level);
            if self.worker.submit(TileJob { key, deltas }) {
                let revision = *self.tile_revisions.get(&key).unwrap_or(&0);
                self.job_revisions.insert(key, revision);
                self.in_flight += 1;
            } else {
                self.queue.mark_done(&key);
                break;
            }
        }
    }

    fn tick_perf(&mut self, window: &MainWindow) {
        if let Some(report) =
            self.perf
                .tick(self.tiles.len(), self.tiles.capacity(), self.tile_level)
        {
            eprintln!("PERF {}", report.replace('\n', " | "));
            window.set_perf_text(report.into());
        }
    }

    fn remove_tile_from_models(&mut self, key: &TileKey) {
        remove_from_model(&mut self.tile_model_keys, &self.map_tiles, key);
        remove_from_model(&mut self.fallback_model_keys, &self.fallback_tiles, key);
    }

    fn insert_tile(&mut self, key: TileKey, image: Image) {
        let evicted = self.tiles.insert(key, image.clone());
        for old in evicted {
            self.remove_tile_from_models(&old);
        }
        let item = map_tile_item(&key, image);
        if key.level == self.tile_level {
            if let Some(idx) = self.tile_model_keys.iter().position(|k| *k == key) {
                self.map_tiles.set_row_data(idx, item);
            } else {
                self.tile_model_keys.push(key);
                self.map_tiles.push(item);
            }
        } else if let Some(idx) = self.fallback_model_keys.iter().position(|k| *k == key) {
            self.fallback_tiles.set_row_data(idx, item);
        } else {
            self.fallback_model_keys.push(key);
            self.fallback_tiles.push(item);
        }
    }

    fn invalidate_tile(&mut self, key: &TileKey) {
        if self.tiles.invalidate(key) {
            self.remove_tile_from_models(key);
        }
    }

    /// Invalida o tile em todos os níveis de escala que cobrem o tile base
    /// informado (usado quando chegam deltas de blocos).
    fn invalidate_block_tile(&mut self, dimension: Dimension, base_pos: TilePos) {
        for level in 0..=MAX_TILE_LEVEL {
            let factor = tile_base_factor(level);
            let pos = TilePos::new(base_pos.x.div_euclid(factor), base_pos.z.div_euclid(factor));
            let key = TileKey::with_level(self.seed, dimension, pos, level);
            self.invalidate_tile(&key);
            if self.job_revisions.contains_key(&key) {
                *self.tile_revisions.entry(key).or_default() += 1;
            }
        }
    }

    fn clear_tiles(&mut self) {
        // Cancela pedidos em voo da seed/dimensão anterior: o pool os descarta
        // sem gerar tiles que seriam jogados fora.
        self.worker.bump_epoch();
        let _ = self.tiles.clear();
        self.tile_model_keys.clear();
        self.map_tiles.clear();
        self.fallback_model_keys.clear();
        self.fallback_tiles.clear();
    }

    fn update_cache_capacity(&mut self) {
        let base = cache_capacity_for_viewport(self.viewport_w, self.viewport_h);
        let capacity = if self.fallback_model_keys.is_empty() {
            base
        } else {
            transition_cache_capacity(base)
        };
        let evicted = self.tiles.set_capacity(capacity);
        for key in evicted {
            self.remove_tile_from_models(&key);
        }
    }

    /// Troca o nível de escala ativo: tiles do nível novo já em cache viram
    /// ativos; tiles de qualquer outro nível em cache viram reserva, desenhados
    /// do mais grosso (fundo) para o mais fino (topo) por baixo do nível ativo
    /// até o novo nível cobrir todos os visíveis. Isso evita tela preta quando
    /// o zoom atravessa vários níveis de uma vez (ex.: 0 -> 1 -> 2 -> 3).
    fn switch_tile_level(&mut self, new_level: u8) {
        if new_level == self.tile_level {
            return;
        }
        self.tile_level = new_level;
        self.queue.clear_pending();
        // Pedidos do nível anterior que já estavam em voo são cancelados no
        // pool, liberando os trabalhadores para gerar o nível novo.
        self.worker.bump_epoch();

        let keys = self.tiles.keys();
        self.tile_model_keys.clear();
        self.map_tiles.clear();
        self.fallback_model_keys.clear();
        self.fallback_tiles.clear();

        let mut fallback_keys: Vec<TileKey> = keys
            .iter()
            .copied()
            .filter(|key| key.level != new_level)
            .collect();
        // Nível maior é mais grosso: fica embaixo; o mais fino por cima.
        fallback_keys.sort_by(|a, b| b.level.cmp(&a.level));

        for key in keys {
            let Some(image) = self.tiles.peek(&key).cloned() else {
                continue;
            };
            if key.level == new_level {
                self.tile_model_keys.push(key);
                self.map_tiles.push(map_tile_item(&key, image));
            }
        }
        for key in fallback_keys {
            let Some(image) = self.tiles.peek(&key).cloned() else {
                continue;
            };
            self.fallback_model_keys.push(key);
            self.fallback_tiles.push(map_tile_item(&key, image));
        }
        self.update_cache_capacity();
    }

    /// Descarta a reserva dos níveis anteriores quando o nível ativo já cobre
    /// todos os tiles visíveis, liberando a capacidade extra do cache.
    fn drop_fallback_tiles(&mut self) {
        if self.fallback_model_keys.is_empty() {
            return;
        }
        let keys: Vec<TileKey> = self.fallback_model_keys.drain(..).collect();
        for key in keys {
            self.tiles.invalidate(&key);
        }
        self.fallback_tiles.clear();
        self.update_cache_capacity();
    }

    /// Percorre os tiles visíveis + anel de prefetch: promove os já carregados na
    /// LRU e enfileira apenas os ausentes. Visíveis têm prioridade; anel só
    /// entra na fila quando não falta nenhum visível.
    fn update_visible_tiles(&mut self) {
        let desired = tile_level_for_zoom(self.tile_level, self.camera.pixels_per_block);
        if desired != self.tile_level {
            self.switch_tile_level(desired);
        }

        let visible = if self.show_terrain {
            visible_tiles_at_level(
                &self.camera,
                f64::from(self.viewport_w),
                f64::from(self.viewport_h),
                self.tile_level,
            )
        } else {
            Vec::new()
        };

        // 1) Promove visíveis e enfileira ausentes (prioridade)
        let mut missing_visible = 0usize;
        for pos in &visible {
            let key = TileKey::with_level(self.seed, self.dimension, *pos, self.tile_level);
            if self.tiles.contains(&key) {
                self.tiles.touch(&key);
            } else {
                missing_visible += 1;
                self.queue.enqueue(key);
            }
        }

        // 2) Sem visíveis faltando: descarta o fallback e enfileira o anel
        if missing_visible == 0 {
            self.drop_fallback_tiles();
            let ring = bm_map::prefetch_ring(&visible, PREFETCH_RING_TILES);
            for pos in ring {
                let key = TileKey::with_level(self.seed, self.dimension, pos, self.tile_level);
                if !self.tiles.contains(&key) {
                    self.queue.enqueue(key);
                }
            }
        }

        self.perf.record_visible_check(missing_visible);
        self.dispatch_pending();
    }

    fn poll_worker(&mut self, window: &MainWindow) {
        self.tick_perf(window);
        let updates = self.sync_worker.drain_updates();
        let mut sync_changed = false;
        for update in updates {
            self.apply_sync_update(update);
            sync_changed = true;
        }
        let completed = self.worker.drain_ready();
        if completed.is_empty() && !sync_changed {
            return;
        }
        for item in completed {
            self.in_flight = self.in_flight.saturating_sub(1);
            self.queue.mark_done(&item.key);
            let submitted_revision = self.job_revisions.remove(&item.key).unwrap_or(0);
            let Some(buffer) = item.buffer else {
                // Pedido cancelado por troca de nível, seed ou dimensão.
                continue;
            };
            if item.key.level != self.tile_level {
                // Resultado de um nível que saiu da tela durante a troca; a
                // revisão é mantida para invalidar um retorno rápido ao nível.
                continue;
            }
            let current_revision = *self.tile_revisions.get(&item.key).unwrap_or(&0);
            let current_world = item.key.seed == self.seed && item.key.dimension == self.dimension;
            if submitted_revision == current_revision && current_world {
                let image = tile_image(&buffer);
                self.insert_tile(item.key, image);
                self.tile_revisions.remove(&item.key);
            } else if current_world {
                self.queue.enqueue(item.key);
            }
        }
        self.sync_ui(window);
    }

    fn apply_sync_update(&mut self, update: SyncUpdate) {
        let world_changed = update.seed.is_some() && self.sync.seed != update.seed;
        if let Some(seed) = update.seed {
            self.seed = seed;
            let settings_changed = self.settings.seed != Some(seed);
            self.settings.seed = Some(seed);
            if world_changed {
                self.clear_tiles();
                self.queue.clear_pending();
            }
            if settings_changed {
                let settings = self.settings.clone();
                let _ = self.settings_store.save(&settings);
            }
        }
        if !self.sync_world_initialized && update.seed.is_some() {
            let new_dimension = update.default_dimension;
            if new_dimension != self.dimension {
                self.dimension = new_dimension;
                self.clear_tiles();
                self.queue.clear_pending();
            }
            self.sync_world_initialized = true;
        }
        for (dimension, pos) in &update.dirty_tiles {
            self.invalidate_block_tile(*dimension, *pos);
        }
        self.sync.connection = update.connection;
        self.sync.server_name = update.server_name;
        self.sync.seed = update.seed;
        self.sync.default_dimension = update.default_dimension;
        self.sync.players = update.players;
        self.sync.deltas = update.deltas;
        self.sync.dirty_tiles = update.dirty_tiles;
    }

    fn sync_waypoints(&self, window: &MainWindow) {
        let items: Vec<WaypointItem> = self
            .settings
            .waypoints
            .iter()
            .map(|wp| WaypointItem {
                id: wp.id.clone().into(),
                name: wp.name.clone().into(),
                dimension: wp.dimension.label().into(),
                coords: format!("X: {}  Z: {}", wp.pos.x, wp.pos.z).into(),
            })
            .collect();
        window.set_waypoints(ModelRc::new(VecModel::from(items)));
    }

    /// Reconstrói os marcadores Slint apenas quando jogadores, waypoints ou a
    /// dimensão ativa mudam; pan/zoom reposicionam os mesmos elementos.
    fn sync_overlay_markers(&mut self, window: &MainWindow) {
        let key = OverlayKey {
            dimension: self.dimension,
            players: self.sync.players.clone(),
            waypoints: self.settings.waypoints.clone(),
        };
        if self.overlay_inputs.as_ref() == Some(&key) {
            return;
        }
        let player_color = marker_color(PLAYER_RGBA);
        let players: Vec<PlayerMarker> = key
            .players
            .iter()
            .filter(|player| player.dimension == key.dimension)
            .map(|player| {
                let (tx, ox) = split_world_coord(player.x);
                let (tz, oz) = split_world_coord(player.z);
                PlayerMarker {
                    tx,
                    tz,
                    ox,
                    oz,
                    color: player_color,
                }
            })
            .collect();
        let waypoints: Vec<WaypointMarker> = key
            .waypoints
            .iter()
            .filter(|waypoint| waypoint.dimension == key.dimension)
            .map(|waypoint| {
                let (tx, ox) = split_world_coord(f64::from(waypoint.pos.x) + 0.5);
                let (tz, oz) = split_world_coord(f64::from(waypoint.pos.z) + 0.5);
                WaypointMarker {
                    tx,
                    tz,
                    ox,
                    oz,
                    color: marker_color(waypoint.color_rgba),
                }
            })
            .collect();
        window.set_player_markers(ModelRc::new(VecModel::from(players)));
        window.set_waypoint_markers(ModelRc::new(VecModel::from(waypoints)));
        self.overlay_inputs = Some(key);
    }

    /// Publica a câmera para o Slint; a projeção dos tiles e marcadores é feita
    /// pelas bindings da UI sem recomposição de pixels.
    fn sync_camera_props(&self, window: &MainWindow) {
        let (camera_tx, camera_frac_x) = split_world_coord(self.camera.center_x);
        let (camera_tz, camera_frac_z) = split_world_coord(self.camera.center_z);
        window.set_camera_tx(camera_tx);
        window.set_camera_frac_x(camera_frac_x);
        window.set_camera_tz(camera_tz);
        window.set_camera_frac_z(camera_frac_z);
        window.set_zoom_ppb(self.camera.pixels_per_block as f32);
        window.set_coords_text(
            format!(
                "X: {:.0}  Z: {:.0}",
                self.camera.center_x, self.camera.center_z
            )
            .into(),
        );
        window.set_zoom_text(format!("{:.2}x", self.camera.pixels_per_block).into());
    }

    /// Caminho de arraste/zoom/pinça: sem `compose_viewport`, sem
    /// `compose_overlay`, sem recriar imagens de tile.
    fn sync_camera_interactive(&mut self, window: &MainWindow) {
        #[cfg(feature = "perf-probe")]
        let sync_started = std::time::Instant::now();
        self.sync_camera_props(window);
        self.update_visible_tiles();
        #[cfg(feature = "perf-probe")]
        self.perf.record_sync_ui(sync_started.elapsed());
    }

    fn sync_ui(&mut self, window: &MainWindow) {
        #[cfg(feature = "perf-probe")]
        let sync_started = std::time::Instant::now();
        self.sync_camera_props(window);
        window.set_show_terrain(self.show_terrain);
        self.sync_overlay_markers(window);
        self.update_visible_tiles();
        if self.dimension_ui_cache != Some(self.dimension) {
            window.set_active_dimension(match self.dimension {
                Dimension::Overworld => 0,
                Dimension::Nether => 1,
                Dimension::TheEnd => 2,
            });
            self.dimension_ui_cache = Some(self.dimension);
        }
        if self.seed_ui_cache != Some(self.seed) {
            window.set_seed_input(self.seed.to_string().into());
            self.seed_ui_cache = Some(self.seed);
        }
        let connection = match &self.sync.connection {
            ConnectionState::Disconnected => "Desconectado • seed local".to_string(),
            ConnectionState::Connecting => "Conectando ao servidor…".to_string(),
            ConnectionState::Connected => format!(
                "Conectado{}",
                self.sync
                    .server_name
                    .as_deref()
                    .map_or_else(String::new, |name| format!(" • {name}"))
            ),
            ConnectionState::Error(message) => format!("Falha de conexão: {message}"),
        };
        let status = if self.in_flight > 0 || self.queue.pending_len() > 0 {
            format!(
                "{connection} • renderizando {} tile(s)",
                self.in_flight + self.queue.pending_len()
            )
        } else {
            connection
        };
        if self.status_ui_cache.as_deref() != Some(status.as_str()) {
            window.set_status_text(status.clone().into());
            self.status_ui_cache = Some(status);
        }

        if self.players_ui_cache != self.sync.players {
            let players: Vec<PlayerItem> = self
                .sync
                .players
                .iter()
                .map(|player| PlayerItem {
                    id: player.id.clone().into(),
                    name: player.name.clone().into(),
                    dimension: player.dimension.label().into(),
                    coords: format!("X: {:.1}  Y: {:.1}  Z: {:.1}", player.x, player.y, player.z)
                        .into(),
                })
                .collect();
            window.set_players(ModelRc::new(VecModel::from(players)));
            self.players_ui_cache.clone_from(&self.sync.players);
        }
        #[cfg(feature = "perf-probe")]
        self.perf.record_sync_ui(sync_started.elapsed());
    }
}

impl Default for AppController {
    fn default() -> Self {
        Self::new()
    }
}

/// Constrói a janela Slint e conecta callbacks de mapa, seed, camadas e waypoints.
pub fn build_ui() -> Result<MainWindow, slint::PlatformError> {
    let window = MainWindow::new()?;
    let controller = Rc::new(RefCell::new(AppController::new()));

    #[cfg(feature = "perf-probe")]
    {
        let frame_probe = controller.borrow().perf.frame_probe();
        let _ = window
            .window()
            .set_rendering_notifier(move |state, _api| frame_probe.on_rendering_state(state));
    }

    {
        let mut state = controller.borrow_mut();
        window.set_map_tiles(ModelRc::from(state.map_tiles.clone()));
        window.set_fallback_tiles(ModelRc::from(state.fallback_tiles.clone()));
        window.set_player_markers(ModelRc::new(VecModel::from(Vec::<PlayerMarker>::new())));
        window.set_waypoint_markers(ModelRc::new(VecModel::from(Vec::<WaypointMarker>::new())));
        window.set_endpoint_input(state.settings.endpoint_url.clone().into());
        window.set_token_input(state.settings.token.clone().into());
        window.set_connection_mode(match state.settings.mode {
            ConnectionMode::Relay => 0,
            ConnectionMode::DirectLan => 1,
        });
        if !state.settings.endpoint_url.trim().is_empty() && !state.settings.token.trim().is_empty()
        {
            state.sync_worker.configure(
                state.settings.mode,
                state.settings.endpoint_url.clone(),
                state.settings.token.clone(),
            );
        }
        state.sync_waypoints(&window);
        state.sync_ui(&window);
    }

    let timer = Timer::default();
    {
        let ctrl = controller.clone();
        let handle = window.as_weak();
        timer.start(TimerMode::Repeated, Duration::from_millis(24), move || {
            if let Some(win) = handle.upgrade() {
                ctrl.borrow_mut().poll_worker(&win);
            }
        });
    }
    // Mantém o timer vivo enquanto a aplicação rodar.
    std::mem::forget(timer);

    {
        let ctrl = controller.clone();
        let handle = window.as_weak();
        window.on_select_dimension(move |idx| {
            let dim = match idx {
                1 => Dimension::Nether,
                2 => Dimension::TheEnd,
                _ => Dimension::Overworld,
            };
            let mut state = ctrl.borrow_mut();
            if state.dimension != dim {
                state.dimension = dim;
                state.pinch_anchor = None;
                state.queue.clear_pending();
                state.clear_tiles();
            }
            if let Some(win) = handle.upgrade() {
                state.sync_ui(&win);
            }
        });
    }

    {
        let ctrl = controller.clone();
        let handle = window.as_weak();
        window.on_pan_by(move |dx, dy| {
            let mut state = ctrl.borrow_mut();
            state.perf.record_pan_event();
            state.camera.pan_by_pixels(f64::from(dx), f64::from(dy));
            if let Some(win) = handle.upgrade() {
                state.sync_camera_interactive(&win);
            }
        });
    }

    {
        let ctrl = controller.clone();
        let handle = window.as_weak();
        window.on_zoom_by(move |factor| {
            let mut state = ctrl.borrow_mut();
            state.perf.record_zoom_event();
            let next = state.camera.pixels_per_block * f64::from(factor);
            state.camera.set_zoom(next);
            if let Some(win) = handle.upgrade() {
                state.sync_camera_interactive(&win);
            }
        });
    }

    {
        let ctrl = controller.clone();
        let handle = window.as_weak();
        window.on_recenter(move || {
            let mut state = ctrl.borrow_mut();
            state.camera = Camera::default();
            state.pinch_anchor = None;
            if let Some(win) = handle.upgrade() {
                state.sync_camera_interactive(&win);
            }
        });
    }

    {
        let ctrl = controller.clone();
        let handle = window.as_weak();
        window.on_apply_seed(move |raw| {
            if let Ok(seed) = raw.as_str().parse::<Seed>() {
                let mut guard = ctrl.borrow_mut();
                let state = &mut *guard;
                state.seed = seed;
                state.settings.seed = Some(seed);
                let _ = state.settings_store.save(&state.settings);
                state.clear_tiles();
                state.queue.clear_pending();
                state.pinch_anchor = None;
                if let Some(win) = handle.upgrade() {
                    state.sync_ui(&win);
                }
            }
        });
    }

    {
        let ctrl = controller.clone();
        let handle = window.as_weak();
        window.on_apply_connection(move |mode, endpoint, token| {
            let mut state = ctrl.borrow_mut();
            state.settings.mode = if mode == 1 {
                ConnectionMode::DirectLan
            } else {
                ConnectionMode::Relay
            };
            state.settings.endpoint_url = endpoint.to_string();
            state.settings.token = token.to_string();
            let settings = state.settings.clone();
            let _ = state.settings_store.save(&settings);
            if token.trim().is_empty() {
                state.sync_worker.disconnect();
                state.sync.connection = ConnectionState::Disconnected;
            } else if bm_protocol::AuthToken::parse(token.to_string()).is_err() {
                state.sync_worker.disconnect();
                state.sync.connection = ConnectionState::Error(
                    "Token inválido: use ao menos 16 caracteres".to_string(),
                );
            } else if endpoint.trim().is_empty() {
                state.sync_worker.disconnect();
                state.sync.connection =
                    ConnectionState::Error("Informe o endpoint WebSocket".to_string());
            } else {
                state.sync.connection = ConnectionState::Connecting;
                state.sync_worker.configure(
                    state.settings.mode,
                    endpoint.to_string(),
                    token.to_string(),
                );
            }
            if let Some(win) = handle.upgrade() {
                state.sync_ui(&win);
            }
        });
    }

    {
        let ctrl = controller.clone();
        let handle = window.as_weak();
        window.on_toggle_terrain(move |enabled| {
            let mut state = ctrl.borrow_mut();
            state.show_terrain = enabled;
            if let Some(win) = handle.upgrade() {
                state.sync_ui(&win);
            }
        });
    }

    {
        let ctrl = controller.clone();
        let handle = window.as_weak();
        window.on_add_waypoint(move |name, raw_x, raw_z| {
            let clean_name = name.trim();
            if clean_name.is_empty() {
                return;
            }
            let (Ok(x), Ok(z)) = (raw_x.trim().parse::<i32>(), raw_z.trim().parse::<i32>()) else {
                return;
            };
            let mut guard = ctrl.borrow_mut();
            let state = &mut *guard;
            let id = format!("wp_{}", state.next_waypoint_id);
            state.next_waypoint_id += 1;
            let dim = state.dimension;
            state.settings.waypoints.push(Waypoint {
                id,
                name: clean_name.to_string(),
                dimension: dim,
                pos: BlockPos::new(x, 64, z),
                color_rgba: 0x3BA5_5DFF,
            });
            let _ = state.settings_store.save(&state.settings);
            if let Some(win) = handle.upgrade() {
                state.sync_waypoints(&win);
                state.sync_ui(&win);
            }
        });
    }

    {
        let ctrl = controller.clone();
        let handle = window.as_weak();
        window.on_remove_waypoint(move |id| {
            let mut guard = ctrl.borrow_mut();
            let state = &mut *guard;
            state.settings.waypoints.retain(|wp| wp.id != id.as_str());
            let _ = state.settings_store.save(&state.settings);
            if let Some(win) = handle.upgrade() {
                state.sync_waypoints(&win);
                state.sync_ui(&win);
            }
        });
    }

    {
        let ctrl = controller.clone();
        let handle = window.as_weak();
        window.on_focus_waypoint(move |id| {
            let mut state = ctrl.borrow_mut();
            let Some(wp) = state
                .settings
                .waypoints
                .iter()
                .find(|wp| wp.id == id.as_str())
                .cloned()
            else {
                return;
            };
            if state.dimension != wp.dimension {
                state.dimension = wp.dimension;
                state.clear_tiles();
                state.queue.clear_pending();
            }
            state.camera.center_x = f64::from(wp.pos.x);
            state.camera.center_z = f64::from(wp.pos.z);
            state.pinch_anchor = None;
            if let Some(win) = handle.upgrade() {
                win.set_active_tab(0);
                state.sync_ui(&win);
            }
        });
    }

    {
        let ctrl = controller.clone();
        let handle = window.as_weak();
        window.on_viewport_resized(move |width, height| {
            let (Some(width), Some(height)) = (viewport_dim(width), viewport_dim(height)) else {
                return;
            };
            let mut guard = ctrl.borrow_mut();
            let state = &mut *guard;
            if state.viewport_w == width && state.viewport_h == height {
                return;
            }
            state.viewport_w = width;
            state.viewport_h = height;
            state.pinch_anchor = None;
            state.update_cache_capacity();
            if let Some(win) = handle.upgrade() {
                state.sync_ui(&win);
            }
        });
    }

    {
        let ctrl = controller.clone();
        window.on_pinch_start(move |x, y| {
            let mut guard = ctrl.borrow_mut();
            let state = &mut *guard;
            state.pinch_anchor = Some(state.camera.begin_pinch(
                f64::from(x),
                f64::from(y),
                f64::from(state.viewport_w),
                f64::from(state.viewport_h),
            ));
        });
    }

    {
        let ctrl = controller.clone();
        let handle = window.as_weak();
        window.on_pinch_update(move |scale, x, y| {
            let mut guard = ctrl.borrow_mut();
            let state = &mut *guard;
            let Some(anchor) = state.pinch_anchor else {
                return;
            };
            state.perf.record_pinch_event();
            state.camera.apply_pinch(
                &anchor,
                f64::from(scale),
                f64::from(x),
                f64::from(y),
                f64::from(state.viewport_w),
                f64::from(state.viewport_h),
            );
            if let Some(win) = handle.upgrade() {
                state.sync_camera_interactive(&win);
            }
        });
    }

    {
        let ctrl = controller.clone();
        window.on_pinch_end(move || {
            ctrl.borrow_mut().pinch_anchor = None;
        });
    }

    Ok(window)
}

/// Ponto de entrada desktop (requer feature `desktop`).
#[cfg(feature = "desktop")]
pub fn run_desktop() -> Result<(), slint::PlatformError> {
    build_ui()?.run()
}

/// Ponto de entrada Android via `android-activity` 0.6 (requer feature `android`).
#[cfg(all(target_os = "android", feature = "android"))]
#[no_mangle]
fn android_main(app: slint::android::AndroidApp) {
    slint::android::init(app).expect("falha ao inicializar backend Android do Slint");
    build_ui()
        .expect("falha ao criar MainWindow")
        .run()
        .expect("erro durante o loop da UI");
}
