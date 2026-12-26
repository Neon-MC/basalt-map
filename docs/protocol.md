# Protocolo de Comunicação (`v1`)

Todas as mensagens trafegadas entre o plugin nativo do Basalt (`basalt-map-net`) e o aplicativo `basalt-map` usam um envelope JSON versionado (`PROTOCOL_VERSION = 1`), implementado em [`crates/bm-protocol`](../crates/bm-protocol/src/lib.rs) e no crate do plugin [`basalt-plugin/`](../basalt-plugin/). O transporte é um WebSocket direto na host do Basalt (ADR 0011).

## Envelope

```json
{
  "version": 1,
  "timestamp_ms": 1700000000000,
  "payload": { ... }
}
```

Mensagens com `version != 1` são rejeitadas com `ProtocolError::UnsupportedVersion`.

## Mensagens do Servidor (plugin) → App (`ServerMessage`)

### `world_info`
Enviado na conexão inicial e sempre que o mundo muda.

```json
{
  "type": "world_info",
  "server_name": "Meu Servidor Basalt",
  "seed": -123456789,
  "default_dimension": "minecraft:overworld",
  "bedrock_version": "1.26.70"
}
```

### `delta_batch`
Apenas colunas/blocos da superfície realmente alterados (construções, explosões, pistões, líquidos).

```json
{
  "type": "delta_batch",
  "deltas": [
    {
      "dimension": "minecraft:overworld",
      "pos": { "x": 10, "y": 64, "z": -20 },
      "block_id": "minecraft:stone_bricks",
      "updated_at_ms": 1700000000123
    }
  ]
}
```

### `player_snapshot`
Posição periódica dos jogadores online.

```json
{
  "type": "player_snapshot",
  "players": [
    {
      "id": "2535412345678901",
      "name": "Steve",
      "dimension": "minecraft:overworld",
      "x": 12.5,
      "y": 64.0,
      "z": -3.2,
      "yaw": 90.0
    }
  ]
}
```

### `heartbeat`
Keepalive periódico:

```json
{ "type": "heartbeat" }
```

## Mensagens do App → Servidor (`ClientMessage`)

- `hello`: **deve ser a primeira mensagem da conexão**; envia `token` (mínimo 16 caracteres) e `since_timestamp_ms` opcional para sincronizar apenas deltas novos.
- `request_snapshot`: solicita reenvio de `world_info` e `player_snapshot`.

## Handshake e sessão no plugin nativo

1. O app abre `ws://<host>:8787/ws` (LAN/VPN) ou `wss://<host>/ws` (proxy reverso na mesma host) e envia `hello`.
2. O plugin compara o token em tempo constante. Token inválido, `hello` ausente ou versão diferente de `1` encerra a conexão com código WebSocket `1008`; o servidor não envia dados antes de autenticar.
3. Autenticado, o app recebe `world_info`, o `player_snapshot` mais recente e, em lotes de até 1024, o histórico de deltas: com `since_timestamp_ms = c`, apenas `updated_at_ms > c`; sem cursor, todo o histórico retido (padrão de 4096 deltas, em memória).
4. Um `hello` repetido com token válido na mesma conexão é idempotente; `request_snapshot` reenvia `world_info` e `player_snapshot`.
5. O plugin envia `heartbeat` a cada 15 s e publica novos `delta_batch`/`player_snapshot` conforme os eventos e a consulta de jogadores (2 s). O app pode receber duplicatas após o handshake; a regra LWW por `updated_at_ms` as ignora.

## Segurança do token

- Em Rust, tokens são sempre encapsulados em `AuthToken`, cuja implementação de `Debug` imprime `AuthToken([REDACTED])`.
- Nunca grave tokens em commits, logs ou crash reports.
- Em produção no Android, o armazenamento definitivo deverá usar o **Android Keystore** (substituindo o campo em arquivo JSON do `FileSettingsStore` inicial).

## Regras de sessão e limites (ADR 0007)

- **Cursor (`since_timestamp_ms`):** o app envia no `hello` o maior `updated_at_ms` de delta já aplicado; na primeira conexão o campo é omitido e o servidor envia todo o histórico retido. Com cursor, o servidor reenvia apenas deltas com `updated_at_ms` maior que o cursor.
- **Timestamps do servidor:** o plugin atribui `updated_at_ms` estritamente crescente a cada delta (máximo entre o relógio e o último timestamp + 1), para que o cursor nunca pule eventos do mesmo milissegundo.
- **Ordem:** deltas valem por LWW em `(dimension, pos)`; vence o maior `updated_at_ms` e empate é ignorado. A ordem de chegada não importa.
- **Histórico:** limitado por `max_history` no `basalt-map.toml` (padrão 4096); deltas mais antigos são descartados. O app mantém localmente o que já aplicou, e o histórico do servidor é perdido ao reiniciar o Basalt.
- **Limites do plugin:** no máximo 16 conexões simultâneas (configurável), 1 MiB por mensagem/quadro e 10 s para o `hello` inicial.
- **Lote:** no máximo **1024 deltas** por `delta_batch`. Acima disso o app rejeita com `BatchTooLarge` e encerra a sessão.
- **Quadro:** no máximo **1 MiB** por mensagem JSON. Acima disso o app rejeita com `FrameTooLarge` e encerra a sessão.
- **Heartbeat:** o servidor envia `heartbeat` a cada ~15 s. O app tolera até 45 s sem nenhuma mensagem; depois disso considera a sessão morta e reconecta.
- **Reconexão:** backoff exponencial de 1 s, dobrando até o teto de 30 s; o primeiro `world_info` ou `heartbeat` recebido zera o contador.
- **Troca de mundo:** um novo `world_info` com seed diferente faz o app descartar deltas, tiles sujos, jogadores e cursor antes de aplicar os dados novos.
- **Erro de decodificação:** a primeira mensagem inválida encerra a sessão e agenda reconexão; mensagens não são ignoradas em silêncio.
