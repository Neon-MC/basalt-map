//! Camada RGBA transparente de overlays (jogadores e waypoints) sobre o mapa.
//!
//! A composição é uma função pura: projeta posições do mundo para a tela com a
//! [`Camera`] e desenha marcadores simples sem depender de nenhuma biblioteca
//! gráfica. O Slint recebe o resultado como uma segunda imagem empilhada sobre
//! a viewport de tiles.

use crate::camera::Camera;
use bm_core::{Dimension, PlayerState, Waypoint};

/// Cor RGBA dos marcadores de jogadores (`0xRRGGBBAA`).
pub const PLAYER_RGBA: u32 = 0x3BA5_5DFF;

/// Cor RGBA do contorno dos marcadores (`0xRRGGBBAA`).
pub const MARKER_OUTLINE_RGBA: u32 = 0x1012_16FF;

/// Raio em pixels do marcador de jogador.
pub const PLAYER_MARKER_RADIUS: i32 = 5;

/// Raio em pixels do marcador de waypoint.
pub const WAYPOINT_MARKER_RADIUS: i32 = 6;

/// Camada RGBA transparente com os marcadores visíveis prontos para o Slint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OverlayFrame {
    /// Largura em pixels da camada.
    pub width: u32,
    /// Altura em pixels da camada.
    pub height: u32,
    /// Pixels RGBA retos (`width * height * 4`); alpha zero onde não há marcador.
    pub pixels: Vec<u8>,
}

impl OverlayFrame {
    /// Lê a cor RGBA de um pixel como `0xRRGGBBAA`, ou `None` se estiver fora dos limites.
    pub fn pixel_at(&self, x: i32, y: i32) -> Option<u32> {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return None;
        }
        let offset = (y as usize * self.width as usize + x as usize) * 4;
        let bytes = &self.pixels[offset..offset + 4];
        Some(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    fn put_pixel(&mut self, x: i32, y: i32, rgba: u32) {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return;
        }
        let offset = (y as usize * self.width as usize + x as usize) * 4;
        self.pixels[offset..offset + 4].copy_from_slice(&rgba.to_be_bytes());
    }
}

/// Compõe a camada de overlays da dimensão ativa: jogadores como círculos e
/// waypoints como losangos na cor escolhida pelo usuário.
///
/// Marcadores fora da tela são ignorados e os que cruzam a borda são recortados.
/// Itens de outras dimensões não aparecem.
pub fn compose_overlay(
    camera: &Camera,
    dimension: Dimension,
    players: &[PlayerState],
    waypoints: &[Waypoint],
    view_w: u32,
    view_h: u32,
) -> OverlayFrame {
    let width = view_w.max(1);
    let height = view_h.max(1);
    let mut frame = OverlayFrame {
        width,
        height,
        pixels: vec![0u8; width as usize * height as usize * 4],
    };
    let view_w = f64::from(width);
    let view_h = f64::from(height);

    for wp in waypoints {
        if wp.dimension != dimension {
            continue;
        }
        let (sx, sy) = camera.world_to_screen(
            f64::from(wp.pos.x) + 0.5,
            f64::from(wp.pos.z) + 0.5,
            view_w,
            view_h,
        );
        draw_diamond(&mut frame, sx, sy, WAYPOINT_MARKER_RADIUS, wp.color_rgba);
    }

    for player in players {
        if player.dimension != dimension {
            continue;
        }
        let (sx, sy) = camera.world_to_screen(player.x, player.z, view_w, view_h);
        draw_circle(&mut frame, sx, sy, PLAYER_MARKER_RADIUS, PLAYER_RGBA);
    }

    frame
}

fn in_reach(sx: f64, sy: f64, radius: i32, width: u32, height: u32) -> bool {
    if !sx.is_finite() || !sy.is_finite() {
        return false;
    }
    let margin = f64::from(radius) + 1.0;
    sx >= -margin
        && sy >= -margin
        && sx < f64::from(width) + margin
        && sy < f64::from(height) + margin
}

fn draw_circle(frame: &mut OverlayFrame, sx: f64, sy: f64, radius: i32, fill: u32) {
    if radius <= 0 || !in_reach(sx, sy, radius, frame.width, frame.height) {
        return;
    }
    let cx = sx.round() as i32;
    let cy = sy.round() as i32;
    let outer = radius * radius;
    let inner = (radius - 2).max(0).pow(2);

    for dy in -radius..=radius {
        for dx in -radius..=radius {
            let dist2 = dx * dx + dy * dy;
            if dist2 > outer {
                continue;
            }
            let color = if dist2 <= inner {
                fill
            } else {
                MARKER_OUTLINE_RGBA
            };
            frame.put_pixel(cx + dx, cy + dy, color);
        }
    }
}

fn draw_diamond(frame: &mut OverlayFrame, sx: f64, sy: f64, radius: i32, fill: u32) {
    if radius <= 0 || !in_reach(sx, sy, radius, frame.width, frame.height) {
        return;
    }
    let cx = sx.round() as i32;
    let cy = sy.round() as i32;

    for dy in -radius..=radius {
        let span = radius - dy.abs();
        for dx in -span..=span {
            let color = if span - dx.abs() >= 2 {
                fill
            } else {
                MARKER_OUTLINE_RGBA
            };
            frame.put_pixel(cx + dx, cy + dy, color);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bm_core::BlockPos;

    fn camera_centered(zoom: f64) -> Camera {
        Camera {
            center_x: 0.0,
            center_z: 0.0,
            pixels_per_block: zoom,
        }
    }

    fn player(name: &str, dimension: Dimension, x: f64, z: f64) -> PlayerState {
        PlayerState {
            id: format!("id_{name}"),
            name: name.to_string(),
            dimension,
            x,
            y: 64.0,
            z,
            yaw: Some(90.0),
        }
    }

    fn waypoint(dimension: Dimension, x: i32, z: i32, color_rgba: u32) -> Waypoint {
        Waypoint {
            id: "wp_test".to_string(),
            name: "Teste".to_string(),
            dimension,
            pos: BlockPos::new(x, 64, z),
            color_rgba,
        }
    }

    #[test]
    fn overlay_starts_transparent_with_requested_size() {
        let frame = compose_overlay(
            &camera_centered(1.0),
            Dimension::Overworld,
            &[],
            &[],
            64,
            48,
        );
        assert_eq!(frame.width, 64);
        assert_eq!(frame.height, 48);
        assert_eq!(frame.pixels.len(), 64 * 48 * 4);
        assert!(frame.pixels.iter().all(|&byte| byte == 0));
        assert_eq!(frame.pixel_at(0, 0), Some(0));
        assert_eq!(frame.pixel_at(64, 0), None);
        assert_eq!(frame.pixel_at(-1, 0), None);
    }

    #[test]
    fn draws_player_at_projected_pixel_only_in_active_dimension() {
        let cam = camera_centered(1.0);
        let players = [
            player("steve", Dimension::Overworld, 0.0, 0.0),
            player("alex", Dimension::Overworld, 500.0, 0.0),
            player("nether", Dimension::Nether, -10.0, -10.0),
        ];
        let frame = compose_overlay(&cam, Dimension::Overworld, &players, &[], 64, 64);
        assert_eq!(frame.pixel_at(32, 32), Some(PLAYER_RGBA));
        assert_eq!(frame.pixel_at(31, 32), Some(PLAYER_RGBA));
        // Alex está longe demais para a tela e o jogador do Nether não aparece.
        assert_eq!(frame.pixel_at(22, 22), Some(0));
        assert_eq!(frame.pixel_at(28, 32), Some(MARKER_OUTLINE_RGBA));
        assert!(frame
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .all(|p| p[3] == 0 || p[3] == 255));
    }

    #[test]
    fn draws_waypoint_with_own_color_and_clips_edges() {
        let cam = camera_centered(1.0);
        let waypoint_color = 0xFFAA_33FF;
        let waypoints = [
            waypoint(Dimension::Overworld, 0, 0, waypoint_color),
            waypoint(Dimension::Nether, -16, -16, 0x00FF_00FF),
        ];
        let frame = compose_overlay(&cam, Dimension::Overworld, &[], &waypoints, 64, 64);
        // Bloco (0,0) tem centro no pixel (32.5, 32.5), arredondado para (33, 33).
        assert_eq!(frame.pixel_at(33, 33), Some(waypoint_color));
        assert_eq!(frame.pixel_at(33, 28), Some(MARKER_OUTLINE_RGBA));
        assert_eq!(frame.pixel_at(0, 0), Some(0));

        // Marcador centrado na borda inferior direita: recortado sem pânico.
        let edge_cam = Camera {
            center_x: -31.0,
            center_z: -31.0,
            pixels_per_block: 1.0,
        };
        let edge = compose_overlay(
            &edge_cam,
            Dimension::Overworld,
            &[],
            &[waypoint(Dimension::Overworld, 0, 0, waypoint_color)],
            64,
            64,
        );
        assert_eq!(edge.pixel_at(63, 63), Some(waypoint_color));
        assert_eq!(edge.pixel_at(0, 0), Some(0));
    }

    #[test]
    fn ignores_non_finite_markers() {
        let cam = camera_centered(1.0);
        let players = [player("nan", Dimension::Overworld, f64::NAN, 0.0)];
        let frame = compose_overlay(&cam, Dimension::Overworld, &players, &[], 32, 32);
        assert!(frame.pixels.iter().all(|&byte| byte == 0));
    }
}
