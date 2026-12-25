//! Cálculo de tiles visíveis e composição de viewport multitile top-down 2D.

use crate::cache::TileCache;
use crate::camera::Camera;
use crate::tile::{tile_span_blocks, TileBuffer, TileKey, MAX_TILE_LEVEL, TILE_SIDE};
use bm_core::{Dimension, Seed, TilePos, TILE_BLOCKS};
use std::collections::HashMap;

/// Cor de fundo para áreas cujo tile ainda está sendo gerado em background.
pub const LOADING_TILE_BG_RGBA: u32 = 0x1013_18FF;

/// Cor sutil das linhas de grade para tiles em carregamento.
pub const LOADING_GRID_RGBA: u32 = 0x1D22_2BFF;

/// Retorna todos os tiles de nível `0` que intersectam a viewport, ordenados
/// por proximidade do centro.
pub fn visible_tiles(camera: &Camera, view_w: f64, view_h: f64) -> Vec<TilePos> {
    visible_tiles_at_level(camera, view_w, view_h, 0)
}

/// Retorna todos os tiles do nível de escala `level` que intersectam a
/// viewport, ordenados por proximidade do centro.
pub fn visible_tiles_at_level(
    camera: &Camera,
    view_w: f64,
    view_h: f64,
    level: u8,
) -> Vec<TilePos> {
    if view_w <= 0.0 || view_h <= 0.0 {
        return Vec::new();
    }

    let span = tile_span_blocks(level);
    let (min_wx, min_wz) = camera.screen_to_world(0.0, 0.0, view_w, view_h);
    let (max_wx, max_wz) = camera.screen_to_world(view_w, view_h, view_w, view_h);

    let tx0 = (min_wx.floor() as i32).div_euclid(span);
    let tz0 = (min_wz.floor() as i32).div_euclid(span);
    let tx1 = (max_wx.ceil() as i32).div_euclid(span);
    let tz1 = (max_wz.ceil() as i32).div_euclid(span);

    let center_tx = camera.center_x / f64::from(span);
    let center_tz = camera.center_z / f64::from(span);

    let mut tiles = Vec::new();
    for tz in tz0..=tz1 {
        for tx in tx0..=tx1 {
            tiles.push(TilePos::new(tx, tz));
        }
    }

    tiles.sort_by(|a, b| {
        let da =
            (f64::from(a.x) + 0.5 - center_tx).powi(2) + (f64::from(a.z) + 0.5 - center_tz).powi(2);
        let db =
            (f64::from(b.x) + 0.5 - center_tx).powi(2) + (f64::from(b.z) + 0.5 - center_tz).powi(2);
        da.total_cmp(&db)
    });

    tiles
}

/// Resultado da composição de uma viewport multitile pronta para envio ao Slint.
pub struct ViewportFrame {
    /// Largura em pixels do frame gerado.
    pub width: u32,
    /// Altura em pixels do frame gerado.
    pub height: u32,
    /// Pixels RGBA (`width * height * 4`).
    pub pixels: Vec<u8>,
    /// Tiles visíveis que não estavam em cache e precisam ser gerados.
    pub missing_tiles: Vec<TilePos>,
}

/// Compõe os tiles já presentes no `cache` em uma imagem RGBA top-down (nearest-neighbor).
pub fn compose_viewport(
    camera: &Camera,
    seed: Seed,
    dimension: Dimension,
    cache: &mut TileCache,
    view_w: u32,
    view_h: u32,
    show_terrain: bool,
) -> ViewportFrame {
    let w = view_w.max(1) as usize;
    let h = view_h.max(1) as usize;
    let bg = LOADING_TILE_BG_RGBA.to_be_bytes();
    let grid = LOADING_GRID_RGBA.to_be_bytes();

    let mut pixels = vec![0u8; w * h * 4];
    for chunk in pixels.as_chunks_mut::<4>().0 {
        chunk.copy_from_slice(&bg);
    }

    if !show_terrain {
        return ViewportFrame {
            width: w as u32,
            height: h as u32,
            pixels,
            missing_tiles: Vec::new(),
        };
    }

    let visible = visible_tiles(camera, w as f64, h as f64);
    let mut missing_tiles = Vec::new();
    let mut available_keys = Vec::with_capacity(visible.len());

    // Promove cada tile visível apenas uma vez na ordem LRU.
    for &tile_pos in &visible {
        let key = TileKey::new(seed, dimension, tile_pos);
        if cache.get(&key).is_some() {
            available_keys.push((tile_pos, key));
        } else {
            missing_tiles.push(tile_pos);
        }
    }

    let lookup: HashMap<TilePos, &TileBuffer> = available_keys
        .into_iter()
        .filter_map(|(pos, key)| cache.peek(&key).map(|tile| (pos, tile)))
        .collect();

    let half_w = w as f64 * 0.5;
    let half_h = h as f64 * 0.5;
    let inv_zoom = 1.0 / camera.pixels_per_block;

    for sy in 0..h {
        let wz = (camera.center_z + (sy as f64 - half_h) * inv_zoom).floor() as i32;
        let tz = wz.div_euclid(TILE_BLOCKS);
        let lz = wz.rem_euclid(TILE_BLOCKS) as usize;
        let row_offset = sy * w * 4;

        for sx in 0..w {
            let wx = (camera.center_x + (sx as f64 - half_w) * inv_zoom).floor() as i32;
            let tx = wx.div_euclid(TILE_BLOCKS);
            let lx = wx.rem_euclid(TILE_BLOCKS) as usize;
            let px_offset = row_offset + sx * 4;

            if let Some(tile) = lookup.get(&TilePos::new(tx, tz)) {
                let src_offset = (lz * TILE_SIDE + lx) * 4;
                let src = tile.as_bytes();
                pixels[px_offset..px_offset + 4].copy_from_slice(&src[src_offset..src_offset + 4]);
            } else if lx == 0 || lz == 0 {
                pixels[px_offset..px_offset + 4].copy_from_slice(&grid);
            }
        }
    }

    ViewportFrame {
        width: w as u32,
        height: h as u32,
        pixels,
        missing_tiles,
    }
}

/// Capacidade de cache recomendada para a viewport, já incluindo um anel de
/// `ring_tiles` tiles ao redor da área visível no zoom mínimo.
///
/// O cálculo usa o pior caso de alinhamento da câmera (um tile extra em cada
/// eixo) somado a `ring_tiles` de cada lado, para que nenhum tile visível seja
/// despejado enquanto ainda aparece na tela. No zoom mínimo o app usa o nível
/// mais grosso ([`MAX_TILE_LEVEL`]), cujo tile cobre `2048` blocos. Cada tile
/// ocupa `256×256×4` (`262_144` bytes) de pixels RGBA.
pub fn recommended_cache_capacity(view_w: f64, view_h: f64, ring_tiles: usize) -> usize {
    if !view_w.is_finite() || !view_h.is_finite() || view_w <= 0.0 || view_h <= 0.0 {
        return 1;
    }
    let tile_px = f64::from(tile_span_blocks(MAX_TILE_LEVEL)) * Camera::MIN_ZOOM;
    let ring = ring_tiles.saturating_mul(2);
    let cols = (view_w / tile_px).floor() as usize + 2 + ring;
    let rows = (view_h / tile_px).floor() as usize + 2 + ring;
    cols.saturating_mul(rows).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tile::compose_tile;
    use bm_worldgen::PlaceholderWorldGenerator;

    #[test]
    fn visible_tiles_spans_negative_and_positive_quadrants_centered_first() {
        let cam = Camera {
            center_x: 0.0,
            center_z: 0.0,
            pixels_per_block: 1.0,
        };
        let tiles = visible_tiles(&cam, 400.0, 400.0);
        assert!(tiles.contains(&TilePos::new(-1, -1)));
        assert!(tiles.contains(&TilePos::new(0, 0)));
        assert!(tiles.contains(&TilePos::new(0, -1)));
        assert!(tiles.contains(&TilePos::new(-1, 0)));
    }

    #[test]
    fn min_zoom_keeps_visible_tiles_within_cache_on_phone_and_tablet() {
        let cam = Camera {
            pixels_per_block: Camera::MIN_ZOOM,
            ..Camera::default()
        };
        for (w, h) in [(412.0, 820.0), (1024.0, 1366.0)] {
            let tiles = visible_tiles_at_level(&cam, w, h, MAX_TILE_LEVEL);
            assert!(
                tiles.len() <= 128,
                "zoom mínimo pediu {} tiles para {w}x{h}",
                tiles.len()
            );
        }
    }

    #[test]
    fn coarse_level_covers_same_world_area_with_fewer_tiles() {
        let cam = Camera {
            center_x: 0.0,
            center_z: 0.0,
            pixels_per_block: 0.125,
        };
        let base = visible_tiles(&cam, 412.0, 820.0);
        let coarse = visible_tiles_at_level(&cam, 412.0, 820.0, MAX_TILE_LEVEL);
        assert!(base.len() > 100);
        assert!(coarse.len() <= 16);
        assert!(coarse.contains(&TilePos::new(-1, -1)));
        assert!(coarse.contains(&TilePos::new(0, 0)));
    }

    #[test]
    fn recommended_capacity_with_ring_covers_visible_tiles_at_min_zoom() {
        for (w, h) in [
            (412.0, 820.0),
            (1024.0, 1366.0),
            (384.0, 512.0),
            (1280.0, 720.0),
        ] {
            for ring in [0usize, 1, 2] {
                let capacity = recommended_cache_capacity(w, h, ring);
                for offset in [-900.0, -321.0, -128.0, 0.0, 37.0, 256.0, 777.0] {
                    let cam = Camera {
                        center_x: offset,
                        center_z: -offset * 0.75,
                        pixels_per_block: Camera::MIN_ZOOM,
                    };
                    let visible = visible_tiles_at_level(&cam, w, h, MAX_TILE_LEVEL).len();
                    assert!(
                        visible <= capacity,
                        "{visible} tiles visíveis excedem a capacidade {capacity} para {w}x{h} (anel {ring})"
                    );
                }
            }
        }
        assert!(
            recommended_cache_capacity(412.0, 820.0, 1)
                > recommended_cache_capacity(412.0, 820.0, 0)
        );
    }

    #[test]
    fn active_level_plus_ring_fits_cache_capacity_at_every_level() {
        use crate::camera::{tile_level_for_zoom, LEVEL_COARSEN_BELOW_PX};
        let ring = 1usize;
        for (w, h) in [(412.0, 820.0), (1024.0, 1366.0), (384.0, 512.0)] {
            let capacity = recommended_cache_capacity(w, h, ring);
            for level in 0..=MAX_TILE_LEVEL {
                // Menor zoom em que este nível continua ativo (limiar de engrossar).
                let min_ppb = (LEVEL_COARSEN_BELOW_PX / f64::from(tile_span_blocks(level)))
                    .max(Camera::MIN_ZOOM);
                assert_eq!(tile_level_for_zoom(level, min_ppb), level);
                for offset in [0.0, 37.0, 127.0, -64.5] {
                    let cam = Camera {
                        center_x: offset,
                        center_z: -offset * 0.75,
                        pixels_per_block: min_ppb,
                    };
                    let visible = visible_tiles_at_level(&cam, w, h, level);
                    let extra = crate::prefetch_ring(&visible, ring);
                    assert!(
                        visible.len() + extra.len() <= capacity,
                        "nível {level} em {w}x{h} com ppb {min_ppb} pede {} + {} tiles > capacidade {capacity}",
                        visible.len(),
                        extra.len()
                    );
                }
            }
        }
    }

    #[test]
    fn compose_viewport_reports_missing_and_draws_cached_tiles() {
        let cam = Camera {
            center_x: 10.0,
            center_z: 10.0,
            pixels_per_block: 1.0,
        };
        let mut cache = TileCache::new(8);
        let key = TileKey::new(Seed(5), Dimension::Overworld, TilePos::new(0, 0));
        cache.insert(key, compose_tile(&PlaceholderWorldGenerator, key, &[]));

        let frame = compose_viewport(
            &cam,
            Seed(5),
            Dimension::Overworld,
            &mut cache,
            64,
            64,
            true,
        );
        assert_eq!(frame.pixels.len(), 64 * 64 * 4);
        assert!(!frame.missing_tiles.contains(&TilePos::new(0, 0)));
        assert!(frame.missing_tiles.contains(&TilePos::new(-1, -1)));
    }
}
