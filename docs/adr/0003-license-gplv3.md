# ADR 0003 — Licença GPL-3.0-only

- **Status:** Aceito
- **Data:** 2026-12-19

## Contexto
As principais dependências/referências do projeto têm as seguintes licenças:
- **Slint:** `GPL-3.0-only` (opção open source gratuita) ou licenças comerciais.
- **`basalt-worldgen` (Basalt):** `GPL-3.0-only`.
- **`cubiomes` e `MCBEStructureFinder`:** `MIT`.

## Decisão
Licenciar o `basalt-map` sob **`GPL-3.0-only`**.

## Consequências
- Compatibilidade total com Slint (sem custo de licença comercial) e com eventual adaptação/uso direto de código `GPL-3.0-only` do `basalt-worldgen` ou `MIT` do ecossistema `cubiomes`.
