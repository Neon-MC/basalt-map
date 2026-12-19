//! Fila deduplicada com prioridade por proximidade ao centro da câmera.

use crate::tile::TileKey;
use std::collections::HashSet;

/// Fila de pedidos de geração de tile sem duplicatas.
#[derive(Clone, Debug, Default)]
pub struct TileRequestQueue {
    items: Vec<TileKey>,
    seen: HashSet<TileKey>,
    in_flight: HashSet<TileKey>,
}

impl TileRequestQueue {
    /// Enfileira um tile se ele não estiver pendente nem em processamento.
    pub fn enqueue(&mut self, key: TileKey) -> bool {
        if self.seen.contains(&key) || self.in_flight.contains(&key) {
            return false;
        }
        self.seen.insert(key);
        self.items.push(key);
        true
    }

    /// Remove o próximo pedido mais próximo de `(center_tx, center_tz)`.
    pub fn pop_nearest(&mut self, center_tx: f64, center_tz: f64) -> Option<TileKey> {
        if self.items.is_empty() {
            return None;
        }
        let mut best_idx = 0;
        let mut best_dist = f64::INFINITY;
        for (idx, key) in self.items.iter().enumerate() {
            let dist = (f64::from(key.pos.x) + 0.5 - center_tx).powi(2)
                + (f64::from(key.pos.z) + 0.5 - center_tz).powi(2);
            if dist < best_dist {
                best_dist = dist;
                best_idx = idx;
            }
        }
        let key = self.items.swap_remove(best_idx);
        self.seen.remove(&key);
        self.in_flight.insert(key);
        Some(key)
    }

    /// Marca um tile como concluído (liberando-o para re-enfileiramento se invalidado depois).
    pub fn mark_done(&mut self, key: &TileKey) {
        self.in_flight.remove(key);
    }

    /// Descarta todos os pedidos pendentes (ex.: ao trocar de seed ou dimensão).
    pub fn clear_pending(&mut self) {
        self.items.clear();
        self.seen.clear();
    }

    /// Quantidade de tiles aguardando processamento.
    pub fn pending_len(&self) -> usize {
        self.items.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bm_core::{Dimension, Seed, TilePos};

    #[test]
    fn deduplicates_and_pops_nearest_tile_first() {
        let mut queue = TileRequestQueue::default();
        let far = TileKey::new(Seed(1), Dimension::Overworld, TilePos::new(10, 10));
        let near = TileKey::new(Seed(1), Dimension::Overworld, TilePos::new(0, 1));

        assert!(queue.enqueue(far));
        assert!(!queue.enqueue(far)); // duplicata ignorada
        assert!(queue.enqueue(near));

        assert_eq!(queue.pop_nearest(0.0, 0.0), Some(near));
        assert!(!queue.enqueue(near)); // ainda em voo
        queue.mark_done(&near);
        assert!(queue.enqueue(near)); // pode ser re-enfileirado após concluir
    }
}
