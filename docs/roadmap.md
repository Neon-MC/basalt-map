# Roadmap

## Fase 0 — Fundação (atual)
- [x] Repositório `Neon-MC/basalt-map` criado e organizado
- [x] Workspace Rust modular (`bm-core`, `bm-protocol`, `bm-worldgen`, `bm-map`, `bm-storage`, `bm-sync`, `bm-app`)
- [x] Protocolo JSON `v1` com `AuthToken` mascarado
- [x] Interface inicial mobile-first em Slint
- [x] Projeto Android (`Gradle` + `cargo-ndk` + `NativeActivity`)
- [x] CI/CD (`.github/workflows/ci.yml` e `android.yml`)
- [x] Documentação técnica, ADRs e `AGENTS.md` / `CLAUDE.md`

## Fase 1 — Mapa interativo real e persistência
- [ ] Pan/zoom fluido com gestos de toque (incluindo pinça de 2 dedos) no `MapView`
- [ ] Renderização de múltiplos tiles visíveis (com worker thread + fila de prioridade)
- [ ] Cache em disco de tiles e deltas (`bm-storage`)
- [ ] CRUD completo de waypoints locais na UI Slint

## Fase 2 — Sincronização real e Addon Basalt
- [ ] Implementar `SyncTransport` real (WebSocket/HTTPS) em `bm-sync`
- [ ] Migrar/adaptar o addon TypeScript para `addon/` falando o protocolo `v1` (`world.seed` + deltas + jogadores)
- [ ] Especificar e criar relay leve opcional (para hosts externas atrás de NAT/CGNAT)
- [ ] Pareamento simples por token (e QR Code opcional) + armazenamento seguro no Android Keystore

## Fase 3 — Geração Bedrock real pela seed (estilo Chunkbase)
- [ ] Avaliar e integrar `basalt-worldgen` (ou subset 2D focado em biomas + altura) dentro de `bm-worldgen`
- [ ] Sombreamento de relevo/altura e paleta real de blocos Bedrock em `bm-map`
- [ ] Localizador de estruturas Bedrock (vilas, fortalezas, templos, portais) inspirado em `MCBEStructureFinder` / Bedrockified

## Fase 4 — Polimento e distribuição
- [ ] Avatares/skins dos jogadores no mapa
- [ ] Assinatura de APK release e pipeline automático de GitHub Releases
- [ ] Profiling de memória, bateria e taxa de quadros em dispositivos Android reais
