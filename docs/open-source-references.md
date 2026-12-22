# Referências Open Source e Licenças

Este documento registra os projetos analisados durante o planejamento do `basalt-map`, o que cada um oferece e como respeitar suas licenças.

| Projeto | Licença | Relevância para o `basalt-map` |
|---|---|---|
| [`basalt-software/basalt-bds-software`](https://gitlab.com/basalt-software/basalt-bds-software) (`crates/basalt-worldgen`) | `GPL-3.0-only` | Geração de mundo Bedrock em **Rust** (compatível com a versão do Basalt). Referência de geração Bedrock e fonte potencial para um subconjunto 2D. A API `surface_at`/`biome_at` atual passa pelo terreno e depende de dados externos; ainda não foi adaptada para `bm-worldgen`. |
| [`slint-ui/slint`](https://github.com/slint-ui/slint) e [`slint-ui/slint-rust-template`](https://github.com/slint-ui/slint-rust-template) | `GPL-3.0-only` (ou comercial) | Framework de UI declarativa usado em `bm-app`, com backend `android-activity` 0.6 e live preview para `.slint`. |
| [`Cubitect/cubiomes`](https://github.com/Cubitect/cubiomes) | `MIT` | Biblioteca C de referência para geração rápida de biomas e busca de seeds (focada em Java Edition; útil como referência algorítmica e de arquitetura de performance). |
| [`bedrock-dev/MCBEStructureFinder`](https://github.com/bedrock-dev/MCBEStructureFinder) | `MIT` | Localização de estruturas específica para **Minecraft Bedrock Edition** (referência para a Fase 3). |
| **Bedrockified** (Earthcomputer) | Open source | Pesquisa comunitária sobre algoritmos de geração e estruturas do Bedrock (referência técnica para validar divergências Bedrock vs Java). |
| **mcseedmap.net** | Web/referência | Referência de UX/arquitetura cliente-side para visualização rápida de seed map combinando biomas e estruturas. |
| **MipMap** (Endstone) | `MIT` | Referência de protocolo simples de mapa ao vivo (envio de blocos/superfície + jogadores/skin), inspiração para o plugin Basalt inicial. |
| **endstone-live-map** | `MIT` | Referência de fila/deduplicação/debounce de blocos sujos e uso opcional de Cloudflare R2/Worker como camada de distribuição. |

## Cuidados de licença

- Como o `basalt-map` é licenciado sob **`GPL-3.0-only`**, ele é compatível tanto com o uso gratuito do **Slint (GPLv3)** quanto com eventual adaptação de código **`GPL-3.0-only`** (`basalt-worldgen`) e **`MIT`** (`cubiomes`, `MCBEStructureFinder`).
- Sempre preserve os avisos de copyright originais ao adaptar qualquer algoritmo ou código externo.

## Adapted code and attribution

No `basalt-worldgen` or `helix-bedrock/worldgen` source has been copied into this repository yet. The `basalt-2d` feature currently exposes only a placeholder-backed integration skeleton. Any future adapted files must retain their original Helix/Basalt copyright headers and GPL-3.0-only notices.


### Crédito e escopo de adaptação

Até 2026-12-22, nenhum código do `basalt-worldgen` foi copiado ou adaptado em `bm-worldgen`; por isso não há cabeçalho de copyright upstream em arquivos Rust deste crate. Qualquer adaptação futura deve preservar os avisos de copyright do Helix/Basalt e incluir o aviso GPL-3.0-only no cabeçalho de cada arquivo adaptado. O crate upstream completo não deve ser incluído apenas para obter consultas de superfície; o corte 2D e os dados mínimos ainda precisam ser identificados e validados.
