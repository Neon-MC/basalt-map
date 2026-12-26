# Arquitetura do `basalt-map`

## Visão geral

O `basalt-map` é um aplicativo Android nativo em **Rust + Slint** que combina:

- **Geração local pela `seed` (estilo Chunkbase):** evita enviar milhares de chunks virgens pela rede.
- **Deltas incrementais ao vivo:** recebe apenas alterações reais de blocos feitas no servidor Basalt.
- **Camada de entidades/jogadores:** posição, dimensão e identidade de jogadores online.
- **Interface declarativa em Slint:** menus, configuração de token/endpoint, waypoints, filtros e HUD móvel.

## Diagrama de arquitetura

```mermaid
flowchart LR
    subgraph HOST["Host única do Basalt BDS"]
        World["Mundo, jogadores e eventos de bloco"]
        Plugin["Plugin nativo basalt-map-net\n(WebSocket :8787/ws + histórico)"]
        World -->|"eventos e consultas"| Plugin
    end
    App["bm-app (Slint UI + Android/Desktop)"]
    Sync["bm-sync (SyncTransport / SyncState)"]
    Proto["bm-protocol (Envelope v1 + AuthToken)"]
    Store["bm-storage (Settings / Deltas LWW)"]
    Worldgen["bm-worldgen (Seed -> SurfaceSample)"]
    Map["bm-map (TileBuffer 256x256 + Camera + LRU)"]

    App --> Sync
    Sync -->|"ws:// ou wss:// + hello(token)"| Plugin
    Plugin -->|"WorldInfo + DeltaBatch + PlayerSnapshot"| Sync
    Sync --> Proto
    Sync --> Store
    Worldgen --> Map
    Store --> Map
    Map -->|"slint::Image (RGBA)"| App
    Sync -->|"Players / Status / Seed"| App
```

## Princípios arquiteturais

1. **Separação estrita entre domínio e interface:** todas as regras de coordenadas, protocolo, sincronização, armazenamento e composição de tiles ficam em crates Rust puras, testáveis sem GUI ou Android.
2. **Thread de UI leve:** geração de tiles pela seed e I/O de rede rodarão fora da thread de UI (worker threads / runtime assíncrono nas próximas fases); o Slint recebe apenas imagens de tiles prontas e propriedades leves.
3. **Protocolo único e versionado:** `bm-protocol` define o envelope `v1` com validação de versão e mascaramento de token em logs (`AuthToken`).
4. **Híbrido Seed + Deltas (LWW):** `bm-storage` resolve conflitos de delta por `(dimension, pos)` usando `updated_at_ms` (*last-write-wins*). O `bm-map` sobrepõe deltas sobre o tile gerado pela seed.
5. **Host única, sem relay (ADR 0011):** o plugin nativo roda dentro do processo do Basalt e escuta o WebSocket que o app acessa direto. Em LAN/VPN confiável usa-se `ws://`; fora dela, `wss://` por proxy reverso na mesma host. O app não abre conexão para o celular, então NAT/CGNAT não é contornado.

## Decisões registradas

Veja os ADRs em [`docs/adr/`](adr/) para o racional detalhado de cada escolha.
