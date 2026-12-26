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
- [x] Pan por arraste (1 dedo / mouse) e zoom (`+`/`-`) no `MapView` (gesto de pinça de 2 dedos pendente)
- [x] Renderização de múltiplos tiles visíveis com `TileWorker` em background e fila prioritária (`TileRequestQueue`)
- [x] Cache em disco atômico de tiles (`FileTileDiskCache`) e deltas (`FileDeltaStore`) em `bm-storage`
- [x] CRUD completo de waypoints locais persistidos na UI Slint (`WaypointsView` + `FileSettingsStore`)
- [x] Zoom ancorado e pinça no `MapView` (`ScaleRotateGestureHandler`) e overlay RGBA de jogadores/waypoints no canvas (`compose_overlay`)
- [ ] Validar a pinça em aparelho Android real (o backend `android-activity` do Slint ainda não sintetiza eventos de pinça; ver ADR 0008)

## Fase 2 — Sincronização real e plugin nativo no Basalt
- [x] Implementar `SyncTransport` real (WebSocket/WSS) em `bm-sync`
- [x] Plugin nativo `basalt-map-net` com WebSocket e token na mesma host do Basalt (ADR 0011; substitui o addon TypeScript e o relay)
- [x] Pareamento por token no `basalt-map.toml`, histórico limitado e reconexão por cursor
- [ ] Validar em servidor Basalt real + celular na mesma LAN/VPN e documentar `wss://` por proxy reverso
- [ ] Armazenamento seguro do token no Android Keystore (hoje fica em `settings.json` local)

## Fase 3 — Geração Bedrock real pela seed (estilo Chunkbase)
- [ ] Avaliar e integrar `basalt-worldgen` (ou subset 2D focado em biomas + altura) dentro de `bm-worldgen`
- [ ] Sombreamento de relevo/altura e paleta real de blocos Bedrock em `bm-map`
- [ ] Localizador de estruturas Bedrock (vilas, fortalezas, templos, portais) inspirado em `MCBEStructureFinder` / Bedrockified

## Fase 4 — Polimento e distribuição
- [ ] Avatares/skins dos jogadores no mapa
- [ ] Assinatura de APK release e pipeline automático de GitHub Releases
- [ ] Profiling de memória, bateria e taxa de quadros em dispositivos Android reais
