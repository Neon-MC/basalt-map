//! Cache LRU em memória para tiles renderizados.

use crate::tile::{TileBuffer, TileKey};
use std::collections::{HashMap, VecDeque};

/// Cache simples de tiles RGBA com política de despejo LRU.
#[derive(Debug)]
pub struct TileCache {
    capacity: usize,
    entries: HashMap<TileKey, TileBuffer>,
    order: VecDeque<TileKey>,
}

impl TileCache {
    /// Cria um cache com capacidade máxima de tiles (mínimo 1).
    pub fn new(capacity: usize) -> Self {
        let capacity = capacity.max(1);
        Self {
            capacity,
            entries: HashMap::with_capacity(capacity),
            order: VecDeque::with_capacity(capacity),
        }
    }

    /// Retorna o tile armazenado sem alterar a ordem LRU.
    pub fn peek(&self, key: &TileKey) -> Option<&TileBuffer> {
        self.entries.get(key)
    }

    /// Retorna o tile armazenado, promovendo-o como mais recentemente usado.
    pub fn get(&mut self, key: &TileKey) -> Option<&TileBuffer> {
        if self.entries.contains_key(key) {
            self.touch(key);
            return self.entries.get(key);
        }
        None
    }

    /// Insere ou substitui um tile, despejando o mais antigo se exceder a capacidade.
    pub fn insert(&mut self, key: TileKey, tile: TileBuffer) {
        if self.entries.contains_key(&key) {
            self.entries.insert(key, tile);
            self.touch(&key);
            return;
        }

        while self.entries.len() >= self.capacity {
            if let Some(oldest) = self.order.pop_front() {
                self.entries.remove(&oldest);
            } else {
                break;
            }
        }

        self.entries.insert(key, tile);
        self.order.push_back(key);
    }

    /// Invalida um tile específico (ex.: após receber um novo `BlockDelta`).
    pub fn invalidate(&mut self, key: &TileKey) {
        if self.entries.remove(key).is_some() {
            self.order.retain(|k| k != key);
        }
    }

    /// Remove todos os tiles (ex.: ao trocar de seed ou dimensão).
    pub fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
    }

    /// Quantidade atual de tiles em cache.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Indica se o cache está vazio.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn touch(&mut self, key: &TileKey) {
        self.order.retain(|k| k != key);
        self.order.push_back(*key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bm_core::{Dimension, Seed, TilePos};

    #[test]
    fn evicts_least_recently_used_tile() {
        let mut cache = TileCache::new(2);
        let k1 = TileKey::new(Seed(1), Dimension::Overworld, TilePos::new(0, 0));
        let k2 = TileKey::new(Seed(1), Dimension::Overworld, TilePos::new(1, 0));
        let k3 = TileKey::new(Seed(1), Dimension::Overworld, TilePos::new(2, 0));

        cache.insert(k1, TileBuffer::filled(0x1111_11FF));
        cache.insert(k2, TileBuffer::filled(0x2222_22FF));
        let _ = cache.get(&k1); // promove k1
        cache.insert(k3, TileBuffer::filled(0x3333_33FF)); // deve despejar k2

        assert!(cache.get(&k1).is_some());
        assert!(cache.get(&k2).is_none());
        assert!(cache.get(&k3).is_some());
    }
}
