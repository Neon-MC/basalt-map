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
- `main` protegida: PR obrigatório, checks `Rust Core (fmt, clippy, test)`, `Slint Desktop Check` e `Addon TypeScript Check` verdes, sem force push nem exclusão.

## Regras

- Um dono por pasta; quem não é dono pede mudança pelo Tech Lead.
- Contrato antes de código: `bm-core`, `bm-protocol` ou grafo de dependência exige ADR.
- Nada de compilar localmente: tudo passa pelo GitHub Actions.
