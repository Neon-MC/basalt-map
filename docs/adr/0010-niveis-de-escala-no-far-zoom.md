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
2. `compose_tile` no nível `N` cobre `256 << N` blocos e mantém o mesmo custo
   do nível `0` (revisão 3.1, ver abaixo):
   - todos os níveis amostram uma grade fixa de `65×65` células de `4×4`
     blocos, com passo de `2^N` células entre amostras (`4 · 2^N` blocos por
     amostra);
   - cada amostra pinta um bloco de `4×4` pixels, então cada pixel cobre
     `2^N` blocos (1, 2, 4 ou 8);
   - deltas de bloco são projetados no pixel do nível (`bloco / 2^N`).
3. A câmera escolhe o nível por `tile_level_for_zoom` com histerese:
   engrossa quando o tile cai abaixo de `128 px` de tela e refina quando passa
   de `288 px` (faixa morta maior que 2× para não trocar de nível a cada
   pequeno movimento). Assim o tile ativo nunca fica menor que `128 px` (ao
   refinar, o novo tile tem pelo menos `144 px`), que é o pior caso já usado
   por `recommended_cache_capacity`; o zoom mínimo desce para
   `0.0625 px/bloco` (`2048 × 0.0625 = 128 px`) sem estourar o cache.
4. Enquanto os tiles do novo nível são gerados, os tiles de outros níveis que
   estiverem em cache continuam na tela (escalados por `factor = 1 << level`)
   como reserva (`fallback-tiles`), desenhados do mais grosso (fundo) para o
   mais fino (topo) por baixo do nível ativo. Se o zoom atravessar 0→1→2→3 de
   uma vez, o nível 0 (ou o mais fino disponível) fica na tela até o nível 3
   chegar. Quando não falta nenhum tile visível do nível ativo, a reserva é
   descartada. Resultados em voo de um nível que saiu da tela são ignorados.
5. O anel de prefetch (1 tile) e a prioridade "visíveis primeiro" continuam
   valendo para o nível ativo. Deltas recebidos invalidam o tile em todos os
   níveis que cobrem o tile base afetado.
6. `FileTileDiskCache` mantém o layout antigo para o nível `0`
   (`.../seed_{seed}/{dimensão}/{tx}_{tz}.rgba`) e grava níveis mais grossos em
   `coarse-v2/lN` (`.../coarse-v2/l{level}/{tx}_{tz}.rgba`), sem exigir
   limpeza do cache já existente no aparelho. O `v2` isola os tiles grossos da
   amostragem antiga (129²/257²) usada no primeiro APK de teste.
7. Memória: cada tile continua com `256 KiB` de pixels RGBA. Durante a troca de
   nível o cache dobra de capacidade (nível ativo + reserva dos níveis
   anteriores, que somada não passa do cache anterior) e volta ao tamanho base
   assim que a reserva é descartada:
   - 412×820: 70 tiles = 17,5 MiB (até ~35 MiB com cópia de textura); em troca,
     140 tiles = 35 MiB (até ~70 MiB).
   - 1024×1366: 168 tiles = 42 MiB (até ~84 MiB); em troca, 336 tiles = 84 MiB
     (até ~168 MiB).
   A HUD `perf-probe` passa a mostrar `nível N` junto de `tiles usado/capacidade`
   e MiB.

## Revisão 3.1 (após teste em aparelho do primeiro APK)
O primeiro APK do PASSO 3 (commit `9c35d75`) amostrava `129²`/`257²` células
nos níveis 1–3: até 16× mais trabalho por tile que o nível 0. No aparelho isso
apareceu como `sem_cache` alto durante o pan no nível 3 e áreas pretas até os
tiles chegarem; numa pinça que atravessava vários níveis, a reserva vazia
também deixava a tela preta. A revisão 3.1:
- troca a amostragem para a grade fixa de `65×65` em todos os níveis (custo de
  geração igual ao do nível 0; níveis afastados ficam com blocos de `4×4`
  pixels, mais "blocados");
- mantém como reserva todos os níveis em cache, não só o imediatamente
  anterior;
- move os níveis grossos para `coarse-v2/lN` para ignorar tiles gerados com a
  amostragem antiga.

## Revisão 3.2 (velocidade de carregamento no aparelho)
Depois do 3.1, o gargalo restante deixou de ser a amostragem e passou a ser a
fila: um único `bm-tile-worker` gerava os tiles um por vez, com a gravação em
disco no mesmo fluxo. A revisão 3.2:
- troca a thread única por um pool de `N = mínimo(4, núcleos - 1)` trabalhadores
  (pelo menos 1), deixando um núcleo para a UI e o sync; o limite de pedidos em
  voo vira `2N`, para todos os trabalhadores ficarem ocupados entre duas
  drenagens de resultados;
- compartilha uma única instância do `Generator` Bedrock em `Arc` entre os
  trabalhadores: o adaptador `Basalt2dGenerator` agora tira o `Arc` sob a trava
  e amostra fora dela (o `Generator` do Basalt já tem caches internos seguros
  para várias threads), sem multiplicar a memória do motor por trabalhador;
- move a gravação dos tiles novos em disco para uma thread própria com fila
  limitada (32 tiles); se a fila encher, a gravação é descartada e o tile
  continua chegando à UI (o cache é recriado no próximo uso se preciso);
- adiciona uma época de trabalho (`bump_epoch`) incrementada ao trocar de nível,
  seed ou dimensão. Pedidos enfileirados ou em voo de uma época antiga são
  descartados pelo trabalhador sem amostrar nem gravar, e voltam à UI como
  cancelados para liberar o contador de pedidos em voo.

Testes: `worker_count_for_cores` (núcleos → trabalhadores), amostragem
concorrente real com dois trabalhadores e persistência assíncrona, e
cancelamento por época sem amostrar nenhuma célula. O benchmark manual
`benchmark_real_generator_throughput` (ignorado por padrão) mede tiles/s com
1 e 4 trabalhadores usando o gerador real.

## Consequências
- É possível afastar o zoom até `0.0625 px/bloco` mantendo dezenas de tiles
  visíveis em vez de centenas, com custo de geração por tile igual ao do nível
  0 em qualquer nível.
- Nos níveis 1–3 cada amostra cobre `4 · 2^N` blocos pintados em `4×4` pixels,
  então o mapa afastado é mais "blocado" que o nível 0; construções pequenas só
  ficam nítidas ao aproximar o zoom.
- Deltas em níveis grossos aparecem no pixel correspondente (`2^N` blocos por
  pixel).
