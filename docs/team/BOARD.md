# Quadro de tarefas da equipe

Atualizado pelo Tech Lead. Uma linha por tarefa: dono, branch e status.
Branch da tarefa: `feat/<escopo>`, `fix/<escopo>`, `docs/<escopo>` ou `chore/<escopo>`.
Só o Tech Lead aprova e faz merge (`gh pr merge --squash`) depois do CI verde.

## Sprint 0 — concluído (ver `docs/team/SPRINT-0.md`)

| Tarefa | Dono | Branch / PR | Status | Bloqueio |
|---|---|---|---|---|
| Revisar CI, `android.yml` e wrapper do Gradle | Android, CI & QA | PRs #3, #4 e #9 | Concluída (wrapper, `workflow_dispatch`, cache e proteção da `main`) | Nenhum |
| ADR 0006: avaliar `basalt-worldgen` | Worldgen | PR #6 | Concluída | Nenhum |
| Viabilidade da API de plugins do Basalt | Addon & Relay | relatório em `SPRINT-0.md` | Concluída pelo Tech Lead | Nenhum |
| Lacunas de `docs/protocol.md` vs `bm-protocol` | Sync & Protocolo | relatório em `SPRINT-0.md`, ADR 0007 (PR #7) | Concluída | Nenhum |
| Plano técnico de pinça e overlays | UI & Mapa | relatório em `SPRINT-0.md`, ADR 0008 (PR #7) | Concluída | Nenhum |

Sprints 0 já integrados: PR #1 (board e regras), PR #2 (build da `main`), PR #3 e PR #4 (workflow Android).

## Sprint 1 — em andamento

| Tarefa | Dono | Branch / PR | Status | Bloqueio |
|---|---|---|---|---|
| Transporte WebSocket/WSS atrás da feature `ws` | Sync & Protocolo | PR #13 | Integrado; CI verde | Ligar à sessão do `bm-app` e validar WSS em aparelho real |
| Esqueleto do addon TypeScript e check no CI | Addon & Relay | PR #11 | Integrado; CI verde | Implementação do protocolo v1 pendente |
| Pinça de 2 dedos e camada de overlays | UI & Mapa | PR #10 | Integrado; CI verde | Confirmar gesto em aparelho real |
| Gradle wrapper, `workflow_dispatch` e cache | Android, CI & QA | PR #9 | Integrado; proteção da `main` ativada | Teste do APK em aparelho real |
| Benchmark do `basalt-worldgen` | Worldgen | PR #6, PR #12, PR #14 | Probe 256×256 na `main` verde: 483,4 ms superfície, 102,5 ms bioma, pico de 24 MB | Decidir opção do ADR 0006; medir em ARM/Android real |

Notas:
- Contrato de sync e de pinça/overlays: ADRs 0007 e 0008 (PR #7).
- `main` protegida: PR obrigatório, checks `Rust Core (fmt, clippy, test)`, `Slint Desktop Check`, `Addon TypeScript Check` e `bm-sync WebSocket Integration Tests` verdes, sem force push nem exclusão.

## Sprint 2 — concluído

| Tarefa | Dono | Branch / PR | Status | Pendência |
|---|---|---|---|---|
| Protótipo 2D do worldgen atrás de feature flag `basalt-2d` | Worldgen | PR #16 | Integrado; CI verde (esqueleto placeholder + números na ADR 0006) | Porte real do algoritmo Bedrock e medição em ARM/Android |
| Reconexão do WebSocket com backoff 1–30 s e testes de limites | Sync & Protocolo / Tech Lead | PR #18 | Integrado; CI verde (retry com hello/cursor, LWW fora de ordem, token curto, lote >1024 e quadro >1 MiB) | Heartbeat de rede do app e validação WSS em aparelho real |
| UI ligada ao `SyncState` real em thread de sync | UI & Mapa | PR #19 | Integrado; CI verde (status, jogadores, dimensão, seed, deltas e configurações) | Token ainda em settings; Keystore e gesto em aparelho real pendentes |
| Validação do APK no CI e job dedicado de ws | Android, CI & QA | PR #17 | Integrado; CI verde (`unzip -l` + `aapt dump badging`, `bm-sync WebSocket Integration Tests`) | Teste em aparelho real |
| Backlog por cursor, validação de hello e eventos de bloco no addon | Addon & Relay / Tech Lead | PR #20 | Integrado; CI verde (`DeltaBacklog` 4096, lotes de 1024, `playerBreakBlock` → `air`) | Validar no Basalt/BDS real; bloco original de break fora do subset de typings |

Notas:
- Proteção da `main` agora exige também `bm-sync WebSocket Integration Tests`; `Build APK (arm64-v8a)` roda em PRs que tocam `crates/`, `android/`, `Cargo.*` ou o workflow Android.
- Itens de Sprint 2 sem código de produção do Worldgen: ver pendências acima.

## Sprint 3 — geração real do terreno (em andamento)

| Tarefa | Dono | Branch / PR | Status | Pendência |
|---|---|---|---|---|
| Sombra de relevo no tile pela altura do vizinho noroeste | UI & Mapa | PR #24 | Integrado; CI verde | Só aparece com relevo real; depende do gerador Overworld |
| Auditoria do corte 2D e limite do `basalt-worldgen` | Worldgen | PR #25 | Integrado; CI verde (ADR 0006 e referências) | Porte real depende da extração upstream |
| Cache de tiles isolado por versão do gerador (v2) | UI & Mapa | PR #27 | Integrado; CI verde | Nenhuma |
| Motor Basalt upstream vendorizado e dados 1.26.70 atrás de `basalt-2d` | Worldgen | PR #28 | Integrado; CI verde (`Basalt 2D Feature Check`) | Adaptador real e embutimento dos dados no binário |
| Check de CI para a feature `basalt-2d` e fmt restrito ao workspace | Android, CI & QA | PRs #29 e #30 | Integrados; CI verde e check `Basalt 2D Feature Check` obrigatório na `main` | Nenhuma |
| Adaptador `WorldGenerator` real do Overworld e dados embutidos | Worldgen | a definir | Em andamento (slice 2) | Validar contra servidor Basalt 1.26.70 real e medir em ARM/Android |

Notas:
- O `ChunkLoader` tem apenas um classificador aproximado por ruído próprio; não é usado como fonte de fidelidade Bedrock.
- `basalt-2d` continua desligada por padrão; o app segue no placeholder até o adaptador entrar.

## Regras

- Um dono por pasta; quem não é dono pede mudança pelo Tech Lead.
- Contrato antes de código: `bm-core`, `bm-protocol` ou grafo de dependência exige ADR.
- Nada de compilar localmente: tudo passa pelo GitHub Actions.

## PASSO 1 — renderização direta de tiles no Slint (PR de medição/perf, em andamento)

| Tarefa | Dono | Branch / PR | Status | Pendência |
|---|---|---|---|---|
| Tiles como `slint::Image` direto na cena, overlay em elementos Slint, cache dimensionado por tela + anel, HUD com tempo de quadro | UI & Mapa | `perf/measure-map-ui` (PR #36) | Implementado; aguarda CI verde e teste no aparelho | Validar metas (<4 ms médio, sem picos >16 ms) e APK novo; não integrar na `main` antes do teste |
