# ADR 0010 — Níveis de escala para zoom afastado (PASSO 3)

- **Status:** Aceito (aguarda teste em aparelho antes de integrar)
- **Data:** 2026-12-25
- **Donos:** UI & Mapa

## Contexto
Depois do PASSO 1 (tiles diretos no Slint) e do PASSO 2 (anel de prefetch), cada
tile cobre sempre `256` blocos e o zoom mínimo ficava em `0.5 px/bloco` para
manter a tela dentro do cache. Isso limita a visão afastada a ~128 blocos por
lado em um celular.

O PASSO 3 adiciona níveis de escala mais grossos para permitir afastar o mapa
sem aumentar o número de tiles visíveis nem o custo de composição.

## Decisões
1. `TileKey` ganha `level: u8` (`0` = 256 blocos/tile, `1` = 512, `2` = 1024,
   `3` = 2048; `MAX_TILE_LEVEL = 3`). Os tiles continuam `256×256` RGBA; a
   coordenada `pos` passa a ser a grade do nível (`div_euclid`).
2. `compose_tile` no nível `N` cobre `256 << N` blocos:
   - níveis `1` e `2` continuam amostrando células de `4×4` blocos
     (`129×129` e `257×257` amostras), pintando `2×2` ou `1` pixel por célula;
   - nível `3` amostra uma célula a cada `2` células (`8` blocos/pixel);
   - deltas de bloco são projetados no pixel do nível (`bloco / 2^N`).
3. A câmera escolhe o nível por `tile_level_for_zoom` com histerese:
   engrossa quando o tile cai abaixo de `128 px` de tela e refina quando passa
   de `288 px` (faixa morta maior que 2× para não trocar de nível a cada
   pequeno movimento). Assim o tile ativo nunca fica menor que `128 px` (ao
   refinar, o novo tile tem pelo menos `144 px`), que é o pior caso já usado
   por `recommended_cache_capacity`; o zoom mínimo desce para
   `0.0625 px/bloco` (`2048 × 0.0625 = 128 px`) sem estourar o cache.
4. Enquanto os tiles do novo nível são gerados, os tiles do nível anterior
   continuam na tela (escalados por `factor = 1 << level`), desenhados por baixo
   do nível ativo (`fallback-tiles`). Quando não falta nenhum tile visível do
   nível ativo, o fallback é descartado. Resultados em voo de um nível que saiu
   da tela são ignorados.
5. O anel de prefetch (1 tile) e a prioridade "visíveis primeiro" continuam
   valendo para o nível ativo. Deltas recebidos invalidam o tile em todos os
   níveis que cobrem o tile base afetado.
6. `FileTileDiskCache` mantém o layout antigo para o nível `0`
   (`.../seed_{seed}/{dimensão}/{tx}_{tz}.rgba`) e grava níveis mais grossos em
   subpastas `lN` (`.../l{level}/{tx}_{tz}.rgba`), sem exigir limpeza do cache
   já existente no aparelho.
7. Memória: cada tile continua com `256 KiB` de pixels RGBA. Durante a troca de
   nível o cache dobra de capacidade (nível ativo + fallback do anterior) e
   volta ao tamanho base assim que o fallback é descartado:
   - 412×820: 70 tiles = 17,5 MiB (até ~35 MiB com cópia de textura); em troca,
     140 tiles = 35 MiB (até ~70 MiB).
   - 1024×1366: 168 tiles = 42 MiB (até ~84 MiB); em troca, 336 tiles = 84 MiB
     (até ~168 MiB).
   A HUD `perf-probe` passa a mostrar `nível N` junto de `tiles usado/capacidade`
   e MiB.

## Consequências
- É possível afastar o zoom até `0.0625 px/bloco` mantendo dezenas de tiles
  visíveis em vez de centenas.
- Tiles de nível 1–3 têm custo de amostragem maior que o nível 0 (mais células
  por tile), pago na worker thread e cacheado em disco; o nível 0 permanece
  inalterado.
- Deltas em níveis grossos aparecem no pixel correspondente (`2^N` blocos por
  pixel), então construções pequenas só ficam nítidas ao aproximar o zoom.
