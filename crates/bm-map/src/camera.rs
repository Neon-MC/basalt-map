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

/// Ponto do mundo fixado sob os dedos no início de um gesto de pinça.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PinchAnchor {
    /// Coordenada X do mundo sob o ponto médio dos dedos ao iniciar o gesto.
    pub world_x: f64,
    /// Coordenada Z do mundo sob o ponto médio dos dedos ao iniciar o gesto.
    pub world_z: f64,
    /// Zoom em pixels por bloco no início do gesto.
    pub zoom: f64,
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
    /// Zoom mínimo permitido (visão afastada).
    ///
    /// Mantém a quantidade de tiles visíveis dentro do cache de 128 tiles em
    /// telas de celular/tablet; abaixo disso o app gerava e descartava tiles sem parar.
    pub const MIN_ZOOM: f64 = 0.5;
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

    /// Fixa o ponto do mundo sob a posição de tela `(sx, sy)` para um gesto de pinça.
    ///
    /// O ponto retornado deve ser reaplicado com [`Camera::apply_pinch`] a cada
    /// atualização do gesto, usando a escala acumulada desde o início.
    pub fn begin_pinch(&self, sx: f64, sy: f64, view_w: f64, view_h: f64) -> PinchAnchor {
        let (world_x, world_z) = self.screen_to_world(sx, sy, view_w, view_h);
        PinchAnchor {
            world_x,
            world_z,
            zoom: self.pixels_per_block,
        }
    }

    /// Aplica a escala acumulada `scale` de uma pinça mantendo o ponto fixado em
    /// [`PinchAnchor`] sob a posição de tela `(sx, sy)`.
    ///
    /// O novo zoom é `anchor.zoom * scale`, limitado a [`Camera::MIN_ZOOM`] e
    /// [`Camera::MAX_ZOOM`], e o centro da câmera é deslocado para que o ponto
    /// do mundo continue sob o ponto médio dos dedos mesmo quando ele se move.
    /// Escalas não finitas ou não positivas são ignoradas.
    pub fn apply_pinch(
        &mut self,
        anchor: &PinchAnchor,
        scale: f64,
        sx: f64,
        sy: f64,
        view_w: f64,
        view_h: f64,
    ) {
        if !scale.is_finite() || scale <= 0.0 || !anchor.zoom.is_finite() || anchor.zoom <= 0.0 {
            return;
        }
        let target = anchor.zoom * scale;
        if !target.is_finite() {
            return;
        }
        self.set_zoom(target);
        let zoom = self.pixels_per_block;
        self.center_x = anchor.world_x - (sx - view_w * 0.5) / zoom;
        self.center_z = anchor.world_z - (sy - view_h * 0.5) / zoom;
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

    #[test]
    fn pinch_keeps_world_point_under_fingers() {
        let mut cam = Camera {
            center_x: 120.0,
            center_z: -40.0,
            pixels_per_block: 2.0,
        };
        let (view_w, view_h) = (400.0, 600.0);
        let anchor = cam.begin_pinch(90.0, 470.0, view_w, view_h);

        cam.apply_pinch(&anchor, 2.0, 90.0, 470.0, view_w, view_h);
        assert!((cam.pixels_per_block - 4.0).abs() < 1e-9);
        let (wx, wz) = cam.screen_to_world(90.0, 470.0, view_w, view_h);
        assert!((wx - anchor.world_x).abs() < 1e-9);
        assert!((wz - anchor.world_z).abs() < 1e-9);

        // O ponto médio também pode se deslocar durante o gesto.
        cam.apply_pinch(&anchor, 1.5, 260.0, 180.0, view_w, view_h);
        assert!((cam.pixels_per_block - 3.0).abs() < 1e-9);
        let (wx, wz) = cam.screen_to_world(260.0, 180.0, view_w, view_h);
        assert!((wx - anchor.world_x).abs() < 1e-9);
        assert!((wz - anchor.world_z).abs() < 1e-9);
    }

    #[test]
    fn pinch_respects_zoom_limits_and_keeps_anchor() {
        let (view_w, view_h) = (300.0, 200.0);
        let mut cam = Camera {
            center_x: 10.0,
            center_z: 20.0,
            pixels_per_block: 10.0,
        };
        let anchor = cam.begin_pinch(40.0, 50.0, view_w, view_h);

        cam.apply_pinch(&anchor, 10.0, 40.0, 50.0, view_w, view_h);
        assert_eq!(cam.pixels_per_block, Camera::MAX_ZOOM);
        let (wx, wz) = cam.screen_to_world(40.0, 50.0, view_w, view_h);
        assert!((wx - anchor.world_x).abs() < 1e-9);
        assert!((wz - anchor.world_z).abs() < 1e-9);

        cam.pixels_per_block = 0.5;
        let anchor = cam.begin_pinch(250.0, 150.0, view_w, view_h);
        cam.apply_pinch(&anchor, 0.001, 250.0, 150.0, view_w, view_h);
        assert_eq!(cam.pixels_per_block, Camera::MIN_ZOOM);
        let (wx, wz) = cam.screen_to_world(250.0, 150.0, view_w, view_h);
        assert!((wx - anchor.world_x).abs() < 1e-9);
        assert!((wz - anchor.world_z).abs() < 1e-9);
    }

    #[test]
    fn pinch_ignores_invalid_scale() {
        let mut cam = Camera {
            center_x: 5.0,
            center_z: 6.0,
            pixels_per_block: 2.0,
        };
        let anchor = cam.begin_pinch(100.0, 100.0, 200.0, 200.0);
        for bad in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            cam.apply_pinch(&anchor, bad, 100.0, 100.0, 200.0, 200.0);
            assert_eq!(
                cam,
                Camera {
                    center_x: 5.0,
                    center_z: 6.0,
                    pixels_per_block: 2.0
                }
            );
        }
    }
}
