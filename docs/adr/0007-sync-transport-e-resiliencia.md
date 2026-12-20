# ADR 0007 — Contrato de sincronização: envio, reconexão, heartbeat e limites

- **Status:** Aceito (Sprint 1 aprovado pelo usuário)
- **Data:** 2026-12-20
- **Dono:** Sync & Protocolo

## Contexto
`docs/protocol.md` descreve o envelope JSON `v1`, mas o `crates/bm-sync` atual só sabe receber: `SyncTransport` tem apenas `poll_raw`. O app não consegue enviar `hello` nem `request_snapshot`, não há política de reconexão, timeout de heartbeat, limite de lote nem cursor do último delta. Esta ADR fixa essas regras antes do transporte WebSocket real.

## Decisões

### 1. Envio no transporte
O trait `SyncTransport: Send` passa a ter dois métodos obrigatórios:

```rust
fn poll_raw(&mut self) -> Result<Option<String>, SyncError>;
fn send_raw(&mut self, raw: &str) -> Result<(), SyncError>;
```

O transporte continua síncrono e baseado em polling; o WebSocket real roda em thread própria com runtime tokio, fora da thread de UI. `SyncState` ganha `hello_message(now_ms)` e `request_snapshot_message(now_ms)` para produzir os envelopes de `ClientMessage`.

### 2. Cursor de deltas
`SyncState` guarda `last_delta_timestamp_ms: Option<i64>`, igual ao maior `updated_at_ms` já aplicado. O `since_timestamp_ms` do `hello` usa esse valor (`None` na primeira conexão).

### 3. Ordem e conflitos
Deltas são aplicados por LWW em `(dimension, pos)` usando `updated_at_ms`: valor mais novo vence, empate é ignorado. Ordem de chegada não importa.

### 4. Reconexão
Backoff exponencial: atraso inicial 1 s, dobra a cada tentativa, teto de 30 s. Sucesso (primeiro `WorldInfo` ou `Heartbeat` após conectar) zera a tentativa. A política é testável com relógio injetado, sem espera real.

### 5. Heartbeat e timeout
O servidor envia `Heartbeat` periódico. O cliente considera a sessão viva enquanto receber qualquer mensagem; timeout padrão de 45 s sem nada, com intervalo esperado de 15 s. Ao estourar, passa a `Disconnected` e agenda reconexão. Valores configuráveis em `SyncConfig`.

### 6. Limites
- Lote máximo: **1024 deltas** por `DeltaBatch`. Lote maior é rejeitado com `ProtocolError::BatchTooLarge`.
- Quadro máximo: **1 MiB** por mensagem. Acima disso, `ProtocolError::FrameTooLarge`.

Ambos os números são ponto de partida e podem ser revistos com dados de campo, sem nova ADR estrutural.

### 7. Erros de decodificação
`poll_all` para no primeiro erro e retorna `Err`. O estado vai para `ConnectionState::Error(mensagem segura, sem token)`, a sessão é encerrada e a reconexão é agendada. Mensagens inválidas nunca são ignoradas em silêncio.

### 8. Troca de mundo
Receber `WorldInfo` com seed diferente da atual limpa deltas, `dirty_tiles`, jogadores e o cursor antes de aplicar os novos dados.

## Consequências
- Todos os transportes, inclusive o `MockTransport` dos testes, implementam `send_raw`.
- `docs/protocol.md` passa a documentar limites, timeout e semântica de `since_timestamp_ms`.
- O transporte WebSocket (tokio-tungstenite + rustls, sem OpenSSL) entra atrás do trait sem mudar a API pública acima.
- Tokens continuam só em `AuthToken`; mensagens de erro não incluem o conteúdo do token.
