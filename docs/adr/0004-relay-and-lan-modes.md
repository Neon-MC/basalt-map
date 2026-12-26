# ADR 0004 — Modos de Conexão Relay e LAN Direta

- **Status:** Substituído pela [ADR 0011](0011-plugin-nativo-basalt-em-host-unico.md)
- **Data:** 2026-12-19

## Contexto
Um aplicativo Android geralmente está atrás de NAT/CGNAT e pode ser suspenso pelo sistema quando em segundo plano. Por isso, uma host externa do Basalt não consegue abrir conexão diretamente para o celular apenas com um token.

## Decisão
Manter a mesma abstração de transporte (`SyncTransport`) suportando dois modos explícitos em `AppSettings`:
1. **`Relay` (padrão para internet):** addon e app autenticam via token em um relay intermediário que retém/repassa `WorldInfo`, `DeltaBatch` e `PlayerSnapshot`.
2. **`DirectLan`:** conexão direta em rede local ou VPN privada (ex.: Tailscale/WireGuard).

## Consequências
- **Positivas:** o usuário não perde alterações ocorridas enquanto o app estava fechado no modo `Relay`, e ainda mantém uso zero-nuvem em ambiente local (`DirectLan`).
- **Cuidados:** exige especificar e manter um relay leve na Fase 2.
