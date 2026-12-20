# Quadro de tarefas da equipe

Atualizado pelo Tech Lead. Uma linha por tarefa: dono, branch e status.
Branch da tarefa: `feat/<escopo>`, `fix/<escopo>`, `docs/<escopo>` ou `chore/<escopo>`.
Só o Tech Lead aprova e faz merge (`gh pr merge --squash`) depois do CI verde.

## Em andamento — Sprint 0

| Tarefa | Dono | Branch | Status | Bloqueio |
|---|---|---|---|---|
| Quadro da equipe e seção 7 do `AGENTS.md` | Tech Lead | `docs/team-board` | PR aberto | Nenhum |
| Revisar CI, `android.yml` e wrapper do Gradle | Android, CI & QA | a definir | Análise | Nenhum |
| ADR 0006: avaliar `basalt-worldgen` | Worldgen | a definir | Análise | Nenhum |
| Viabilidade da API de plugins do Basalt | Addon & Relay | a definir | Análise | Nenhum |
| Lacunas de `docs/protocol.md` vs `bm-protocol` | Sync & Protocolo | a definir | Análise | Nenhum |
| Plano técnico de pinça e overlays | UI & Mapa | a definir | Análise | Nenhum |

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
