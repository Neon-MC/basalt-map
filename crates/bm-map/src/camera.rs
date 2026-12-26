//! Câmera 2D do mapa com conversões entre coordenadas de tela e mundo.

use crate::tile::{tile_span_blocks, MAX_TILE_LEVEL};

/// Tamanho em pixels de tela abaixo do qual o tile deve ficar mais grosso ao
/// afastar o zoom (início da histerese).
///
/// O valor é o mesmo usado por [`crate::recommended_cache_capacity`] como pior
/// caso (`tile_span(MAX_TILE_LEVEL) * Camera::MIN_ZOOM = 128 px`): assim o
/// nível ativo nunca deixa tiles menores que isso na tela e a capacidade base
/// do cache continua cobrindo visíveis + anel em qualquer nível.
pub const LEVEL_COARSEN_BELOW_PX: f64 = 128.0;

/// Tamanho em pixels de tela acima do qual o tile deve ficar mais fino ao
/// aproximar o zoom (fim da histerese). Ao refinar, o novo tile tem metade do
/// lado em pixels, ou seja, pelo menos `LEVEL_REFINE_ABOVE_PX / 2 = 144 px`,
/// ainda acima dos `128 px` usados por [`crate::recommended_cache_capacity`].
///
/// O limiar é maior que `2 × LEVEL_COARSEN_BELOW_PX` de propósito: isso cria
/// uma faixa morta de zoom em que o nível atual é mantido, evitando trocar de
/// nível a cada pequeno movimento perto do limite.
pub const LEVEL_REFINE_ABOVE_PX: f64 = 288.0;

/// Escolhe o nível de escala para o zoom atual, com histerese para não trocar
/// de nível a cada pequeno movimento perto do limite.
///
/// `current_level` é o nível já ativo; o resultado só fica mais grosso quando o
/// tile atual cai abaixo de [`LEVEL_COARSEN_BELOW_PX`] e só fica mais fino
/// quando o tile atual passa de [`LEVEL_REFINE_ABOVE_PX`].
pub fn tile_level_for_zoom(current_level: u8, pixels_per_block: f64) -> u8 {
    let mut level = current_level.min(MAX_TILE_LEVEL);
    if !pixels_per_block.is_finite() || pixels_per_block <= 0.0 {
        return level;
    }
    while level < MAX_TILE_LEVEL
        && f64::from(tile_span_blocks(level)) * pixels_per_block < LEVEL_COARSEN_BELOW_PX
    {
        level += 1;
    }
    while level > 0 && f64::from(tile_span_blocks(level)) * pixels_per_block > LEVEL_REFINE_ABOVE_PX
    {
        level -= 1;
    }
    level
}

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
    /// Zoom mínimo permitido (visão bem afastada, com tiles de nível
    /// [`MAX_TILE_LEVEL`]).
    ///
    /// Com o nível mais grosso cada tile cobre `2048` blocos e continua com
    /// `128` pixels de tela neste zoom, mantendo a quantidade de tiles visíveis
    /// dentro do cache dimensionado por tela + anel.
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
    fn level_selection_coarsens_when_zooming_out_and_uses_hysteresis() {
        assert_eq!(tile_level_for_zoom(0, 0.5), 0);
        assert_eq!(tile_level_for_zoom(0, 0.37), 1);
        // Dentro da faixa de histerese o nível atual é mantido.
        assert_eq!(tile_level_for_zoom(1, 0.40), 1);
        assert_eq!(tile_level_for_zoom(1, 0.49), 1);
        assert_eq!(tile_level_for_zoom(1, 0.50), 1);
        // Faixa morta: nível 1 (256–288 px) e nível 0 (128–144 px) estáveis.
        assert_eq!(tile_level_for_zoom(1, 0.56), 1);
        assert_eq!(tile_level_for_zoom(0, 0.56), 0);
        // Acima de 288 px o nível atual refina; nível 0 fica com 145 px.
        assert_eq!(tile_level_for_zoom(1, 0.57), 0);
        assert_eq!(tile_level_for_zoom(0, 0.57), 0);
        assert_eq!(tile_level_for_zoom(0, Camera::MIN_ZOOM), MAX_TILE_LEVEL);
        assert_eq!(
            tile_level_for_zoom(MAX_TILE_LEVEL, Camera::MIN_ZOOM),
            MAX_TILE_LEVEL
        );
        assert_eq!(tile_level_for_zoom(2, 16.0), 0);
        assert_eq!(tile_level_for_zoom(2, f64::NAN), 2);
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
