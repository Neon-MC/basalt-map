# basalt-map-net — plugin nativo do Basalt BDS

Plugin em Rust compilado **dentro do processo do Basalt** (ADR 0011). Ele escuta o
barramento de eventos do servidor, executa um servidor WebSocket na mesma host e fala
o protocolo `v1` do [`basalt-map`](../docs/protocol.md) com o app, autenticando pelo
token do `basalt-map.toml`. Não há relay, nuvem nem processo bridge separado.

## Como funciona

```text
Basalt BDS (mesmo processo)
├── plugin basalt-map-net  ──  WebSocket :8787/ws  ◄──  app basalt-map (ws:// em LAN/VPN ou wss:// via proxy)
│   ├── eventos: BlockPlaceEvent, BlockBrokenEvent, BlockExplodeEvent, LiquidFlowEvent
│   ├── poller: jogadores online a cada 2 s (player.info() com timeout de 300 ms)
│   └── hub: histórico limitado, updated_at_ms estritamente crescente, lotes de até 1024,
│            heartbeat a cada 15 s, snapshot de jogadores sob demanda
└── crates/bm-basalt-plugin (este crate) copiado como path dependency
```

- **Crate standalone** (`bm-basalt-plugin`): não depende de nenhum crate do workspace
  `basalt-map`; pode ser copiado para o workspace do Basalt. Contém o servidor, o hub e
  os tipos wire.
- **Adaptador** (`basalt_adapter.rs`): arquivo fino copiado para
  `crates/basalt-server/src/plugin/basalt_map.rs`. Usa a API interna `plugin::*` do
  Basalt e chama `BridgeHandle::delta` / `players`.
- `Cargo.lock` e `target/` gerados localmente não são versionados.

## Instalação na host do Basalt

Pré-requisitos: Git, Rust estável (1.85+; testado com 1.100) e as ferramentas de
compilação do Basalt. O build clona o Basalt no commit fixado em
[`scripts/basalt-bds.rev`](../scripts/basalt-bds.rev), aplica
[`scripts/basalt-bds-plugin.patch`](../scripts/basalt-bds-plugin.patch) e compila.

```sh
# 1. Configuração e token (nunca commite este arquivo)
cp basalt-plugin/basalt-map.toml.example basalt-map.toml
TOKEN="$(openssl rand -hex 32)"
sed -i "s/troque-por-um-token-forte-com-32-caracteres/$TOKEN/" basalt-map.toml
chmod 600 basalt-map.toml

# 2. Clona o Basalt pinado, instala o plugin e roda os testes do adaptador
bash scripts/build-basalt-plugin.sh

# 3. Gera o binário do servidor (o target fica em /tmp/basalt-bds-src/target)
cargo build --manifest-path /tmp/basalt-bds-src/Cargo.toml --release -p basalt-server

# 4. Copie o binário para a host do mundo (ao lado de basalt.toml e basalt-map.toml) e execute
/tmp/basalt-bds-src/target/release/basalt
```

O plugin lê `basalt-map.toml` no **diretório de trabalho** do processo Basalt. Sem o
arquivo (ou com token inválido), o Basalt sobe normalmente e o plugin apenas registra um
aviso e fica desativado — o token nunca aparece em log.

Variáveis opcionais do script: `BASALT_BDS_SRC` (diretório do clone, padrão
`/tmp/basalt-bds-src`) e `BASALT_BDS_URL` (URL do remoto GitLab).

## Configuração (`basalt-map.toml`)

| Campo | Padrão | Descrição |
|---|---|---|
| `listen` | `0.0.0.0:8787` | Endereço `host:porta` do WebSocket. Use `127.0.0.1:8787` atrás de proxy reverso. |
| `token` | — (obrigatório) | Segredo compartilhado com o app; mínimo 16 caracteres. |
| `server_name` | `Servidor Basalt` | Nome exibido no app. |
| `bedrock_version` | `1.26.70` | Versão informada em `world_info`. |
| `max_history` | `4096` | Deltas retidos em memória para reconexão (o mais antigo sai primeiro). |
| `heartbeat_seconds` | `15` | Intervalo do `heartbeat`. |
| `flush_interval_ms` | `500` | Intervalo máximo de agrupamento de deltas em lote (até 1024 por lote). |
| `max_connections` | `16` | Conexões WebSocket simultâneas. |

A seed do mundo **não** vai no TOML: o adaptador a obtém de `server.world().get_seed()`.
`deny_unknown_fields` está ligado: qualquer campo desconhecido invalida o arquivo.

## Rede e segurança

- **LAN/VPN confiável:** no app use `ws://<ip-da-host>:8787/ws`.
- **Fora da LAN:** publique `wss://<dominio>/ws` com um proxy reverso **na mesma host**
  (Caddy ou nginx) apontando para `127.0.0.1:8787` e mantenha `listen = "127.0.0.1:8787"`.
  O plugin não faz TLS diretamente.
- O plugin não abre conexão para o celular: NAT/CGNAT não é contornado; para acesso
  remoto confiável use VPN (ex.: WireGuard/Tailscale) ou o proxy reverso com `wss://`.
- O token é comparado em tempo constante; `Debug` de `SecretToken`/`BridgeConfig` mostra
  `[REDACTED]`. O app envia o token apenas dentro do `hello` (não vai na URL).
- Limites: 1 MiB por mensagem/quadro, 10 s para o `hello` inicial, `max_connections`
  conexões (o excedente recebe Close `1013`), `hello` ausente/ inválido ou versão ≠ 1
  recebe Close `1008`; no desligamento do Basalt os clientes recebem Close `1001`.

## Protocolo e sessão

O formato completo está em [`docs/protocol.md`](../docs/protocol.md). Ao autenticar, o
app recebe, nesta ordem: `world_info`, `player_snapshot`, histórico (`updated_at_ms`
maior que `since_timestamp_ms`, ou tudo se omitido) em lotes de até 1024, e então os
deltas ao vivo. `hello` repetido com token válido é idempotente; `request_snapshot`
reenvia `world_info` e `player_snapshot`. Deltas podem chegar duplicados durante o
handshake e são resolvidos pelo app por LWW (`updated_at_ms`).

`updated_at_ms` é atribuído pelo hub do plugin e é estritamente crescente
(`max(relógio, último + 1)`). O histórico é volátil: reiniciar o Basalt zera o
histórico do servidor (o app mantém o que já aplicou e seu cursor local).

## Limitações conhecidas

- `PistonActivateEvent` não é disparado pelo nível atual do Basalt e não carrega os
  blocos movidos: blocos movidos por pistão **não** geram deltas.
- `BlockPlaceEvent` é observado com `Priority::Monitor` + `ignore_cancelled = true`,
  então colocações canceladas não viram delta. Quebras (`BlockBrokenEvent`), explosões
  (`BlockExplodeEvent`) e fluxos (`LiquidFlowEvent`) registram `minecraft:air`/o bloco
  resultante na posição do evento; blocos vizinhos afetados por explosão geram seus
  próprios eventos.
- O token ainda é guardado no `settings.json` do app (Keystore é trabalho futuro).
- A API interna de plugins do Basalt não tem estabilidade garantida; o CI compila o
  commit pinado para detectar quebras.

## Testes

```sh
cargo test --manifest-path basalt-plugin/Cargo.toml   # crate standalone (12 testes)
bash scripts/build-basalt-plugin.sh                   # adaptador dentro do Basalt pinado
```
