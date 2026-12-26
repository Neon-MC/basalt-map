# Módulos do Workspace

| Crate | Responsabilidade | Dependências internas | Plataforma |
|---|---|---|---|
| `bm-core` | Tipos puros de domínio (`BlockPos`, `ChunkPos`, `TilePos`, `Dimension`, `Seed`, `BlockDelta`, `PlayerState`, `Waypoint`, `MapLayer`, `CoreError`). | Nenhuma | Qualquer |
| `bm-protocol` | Envelope JSON versionado (`PROTOCOL_VERSION = 1`), `AuthToken` (com `Debug` mascarado), `ServerMessage`, `ClientMessage` e decodificação validada. | `bm-core` | Qualquer |
| `bm-worldgen` | Trait `WorldGenerator`, `SurfaceSample` e `PlaceholderWorldGenerator` determinístico para destravar desenvolvimento antes da integração do gerador Bedrock real. | `bm-core` | Qualquer |
| `bm-map` | `TileBuffer` (`256×256` RGBA, `from_raw`), `Camera` (projeção tela ↔ mundo, clamp de zoom), `TileCache` (LRU com `peek` O(1)), `TileRequestQueue` (prioridade por proximidade), `PinchAnchor`/`apply_pinch` (zoom ancorado no ponto médio dos dedos), `visible_tiles`, `recommended_cache_capacity`, `compose_viewport`, `compose_tile` e `compose_overlay` (camada RGBA transparente de jogadores/waypoints). | `bm-core`, `bm-worldgen` | Qualquer |
| `bm-storage` | `AppSettings`, `ConnectionMode`, `SettingsStore`, `FileSettingsStore` (escrita atômica), `InMemoryDeltaStore`, `FileDeltaStore` (LWW em disco) e `FileTileDiskCache` (tiles RGBA crus em disco). | `bm-core` | Qualquer |
| `bm-sync` | `ConnectionState`, `SyncConfig`, trait `SyncTransport`, `SyncState` (`apply`, `poll_all`) e rastreamento de `dirty_tiles`. | `bm-core`, `bm-protocol`, `bm-storage` | Qualquer |
| `bm-app` | Interface Slint (`ui/`), `AppController`, binário desktop (`--features desktop`) e entrypoint Android `cdylib` (`--features android`). | Todas acima | Desktop / Android |
| `basalt-plugin` (`bm-basalt-plugin`) | Crate standalone fora do workspace: servidor WebSocket do plugin nativo, protocolo `v1`, autenticação por token, histórico limitado e adaptador `basalt_adapter.rs` compilado dentro do Basalt pinado (ADR 0011). | Nenhuma (não depende de crates internas) | Linux/Windows/macOS (host do Basalt) |

## Direção de dependências

```text
bm-app ──► bm-map ──► bm-worldgen ──► bm-core
  │          └──────────────────────────▲
  ├──► bm-sync ──► bm-protocol ─────────┤
  │      └────────► bm-storage ─────────┘
  └──► bm-core
```

Qualquer nova crate deve respeitar esse grafo acíclico.
