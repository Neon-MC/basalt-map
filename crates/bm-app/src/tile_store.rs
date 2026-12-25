//! Cache em memória de imagens de tile já convertidas para `slint::Image`.
//!
//! O PASSO 1 renderiza cada tile diretamente como uma imagem Slint; a conversão
//! de `TileBuffer` para `Image` acontece uma única vez, quando o tile chega da
//! worker thread. Este cache substitui o antigo `TileCache` de buffers na camada
//! de UI e mantém a política LRU com capacidade calculada pelo tamanho da tela.

use bm_map::TileKey;
use slint::Image;
use std::collections::{HashMap, VecDeque};

/// Armazenamento LRU de imagens de tile indexadas por [`TileKey`].
pub struct TileImageCache {
    capacity: usize,
    entries: HashMap<TileKey, Image>,
    order: VecDeque<TileKey>,
}

impl TileImageCache {
    /// Cria o cache com capacidade máxima de imagens (mínimo 1).
    pub fn new(capacity: usize) -> Self {
        let capacity = capacity.max(1);
        Self {
            capacity,
            entries: HashMap::with_capacity(capacity),
            order: VecDeque::with_capacity(capacity),
        }
    }

    /// Capacidade máxima atual.
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// Quantidade de imagens armazenadas.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Indica se a chave já está armazenada, sem alterar a ordem LRU.
    pub fn contains(&self, key: &TileKey) -> bool {
        self.entries.contains_key(key)
    }

    /// Chaves atualmente em cache, da menos para a mais recente na ordem LRU.
    pub fn keys(&self) -> Vec<TileKey> {
        self.order.iter().copied().collect()
    }

    /// Consulta a imagem de uma chave sem alterar a ordem LRU.
    pub fn peek(&self, key: &TileKey) -> Option<&Image> {
        self.entries.get(key)
    }

    /// Promove a chave na ordem LRU, se presente.
    pub fn touch(&mut self, key: &TileKey) {
        if self.entries.contains_key(key) {
            self.order.retain(|k| k != key);
            self.order.push_back(*key);
        }
    }

    /// Ajusta a capacidade e devolve as chaves despejadas, se houver.
    pub fn set_capacity(&mut self, capacity: usize) -> Vec<TileKey> {
        self.capacity = capacity.max(1);
        self.evict_overflow()
    }

    /// Insere ou substitui a imagem de um tile, devolvendo as chaves despejadas.
    pub fn insert(&mut self, key: TileKey, image: Image) -> Vec<TileKey> {
        if self.entries.insert(key, image).is_some() {
            self.touch(&key);
            return Vec::new();
        }
        self.order.push_back(key);
        self.evict_overflow()
    }

    /// Remove uma chave invalidada; devolve `true` se ela existia.
    pub fn invalidate(&mut self, key: &TileKey) -> bool {
        if self.entries.remove(key).is_some() {
            self.order.retain(|k| k != key);
            true
        } else {
            false
        }
    }

    /// Remove todas as imagens, devolvendo as chaves que estavam no cache.
    pub fn clear(&mut self) -> Vec<TileKey> {
        let keys: Vec<TileKey> = self.order.drain(..).collect();
        self.entries.clear();
        keys
    }

    fn evict_overflow(&mut self) -> Vec<TileKey> {
        let mut evicted = Vec::new();
        while self.entries.len() > self.capacity {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if self.entries.remove(&oldest).is_some() {
                evicted.push(oldest);
            }
        }
        evicted
    }
}
