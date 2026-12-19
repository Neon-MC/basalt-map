//! Câmera 2D do mapa com conversões entre coordenadas de tela e mundo.

/// Estado da câmera do mapa no espaço contínuo de blocos.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    /// Centro X da câmera em blocos.
    pub center_x: f64,
    /// Centro Z da câmera em blocos.
    pub center_z: f64,
    /// Escala em pixels de tela por bloco (`zoom`).
    pub pixels_per_block: f64,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            center_x: 0.0,
            center_z: 0.0,
            pixels_per_block: 1.0,
        }
    }
}

impl Camera {
    /// Zoom mínimo permitido (visão bem afastada).
    pub const MIN_ZOOM: f64 = 0.0625;
    /// Zoom máximo permitido (visão próxima de blocos individuais).
    pub const MAX_ZOOM: f64 = 16.0;

    /// Desloca a câmera com base no arraste em pixels de tela.
    pub fn pan_by_pixels(&mut self, dx_px: f64, dy_px: f64) {
        self.center_x -= dx_px / self.pixels_per_block;
        self.center_z -= dy_px / self.pixels_per_block;
    }

    /// Ajusta o zoom mantendo o valor dentro de [`MIN_ZOOM`, `MAX_ZOOM`].
    pub fn set_zoom(&mut self, pixels_per_block: f64) {
        self.pixels_per_block = pixels_per_block.clamp(Self::MIN_ZOOM, Self::MAX_ZOOM);
    }

    /// Converte uma posição de tela `(sx, sy)` para coordenadas de mundo `(wx, wz)`.
    pub fn screen_to_world(&self, sx: f64, sy: f64, view_w: f64, view_h: f64) -> (f64, f64) {
        let wx = self.center_x + (sx - view_w * 0.5) / self.pixels_per_block;
        let wz = self.center_z + (sy - view_h * 0.5) / self.pixels_per_block;
        (wx, wz)
    }

    /// Converte uma posição de mundo `(wx, wz)` para coordenadas de tela `(sx, sy)`.
    pub fn world_to_screen(&self, wx: f64, wz: f64, view_w: f64, view_h: f64) -> (f64, f64) {
        let sx = (wx - self.center_x) * self.pixels_per_block + view_w * 0.5;
        let sy = (wz - self.center_z) * self.pixels_per_block + view_h * 0.5;
        (sx, sy)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screen_world_projection_round_trips() {
        let cam = Camera {
            center_x: 120.0,
            center_z: -40.0,
            pixels_per_block: 2.0,
        };
        let (sx, sy) = cam.world_to_screen(150.0, -25.0, 800.0, 600.0);
        let (wx, wz) = cam.screen_to_world(sx, sy, 800.0, 600.0);
        assert!((wx - 150.0).abs() < 1e-9);
        assert!((wz - (-25.0)).abs() < 1e-9);
    }

    #[test]
    fn zoom_is_clamped_to_supported_bounds() {
        let mut cam = Camera::default();
        cam.set_zoom(0.0001);
        assert_eq!(cam.pixels_per_block, Camera::MIN_ZOOM);
        cam.set_zoom(999.0);
        assert_eq!(cam.pixels_per_block, Camera::MAX_ZOOM);
    }
}
