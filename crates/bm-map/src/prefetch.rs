//! Funcoes auxiliares para anel de prefetch ao redor dos tiles visiveis.

use bm_core::TilePos;
use std::collections::HashSet;

/// Retorna todos os tiles do anel de `ring` camadas ao redor dos tiles visiveis.
/// Nao inclui os proprios tiles visiveis.
pub fn prefetch_ring(visible: &[TilePos], ring: usize) -> Vec<TilePos> {
    if ring == 0 || visible.is_empty() {
        return Vec::new();
    }
    let mut set = HashSet::new();
    for &pos in visible {
        for r in 1..=ring {
            for tz in pos.z - r as i32..=pos.z + r as i32 {
                for tx in pos.x - r as i32..=pos.x + r as i32 {
                    if tx == pos.x && tz == pos.z {
                        continue;
                    }
                    // Inclui apenas a "borda" do anel atual (distancia Chebyshev == r)
                    let dist_x = (tx - pos.x).unsigned_abs();
                    let dist_z = (tz - pos.z).unsigned_abs();
                    if dist_x.max(dist_z) == r as u32 {
                        set.insert(TilePos::new(tx, tz));
                    }
                }
            }
        }
    }
    // Remove tiles que ja estao na lista de visiveis
    for v in visible {
        set.remove(v);
    }
    let mut vec: Vec<TilePos> = set.into_iter().collect();
    vec.sort_by(|a, b| a.x.cmp(&b.x).then(a.z.cmp(&b.z)));
    vec
}

#[cfg(test)]
mod tests {
    use super::*;
    use bm_core::TilePos;

    #[test]
    fn ring_1_around_single_tile() {
        let visible = vec![TilePos::new(0, 0)];
        let ring = prefetch_ring(&visible, 1);
        assert_eq!(ring.len(), 8);
        for r in &ring {
            assert!(r.x.abs() <= 1 && r.z.abs() <= 1);
            assert!(!(r.x == 0 && r.z == 0));
        }
    }

    #[test]
    fn ring_2_expands_correctly() {
        let visible = vec![TilePos::new(0, 0)];
        let ring = prefetch_ring(&visible, 2);
        // 8 (ring 1) + 16 (ring 2) = 24
        assert_eq!(ring.len(), 24);
    }

    #[test]
    fn ring_excludes_visible_tiles() {
        let visible = vec![TilePos::new(0, 0), TilePos::new(1, 0)];
        let ring = prefetch_ring(&visible, 1);
        for r in &ring {
            assert!(!visible.contains(r));
        }
    }

    #[test]
    fn ring_handles_multiple_visible_tiles() {
        let visible = vec![TilePos::new(0, 0), TilePos::new(0, 1)];
        let ring = prefetch_ring(&visible, 1);
        // Uniao dos aneis menos os visiveis
        assert!(ring.len() <= 14); // 8 + 8 - 2 sobreposicao
    }

    #[test]
    fn ring_zero_returns_empty() {
        let visible = vec![TilePos::new(0, 0)];
        assert!(prefetch_ring(&visible, 0).is_empty());
    }
}
