# Addon Basalt (`basalt-map`)

Este diretório hospedará o plugin TypeScript para o servidor **Basalt (Bedrock 1.26.70)** responsável por enviar:

1. `world_info` (nome do servidor, **`world.seed`**, dimensão padrão e versão do Bedrock);
2. `delta_batch` (apenas blocos efetivamente alterados em `playerPlaceBlock`, `playerBreakBlock`, `blockExplode`, `pistonActivate`, `liquidFlow` e `blockSpread`);
3. `player_snapshot` (jogadores online, coordenadas e `xuid` / avatar).

O código completo do addon será migrado e adaptado para o protocolo `v1` definido em [`docs/protocol.md`](../docs/protocol.md) na próxima fase do roadmap.
