# Experimento do worldgen (ADR 0006)

Crate isolado, fora do workspace principal, que mede o custo de amostrar o `basalt-worldgen`
do servidor Basalt. Serve para aceitar ou recusar a opção 2 do ADR 0006 (copiar o subset 2D)
com números em vez de estimativa.

## O que mede

- tempo de carga dos dados `data/1.26.70`;
- tempo e microssegundos por amostra de `Generator::surface_at` numa grade N×N;
- tempo e microssegundos por amostra de `Generator::biome_at`;
- hashes estáveis dos resultados (para comparar execuções e seeds);
- pico de memória do processo (`VmHWM`).

O runner do GitHub Actions é x86_64; os números servem como referência, não como medida de
ARM64. Para o número de celular, rodar o mesmo binário num dispositivo ARM64.

## Como rodar

O workflow manual `Worldgen Probe` clona o Basalt e executa o probe:

```sh
gh workflow run worldgen-probe.yml -f seed=123456789 -f size=256
gh run watch
gh run download <run-id> -n worldgen-probe-result
```

Localmente, com o Basalt clonado em `.cache/basalt-bds-software`:

```sh
cargo run --release --manifest-path experiments/worldgen-probe/Cargo.toml -- \
  123456789 .cache/basalt-bds-software/data/1.26.70 256
```

## Critério de aceite do ADR 0006

- custo por tile 256×256 compatível com geração em segundo plano no celular;
- `surface_at`/`biome_at` dispensam gerar o chunk completo;
- hash de uma seed conhecida igual ao do servidor Basalt 1.26.70 real (ainda falta uma
  referência gravada do servidor).
