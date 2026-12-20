# Protocolo de Comunicação (`v1`)

Todas as mensagens trafegadas entre o addon Basalt, o relay (opcional) e o aplicativo `basalt-map` usam um envelope JSON versionado (`PROTOCOL_VERSION = 1`), implementado em [`crates/bm-protocol`](../crates/bm-protocol/src/lib.rs).

## Envelope

```json
{
  "version": 1,
  "timestamp_ms": 1700000000000,
  "payload": { ... }
}
```

Mensagens com `version != 1` são rejeitadas com `ProtocolError::UnsupportedVersion`.

## Mensagens do Servidor / Relay → App (`ServerMessage`)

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

## Mensagens do App → Servidor / Relay (`ClientMessage`)

- `hello`: envia `token` (mínimo 16 caracteres) e `since_timestamp_ms` opcional para sincronizar apenas deltas novos.
- `request_snapshot`: solicita reenvio de `world_info` e `player_snapshot`.

## Segurança do token

- Em Rust, tokens são sempre encapsulados em `AuthToken`, cuja implementação de `Debug` imprime `AuthToken([REDACTED])`.
- Nunca grave tokens em commits, logs ou crash reports.
- Em produção no Android, o armazenamento definitivo deverá usar o **Android Keystore** (substituindo o campo em arquivo JSON do `FileSettingsStore` inicial).

## Regras de sessão e limites (ADR 0007)

- **Cursor (`since_timestamp_ms`):** o app envia no `hello` o maior `updated_at_ms` de delta já aplicado; na primeira conexão o campo é omitido. O servidor deve reenviar deltas com `updated_at_ms` maior que o cursor.
- **Ordem:** deltas valem por LWW em `(dimension, pos)`; vence o maior `updated_at_ms` e empate é ignorado. A ordem de chegada não importa.
- **Lote:** no máximo **1024 deltas** por `delta_batch`. Acima disso o app rejeita com `BatchTooLarge` e encerra a sessão.
- **Quadro:** no máximo **1 MiB** por mensagem JSON. Acima disso o app rejeita com `FrameTooLarge` e encerra a sessão.
- **Heartbeat:** o servidor envia `heartbeat` a cada ~15 s. O app tolera até 45 s sem nenhuma mensagem; depois disso considera a sessão morta e reconecta.
- **Reconexão:** backoff exponencial de 1 s, dobrando até o teto de 30 s; o primeiro `world_info` ou `heartbeat` recebido zera o contador.
- **Troca de mundo:** um novo `world_info` com seed diferente faz o app descartar deltas, tiles sujos, jogadores e cursor antes de aplicar os dados novos.
- **Erro de decodificação:** a primeira mensagem inválida encerra a sessão e agenda reconexão; mensagens não são ignoradas em silêncio.
