# ADR 0009 — Tiles e overlay direto no Slint (PASSO 1)

- **Status:** Proposto no PR de medição (aguarda teste em aparelho antes de integrar)
- **Data:** 2026-12-22
- **Donos:** UI & Mapa

## Contexto
A medição no aparelho mostrou que `sync_ui` levava ~17–53 ms por evento porque
`compose_viewport` recompunha a viewport inteira em CPU a cada arraste, zoom ou
atualização de pinça (116 tiles visíveis para um cache de 128). O overlay era
recomposto separadamente, mas custava apenas ~0,2 ms.

O ADR 0008 previa duas imagens empilhadas (tiles e overlay). O PASSO 1 mantém a
pureza de `bm-map` e a conversão de `TileBuffer` em `slint::Image`, mas muda a
composição para a própria cena Slint.

## Decisões
1. Cada tile vira um `slint::Image` uma única vez, ao chegar da worker thread,
   e é guardado num cache LRU de imagens na camada de UI (`TileImageCache`).
   O `TileBuffer` é descartado após a conversão.
2. O modelo `[MapTile]` contém `tx`, `tz` e a imagem; só é alterado quando um
   tile é inserido, despejado, invalidado ou o cache é limpo.
3. Arraste, zoom e pinça atualizam apenas propriedades de câmera no Slint. A
   projeção de cada tile é uma binding que arredonda as bordas esquerda/direita
   e superior/inferior a partir da mesma coordenada de mundo, garantindo que
   tiles vizinhos compartilhem a borda (sem frestas).
4. Coordenadas de câmera e marcadores são enviadas como `int` de tile mais
   fração local `[0, 256)` para não perder precisão no `float` de 32 bits do
   Slint em mundos distantes.
5. Jogadores e waypoints viram elementos Slint (círculo e losango) filtrados
   pela dimensão ativa; os modelos só mudam quando jogadores, waypoints ou
   dimensão mudam.
6. `compose_viewport` e `compose_overlay` continuam em `bm-map` (puros e
   testados), mas não são chamados no caminho interativo.
7. A capacidade do cache é calculada pelo tamanho lógico da viewport no zoom
   mínimo (`MIN_ZOOM = 0.5`), com margem de alinhamento e um anel de 1 tile por
   lado reservado para o futuro PASSO 2 (`recommended_cache_capacity`):
   - 412×820: 70 tiles = 17,5 MiB de pixels RGBA (até ~35 MiB com a cópia de
     textura do renderizador).
   - 1024×1366 (caso de 117 tiles visíveis): 168 tiles = 42 MiB de pixels RGBA
     (até ~84 MiB com a cópia de textura).
   Cada tile tem `256×256×4 = 262_144` bytes. A HUD `perf-probe` mostra
   `tiles usado/capacidade` e `quadro` (tempo de renderização) e `passo`
   (intervalo entre quadros).

## Consequências
- O custo por evento de arraste/zoom/pinça cai para atualização de câmera,
  verificação dos tiles visíveis e bindings de layout do Slint.
- O número de imagens ativas passa a depender do cache dimensionado pela tela;
  em telas grandes o consumo de memória cresce em relação ao limite fixo de 128.
- O PASSO 2 (anel de prefetch) e o PASSO 3 (níveis de escala) ficam fora deste
  PR; o anel apenas reserva capacidade.
