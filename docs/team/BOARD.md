# Quadro de tarefas da equipe

Atualizado pelo Tech Lead. Uma linha por tarefa: dono, branch e status.
Branch da tarefa: `feat/<escopo>`, `fix/<escopo>`, `docs/<escopo>` ou `chore/<escopo>`.
Só o Tech Lead aprova e faz merge (`gh pr merge --squash`) depois do CI verde.

## Sprint 0 — concluído (ver `docs/team/SPRINT-0.md`)

| Tarefa | Dono | Branch / PR | Status | Bloqueio |
|---|---|---|---|---|
| Revisar CI, `android.yml` e wrapper do Gradle | Android, CI & QA | PRs #3 e #4 | CI verde e APK gerado; wrapper, `workflow_dispatch` e cache pendentes | Agente fora do ar (provedor) |
| ADR 0006: avaliar `basalt-worldgen` | Worldgen | a definir | Análise parcial (tamanho, licença, dependências) | Agente fora do ar (provedor) |
| Viabilidade da API de plugins do Basalt | Addon & Relay | relatório em `SPRINT-0.md` | Concluída pelo Tech Lead | Agente fora do ar (provedor) |
| Lacunas de `docs/protocol.md` vs `bm-protocol` | Sync & Protocolo | relatório em `SPRINT-0.md` | Concluída pelo Tech Lead | Agente fora do ar (provedor) |
| Plano técnico de pinça e overlays | UI & Mapa | relatório em `SPRINT-0.md` | Esboço pelo Tech Lead | Agente fora do ar (provedor) |

Sprints 0 já integrados: PR #1 (board e regras), PR #2 (build da `main`), PR #3 e PR #4 (workflow Android).

## Planejado — Sprint 1 (depende de aprovação do Tech Lead)

| Tarefa | Dono | Branch | Status | Bloqueio |
|---|---|---|---|---|
| Transporte WebSocket + servidor falso nos testes | Sync & Protocolo | a definir | Planejado | Sprint 0 |
| Esqueleto do addon com `world_info` e `heartbeat` | Addon & Relay | a definir | Planejado | Relatório de viabilidade |
| Pinça de 2 dedos + overlays de jogadores e waypoints | UI & Mapa | a definir | Planejado | Sprint 0 |
| Gradle wrapper + cache no CI | Android, CI & QA | a definir | Planejado | Sprint 0 |
| Protótipo de bioma + altura atrás do trait | Worldgen | a definir | Planejado | ADR 0006 |

## Regras

- Um dono por pasta; quem não é dono pede mudança pelo Tech Lead.
- Contrato antes de código: `bm-core`, `bm-protocol` ou grafo de dependência exige ADR.
- Nada de compilar localmente: tudo passa pelo GitHub Actions.
