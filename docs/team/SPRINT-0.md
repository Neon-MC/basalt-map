# Relatório do Sprint 0

Diagnóstico sem feature nova. Cada tarefa só produz análise e, quando indicado, PR de correção.
Relatório preparado pelo Tech Lead.

## Resumo

| Área | Situação | Entrega |
|---|---|---|
| CI / Android | Resolvido | PRs #3 e #4; `ci.yml` verde e primeiro APK arm64-v8a gerado no run 50636143570 |
| Board e regras da equipe | Resolvido | PR #1 (`docs/team/BOARD.md` + seção 7 do `AGENTS.md`) |
| Build da `main` | Resolvido | PR #2 (formatação, empréstimos em `bm-app`, lint de Clippy em `bm-map`) |
| Worldgen | Análise parcial | Tamanho, licença e dependências do `basalt-worldgen`; falta ADR 0006 completo e custo ARM64 |
| Addon & Relay | Viabilidade confirmada | API `@minecraft/server`, `world.seed`, eventos e `@minecraft/server-net` existem nas typings do Basalt |
| Sync & Protocolo | Lacunas listadas | Lista abaixo; itens marcados exigem ADR |
| UI & Mapa | Plano técnico esboçado | Abaixo |

## CI e Android

- `ci.yml` estava vermelho na `main` desde antes do Sprint 0: `cargo fmt --check` divergente em `bm-map/src/viewport.rs` e `bm-storage/src/tile_cache.rs`, 3 erros E0502 em `bm-app/src/lib.rs` e um lint `map_entry` em `bm-map/src/cache.rs`. Tudo corrigido no PR #2.
- `android.yml` nunca havia rodado. Primeiro disparo falhou em `android-actions/setup-android@v3`, que tenta instalar o pacote `tools`, removido do SDK. Corrigido para `@v4` no PR #3.
- Segundo disparo falhou com `No Android platforms found`: o `cargo-ndk` exporta `ANDROID_PLATFORM` com o nível da NDK e o build script do Slint procura `platforms/android-<nível>/android.jar`. Corrigido apontando `ANDROID_JAR` para `android-35` no PR #4.
- Resultado: workflow `Android Build` verde e artifact `basalt-map-arm64-v8a-debug` publicado.
- Ainda falta: `workflow_dispatch` no `ci.yml`, gradle wrapper (hoje depende de `gradle` global), cache do `cargo-ndk`, proteção da `main` e teste do APK em aparelho real.
- O workspace não tem `Cargo.lock`; o CI resolveu `slint` 1.19.1, não a 1.9 escrita no `Cargo.toml` (`1.9` aceita qualquer 1.x).

## Worldgen (parcial)

- `basalt-worldgen` no repositório do Basalt: GPL-3.0-only, Rust edição 2024, cerca de 47 mil linhas em 115 arquivos (Overworld, Nether, End, estruturas, árvores, ruído). O README do Basalt ainda diz que Nether e End não existem, embora o crate já tenha os módulos; tratar com cautela.
- Dependências: `basalt-protocol`, `bytes`, `flate2`, `md-5`, `serde`, `serde_json`. Nenhuma puxa OpenSSL.
- Falta decidir entre depender, copiar subset 2D ou portar, com benchmark em ARM64 e comparação com a seed 1.26.70. A análise está no rascunho `docs/adr/0006-avaliacao-basalt-worldgen.md`: recomendação preliminar é copiar o subset 2D, condicionada ao experimento com protótipo.

## Addon & Relay

- Basalt roda behavior packs em TypeScript contra um porte do `@minecraft/server` (mais `server-ui`, `server-net`, `common`, `server-admin`, `debug-utilities`, `server-gametest`).
- `world.seed` é `readonly seed: string` (texto, precisa de conversão cautelosa para 64 bits).
- Eventos nas typings: `playerPlaceBlock`, `playerBreakBlock`, `blockExplode`, `pistonActivate`, `liquidFlow`, `blockSpread`, `worldLoad`.
- `@minecraft/server-net` expõe HTTP e WebSocket, então o addon consegue conectar ao relay.
- Riscos: typings são da 1.26.60 e o alvo é 1.26.70; comportamento real de `BeforeEvents` e de eventos de líquido/pistão só se confirma em servidor real.

## Sync & Protocolo: lacunas entre `docs/protocol.md` e o código

1. `SyncTransport` só tem `poll_raw`; não há método para enviar `hello` nem `request_snapshot`. O app não consegue autenticar pelo contrato atual. (ADR)
2. `SyncConfig` existe, mas não há máquina de reconexão, backoff, heartbeat nem timeout; `ConnectionState::Error` não é alimentado pelos erros de transporte. (ADR para semântica de timeout e códigos de erro)
3. Não há transporte real (WebSocket/WSS ou HTTPS); só `MockTransport` nos testes.
4. `pending_deltas`/cursor: `since_timestamp_ms` existe no `Hello`, mas o estado não guarda o último timestamp aplicado para pedir só o que faltou.
5. Não há limite máximo de deltas por lote nem de tamanho de mensagem; lotes grandes ficam sem política. (ADR)
6. `WorldInfo` ignora `bedrock_version` e não há tratamento explícito para troca de mundo/seed (limpeza de cache e fila).
7. `poll_all` para no primeiro erro de decodificação; o comportamento desejado (descartar mensagem, derrubar sessão ou reconectar) precisa ser decidido. (ADR)
8. `PlayerSnapshot` substitui a lista inteira; não há validação de jogador duplicado nem de faixa de coordenadas.

## UI & Mapa: plano técnico para pinça e overlays

- Estado atual: `map_view.slint` tem um único `TouchArea` com arraste por um ponteiro e botões de zoom; o mapa chega como uma única `slint::Image` composta por `compose_viewport`. Não existe camada de overlay; o status e os waypoints já são propriedades Slint.
- Pinça: o `TouchArea` do Slint cobre um só dedo. O Slint 1.16 trouxe o `ScaleRotateGestureHandler`, que reconhece pinça com dois dedos e expõe `scale` (fator acumulado) e `center` (ponto médio entre os dedos). Como o `Cargo.toml` pede `slint = "1.9"` e não há `Cargo.lock`, o CI já resolveu 1.19.1; o Plano deve fixar a versão mínima em 1.16+ e versionar o `Cargo.lock` para não depender de sorte (mudança de dependência, exige ADR). O zoom deve manter fixo o ponto entre os dedos (ajustar `Camera` para ancorar no ponto médio, não só no centro).
- Overlays: desenhar jogadores e waypoints numa camada RGBA composta em `bm-map` (puro, testável) sobre o tile, ou como uma única camada vetorial reposicionada por projeção da `Camera`. Nunca um widget Slint por jogador ou chunk.
- Atualização: só redesenhar overlay quando `camera`, `players`, `waypoints` ou `SyncState` mudarem, evitando recompor tiles a cada quadro; o timer atual de 24 ms já existe para o worker.
- Tela: ligar status de conexão, lista de jogadores e dimensão ao `SyncState` real (hoje são estado local de UI).
- Falta: confirmar o gesto com dois dedos em aparelho real (precisa de APK) e custo por quadro.
