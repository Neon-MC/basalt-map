//! Casca da aplicação `basalt-map` integrando Slint aos crates de domínio.
//!
//! No Android, o ponto de entrada é `android_main` (com feature `android`).
//! No desktop, o binário `src/main.rs` chama [`run_desktop`] (com feature `desktop`).

#![allow(missing_docs)]

mod worker;

use bm_core::{BlockPos, Dimension, PlayerState, Seed, Waypoint, TILE_BLOCKS};
use bm_map::{
    compose_overlay, compose_viewport, Camera, PinchAnchor, TileCache, TileKey, TileRequestQueue,
};
use bm_storage::{AppSettings, FileSettingsStore, FileTileDiskCache, SettingsStore};
use bm_sync::SyncState;
use slint::{
    ComponentHandle, Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, Timer, TimerMode, VecModel,
};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;
use worker::{TileJob, TileWorker};

slint::include_modules!();

const DEFAULT_VIEWPORT_W: u32 = 384;
const DEFAULT_VIEWPORT_H: u32 = 512;
const MAX_VIEWPORT_DIM: u32 = 2048;
const MAX_IN_FLIGHT_JOBS: usize = 4;

fn viewport_dim(value: f32) -> Option<u32> {
    (value.is_finite() && value >= 1.0).then(|| (value.round() as u32).clamp(1, MAX_VIEWPORT_DIM))
}

/// Entradas que determinam a camada de overlay; enquanto não mudarem, a imagem
/// já composta é reaproveitada.
#[derive(Clone, Debug, PartialEq)]
struct OverlayInputs {
    camera: Camera,
    dimension: Dimension,
    width: u32,
    height: u32,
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
    cache: TileCache,
    queue: TileRequestQueue,
    in_flight: usize,
    worker: TileWorker,
    sync: SyncState,
    settings_store: FileSettingsStore,
    settings: AppSettings,
    next_waypoint_id: u64,
    viewport_w: u32,
    viewport_h: u32,
    pinch_anchor: Option<PinchAnchor>,
    overlay_image: Image,
    overlay_inputs: Option<OverlayInputs>,
}

impl AppController {
    /// Inicializa o estado, carrega preferências locais e inicia a worker thread de tiles.
    pub fn new() -> Self {
        let data_dir = default_data_dir();
        let settings_store = FileSettingsStore::new(data_dir.join("settings.json"));
        let settings = settings_store.load().unwrap_or_default();
        let seed = settings.seed.unwrap_or(Seed(0));
        let disk_cache = FileTileDiskCache::new(data_dir.join("tile_cache"));
        let next_waypoint_id = settings
            .waypoints
            .iter()
            .filter_map(|wp| wp.id.strip_prefix("wp_")?.parse::<u64>().ok())
            .max()
            .unwrap_or(0)
            + 1;

        Self {
            camera: Camera::default(),
            dimension: Dimension::Overworld,
            seed,
            show_terrain: true,
            cache: TileCache::new(128),
            queue: TileRequestQueue::default(),
            in_flight: 0,
            worker: TileWorker::spawn(disk_cache),
            sync: SyncState::default(),
            settings_store,
            settings,
            next_waypoint_id,
            viewport_w: DEFAULT_VIEWPORT_W,
            viewport_h: DEFAULT_VIEWPORT_H,
            pinch_anchor: None,
            overlay_image: Image::default(),
            overlay_inputs: None,
        }
    }

    fn dispatch_pending(&mut self) {
        let center_tx = self.camera.center_x / f64::from(TILE_BLOCKS);
        let center_tz = self.camera.center_z / f64::from(TILE_BLOCKS);

        while self.in_flight < MAX_IN_FLIGHT_JOBS {
            let Some(key) = self.queue.pop_nearest(center_tx, center_tz) else {
                break;
            };
            let deltas = self.sync.deltas.for_tile(key.dimension, key.pos);
            if self.worker.submit(TileJob { key, deltas }) {
                self.in_flight += 1;
            } else {
                self.queue.mark_done(&key);
                break;
            }
        }
    }

    fn poll_worker(&mut self, window: &MainWindow) {
        let completed = self.worker.drain_ready();
        if completed.is_empty() {
            return;
        }
        for item in completed {
            self.in_flight = self.in_flight.saturating_sub(1);
            self.queue.mark_done(&item.key);
            self.cache.insert(item.key, item.buffer);
        }
        self.dispatch_pending();
        self.sync_ui(window);
    }

    fn render_viewport(&mut self) -> Image {
        let frame = compose_viewport(
            &self.camera,
            self.seed,
            self.dimension,
            &mut self.cache,
            self.viewport_w,
            self.viewport_h,
            self.show_terrain,
        );

        for pos in frame.missing_tiles {
            self.queue
                .enqueue(TileKey::new(self.seed, self.dimension, pos));
        }
        self.dispatch_pending();

        let pixel_buffer = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
            &frame.pixels,
            frame.width,
            frame.height,
        );
        Image::from_rgba8(pixel_buffer)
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

    fn sync_overlay(&mut self) {
        let inputs = OverlayInputs {
            camera: self.camera,
            dimension: self.dimension,
            width: self.viewport_w,
            height: self.viewport_h,
            players: self.sync.players.clone(),
            waypoints: self.settings.waypoints.clone(),
        };
        if self.overlay_inputs.as_ref() == Some(&inputs) {
            return;
        }
        let frame = compose_overlay(
            &inputs.camera,
            inputs.dimension,
            &inputs.players,
            &inputs.waypoints,
            inputs.width,
            inputs.height,
        );
        let pixel_buffer = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
            &frame.pixels,
            frame.width,
            frame.height,
        );
        self.overlay_image = Image::from_rgba8(pixel_buffer);
        self.overlay_inputs = Some(inputs);
    }

    /// Recompõe a camada de overlay somente se as entradas mudaram.
    fn refresh_overlay(&mut self, window: &MainWindow) {
        self.sync_overlay();
        window.set_overlay_image(self.overlay_image.clone());
    }

    fn sync_ui(&mut self, window: &MainWindow) {
        window.set_map_image(self.render_viewport());
        self.refresh_overlay(window);
        window.set_coords_text(
            format!(
                "X: {:.0}  Z: {:.0}",
                self.camera.center_x, self.camera.center_z
            )
            .into(),
        );
        window.set_zoom_text(format!("{:.2}x", self.camera.pixels_per_block).into());
        window.set_active_dimension(match self.dimension {
            Dimension::Overworld => 0,
            Dimension::Nether => 1,
            Dimension::TheEnd => 2,
        });
        window.set_seed_input(self.seed.to_string().into());
        window.set_status_text(
            if self.in_flight > 0 || self.queue.pending_len() > 0 {
                format!(
                    "Renderizando {} tile(s)...",
                    self.in_flight + self.queue.pending_len()
                )
            } else {
                "Offline (seed local)".to_string()
            }
            .into(),
        );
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

    {
        let mut state = controller.borrow_mut();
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
            state.camera.pan_by_pixels(f64::from(dx), f64::from(dy));
            if let Some(win) = handle.upgrade() {
                state.sync_ui(&win);
            }
        });
    }

    {
        let ctrl = controller.clone();
        let handle = window.as_weak();
        window.on_zoom_by(move |factor| {
            let mut state = ctrl.borrow_mut();
            let next = state.camera.pixels_per_block * f64::from(factor);
            state.camera.set_zoom(next);
            if let Some(win) = handle.upgrade() {
                state.sync_ui(&win);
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
                state.sync_ui(&win);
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
                state.cache.clear();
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
                state.refresh_overlay(&win);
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
                state.refresh_overlay(&win);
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
            state.dimension = wp.dimension;
            state.camera.center_x = f64::from(wp.pos.x);
            state.camera.center_z = f64::from(wp.pos.z);
            state.queue.clear_pending();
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
            state.camera.apply_pinch(
                &anchor,
                f64::from(scale),
                f64::from(x),
                f64::from(y),
                f64::from(state.viewport_w),
                f64::from(state.viewport_h),
            );
            if let Some(win) = handle.upgrade() {
                state.sync_ui(&win);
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
