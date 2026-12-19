# ADR 0002 — Modelo Híbrido Seed + Deltas

- **Status:** Aceito
- **Data:** 2026-12-19

## Contexto
No modelo tradicional do MipMap, o servidor precisa varrer e enviar cada chunk carregado (`256` colunas por chunk), consumindo CPU e banda mesmo para terrenos virgens que nunca foram alterados por jogadores.

## Decisão
O servidor Basalt enviará apenas:
1. A **`seed`** do mundo (`world.seed` via `WorldInfo`),
2. Os **deltas incrementais** (blocos efetivamente alterados via `DeltaBatch`),
3. O **snapshot de jogadores** (`PlayerSnapshot`).

O aplicativo gera a camada base localmente pela seed (`bm-worldgen`) e aplica os deltas reais por cima (`bm-map` + `bm-storage`, resolução LWW por `updated_at_ms`).

## Consequências
- **Positivas:** redução drástica de tráfego e carga no servidor, além de permitir visualização offline do mapa pela seed.
- **Cuidados:** exige um gerador Bedrock suficientemente fiel em `bm-worldgen` na Fase 3 (priorizando `basalt-worldgen` em vez de geradores Java-only).
