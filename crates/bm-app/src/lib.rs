//! Casca da aplicação `basalt-map` integrando Slint aos crates de domínio.
//!
//! No Android, o ponto de entrada é `android_main` (com feature `android`).
//! No desktop, o binário `src/main.rs` chama [`run_desktop`] (com feature `desktop`).

#![allow(missing_docs)]

use bm_core::{Dimension, Seed, TilePos};
use bm_map::{compose_tile, Camera, TileCache, TileKey, TILE_SIDE};
use bm_sync::SyncState;
use bm_worldgen::PlaceholderWorldGenerator;
use slint::{ComponentHandle, Image, Rgba8Pixel, SharedPixelBuffer};

slint::include_modules!();

/// Estado principal da aplicação coordenado pela thread de UI.
pub struct AppController {
    camera: Camera,
    dimension: Dimension,
    seed: Seed,
    cache: TileCache,
    sync: SyncState,
    generator: PlaceholderWorldGenerator,
}

impl AppController {
    /// Cria o estado inicial com um tile de demonstração da seed `0`.
    pub fn new() -> Self {
        Self {
            camera: Camera::default(),
            dimension: Dimension::Overworld,
            seed: Seed(0),
            cache: TileCache::new(64),
            sync: SyncState::default(),
            generator: PlaceholderWorldGenerator,
        }
    }

    /// Renderiza o tile central atual em um `slint::Image` RGBA.
    pub fn render_center_image(&mut self) -> Image {
        let tile_pos = TilePos::new(0, 0);
        let key = TileKey::new(self.seed, self.dimension, tile_pos);

        if self.cache.get(&key).is_none() {
            let deltas = self.sync.deltas.for_tile(self.dimension, tile_pos);
            let buffer = compose_tile(&self.generator, key, &deltas);
            self.cache.insert(key, buffer);
        }

        let tile = self.cache.get(&key).expect("tile acabou de ser inserido");
        let pixel_buffer = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
            tile.as_bytes(),
            TILE_SIDE as u32,
            TILE_SIDE as u32,
        );
        Image::from_rgba8(pixel_buffer)
    }

    fn sync_ui(&mut self, window: &MainWindow) {
        window.set_map_image(self.render_center_image());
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
    }
}

impl Default for AppController {
    fn default() -> Self {
        Self::new()
    }
}

/// Constrói a janela Slint e conecta callbacks básicos.
pub fn build_ui() -> Result<MainWindow, slint::PlatformError> {
    let window = MainWindow::new()?;
    let controller = std::rc::Rc::new(std::cell::RefCell::new(AppController::new()));

    controller.borrow_mut().sync_ui(&window);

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
            state.dimension = dim;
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
            if let Some(win) = handle.upgrade() {
                state.sync_ui(&win);
            }
        });
    }

    {
        let ctrl = controller;
        let handle = window.as_weak();
        window.on_apply_seed(move |raw| {
            if let Ok(seed) = raw.as_str().parse::<Seed>() {
                let mut state = ctrl.borrow_mut();
                state.seed = seed;
                state.cache.clear();
                if let Some(win) = handle.upgrade() {
                    state.sync_ui(&win);
                }
            }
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
