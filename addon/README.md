# Addon Basalt (`basalt-map`)

Behavior pack em TypeScript para o servidor **Basalt (Bedrock 1.26.70)** que envia ao relay do `basalt-map`, pelo protocolo `v1` de [`docs/protocol.md`](../docs/protocol.md):

1. `world_info` (nome do servidor, `world.seed` convertida de string para inteiro de 64 bits sem perda de precisão, dimensão padrão e versão do Bedrock);
2. `delta_batch` em `playerPlaceBlock`, `playerBreakBlock`, `blockExplode`, `pistonActivate`, `blockSpread` e `liquidFlow`, com fila limitada (4096 posições, coalescidas por posição) e lotes de no máximo 1024 deltas;
3. `player_snapshot` a cada 2 s e `heartbeat` a cada 15 s, conforme a ADR 0007;
4. reconexão com backoff exponencial de 1 s a 30 s e novo envio de `world_info`/snapshot quando o relay pede (`hello` ou `request_snapshot`). Um `hello` com `since_timestamp_ms` também reenvia, em lotes de até 1024, os deltas do backlog limitado (4096 posições, a mais recente por posição) com `updated_at_ms` maior que o cursor. `hello` com versão diferente de 1, token ausente/curto ou cursor inválido é ignorado.
5. `playerBreakBlock` reporta a posição como `minecraft:air`; o bloco original não é exposto pelo subset de typings usado no typecheck.

## Estrutura

- `src/protocol.ts`: codificação das mensagens do protocolo v1 e validação da seed.
- `src/queue.ts`: fila de deltas com capacidade máxima e coalescência.
- `src/main.ts`: ligação com `@minecraft/server` e `@minecraft/server-net`.
- `src/minecraft.d.ts`: subset mínimo das typings do Basalt usado só no typecheck.
- `test/`: testes unitários (Node 22 com `node --test`).
- `manifest.json`: manifesto do behavior pack.

## Desenvolvimento

Requer Node 22+.

```sh
cd addon
npm ci
npm run check   # typecheck + testes + bundle em dist/
```

O bundle `dist/` é o pacote pronto para instalar: `dist/manifest.json` e `dist/scripts/main.js`, com imports de `@minecraft/server` e `@minecraft/server-net` resolvidos pelo runtime do Basalt.

## Configuração no servidor

1. Edite `CONFIG` em `src/main.ts` (ou passe os valores por um fork local) com `relayUrl` e `token` (mínimo 16 caracteres). **Nunca commite um token real.** Com o token vazio o addon apenas registra um aviso e não conecta.
2. Rode `npm run build` e copie `dist/` para `behavior_packs/basalt-map-bridge/` no servidor Basalt, listando o pack em `world_behavior_packs.json` do mundo.
3. Autorize o host do relay nas configurações de rede do Basalt (`basalt.toml`) e use `wss://` em produção.

## Limitações conhecidas

- As typings usadas como referência são do Basalt 1.26.60; o comportamento real dos eventos de líquido, pistão e explosão (inclusive se `BeforeEvents` ou `AfterEvents` refletem o bloco final) só se confirma em servidor real.
- O `pistonActivate` emite apenas o bloco do pistão; blocos movidos por pistão ainda não são detalhados.
- O relay não faz parte deste pacote.
