# ADR 0006 — Avaliação do `basalt-worldgen` para a geração Bedrock pela seed

- **Status:** Aceito para protótipo 2D incremental (2026-12-21)
- **Data:** 2026-12-20
- **Dono:** Worldgen (análise consolidada pelo Tech Lead a partir do clone do Basalt)

## Contexto
A Fase 3 quer substituir o `PlaceholderWorldGenerator` por geração Bedrock real pela seed, mantendo o contrato `WorldGenerator { sample_surface(seed, dimension, x, z) -> SurfaceSample }`. O crate `basalt-worldgen`, do repositório `gitlab.com/basalt-software/basalt-bds-software`, é a referência mais próxima do vanilla.

## O que foi verificado no clone
- **Licença:** GPL-3.0-only no workspace do Basalt, compatível com o projeto. O crate é um porte do `helix-bedrock/worldgen`, também GPL-3.0; avisos de copyright de ambos precisam ser preservados.
- **Idioma e edição:** Rust `edition = "2024"`, enquanto o nosso workspace está em `edition = "2021"` com MSRV `1.83`. Edição 2024 exige uma toolchain mais nova (Rust 1.85 ou superior); isso vale para o crate e para o `basalt-protocol`, que ele importa para tags NBT.
- **Tamanho:** cerca de 47 mil linhas em 115 arquivos Rust. Overworld concentra a maior parte (~28,8 mil linhas), seguido de Nether (~4,4 mil), estruturas (~3,7 mil), End (~1,8 mil), ruído (~1,1 mil) e biomas (~1 mil).
- **Dependências externas:** `bytes`, `flate2` (com `zlib-rs`), `md-5`, `serde`, `serde_json`, além do `basalt-protocol` (que puxa `bytes`, `snap`, `thiserror`). Nenhuma usa OpenSSL.
- **Dados em tempo de execução:** `Generator::new(seed, data: &Path)` exige um diretório `data/1.26.70` no disco. Só `vanilla/worldgen` tem ~1,5 MB em 89 arquivos, além de `vanilla/structures`, `jigsaw`, definições de bioma e `blocks`. No Android isso teria de virar asset do APK ou tabela embutida em tempo de compilação.
- **Estado real:** os módulos `nether` e `end` existem no código, embora o README do Basalt diga que ainda não há Nether nem End. Tratar o README como desatualizado.
- **API útil para nós:** o `Generator` é pensado para servidor: gera chunks completos (`Generated` com blocos, biomas, água, entidades, mobs), tem build-ahead em threads e orçamento de memória. Existe `surface_at(x, z)` e `biome_at(x, y, z)`, mas o mapeamento de cada coluna para o nosso `SurfaceSample` (bioma + bloco de topo + altura) precisa ser escrito e validado.
- **Versão alvo:** o README do Basalt fala em protocolo 2225 (Bedrock 1.26.60); o diretório de dados já é `1.26.70`. A fidelidade à 1.26.70 tem de ser medida contra um servidor real.

## Opções
1. **Depender do crate inteiro:** menos código nosso, mas traz edição 2024, `basalt-protocol`, geração de chunks completos e arquivos de dados em runtime, com custo de APK e de memória ainda desconhecidos.
2. **Copiar um subconjunto 2D (bioma + altura de superfície):** parte do ruído, biomas e relevo do `overworld`, com copyright preservado. Mais trabalho de adaptação, mas cabe no contrato puro do `bm-worldgen` e tende a custo menor por tile no celular.
3. **Portar/reescrever:** maior esforço e maior risco de divergência de seed.

## Recomendação preliminar
Seguir com a opção 2, **mas só depois de um experimento que a comprove**: um protótipo atrás de feature flag medindo tempo por tile 256×256 e comparando amostras de uma seed conhecida com o servidor Basalt real. A decisão final depende desses números.

## Decisão e medições
A decisão é avançar com o subconjunto 2D atrás da feature flag `basalt-2d`, desligada por padrão, mantendo `WorldGenerator` intacto. O esqueleto inicial ainda delega ao placeholder e não representa fidelidade Bedrock; serve apenas para validar integração/compilação antes do porte algorítmico.

O probe para seed `123456789`, 256×256, no runner Ubuntu mediu carregamento de 98,2 ms, superfície em 483,4 ms (7,376 µs/amostra), bioma em 102,5 ms (1,563 µs/amostra) e pico de 24 MB. Esses valores medem o crate Basalt completo com dados externos, não o protótipo nem Android/ARM.

## O que falta para aceitar este ADR
- Benchmark em ARM64/Android: tempo por tile 256×256 e memória. A referência Ubuntu já foi medida conforme acima.
- Verificar a toolchain necessária para edição 2024 no CI e no Android (NDK + Rust).
- Comparar altura e bioma de uma seed real com o servidor Basalt 1.26.70.
- Confirmar se a saída de `surface_at`/`biome_at` dispensa gerar o chunk completo (impacto direto no custo).

## Consequências
- Se a opção 2 vencer: `bm-worldgen` continua puro e com o trait atual; os dados de bioma entram embutidos no crate; copyright do Helix e do Basalt fica no cabeçalho dos arquivos adaptados e em `docs/open-source-references.md`.
- Se a opção 1 vencer: será preciso ADR complementar sobre MSRV/edição e sobre como os dados chegam ao Android.
