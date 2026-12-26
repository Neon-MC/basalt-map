# ADR 0011 — Plugin nativo no Basalt em host único

- **Status:** Aceito
- **Data:** 2026-12-26
- **Substitui:** [ADR 0004](0004-relay-and-lan-modes.md)

## Contexto

A ADR 0004 previa um relay em nuvem para hosts atrás de NAT/CGNAT e uma conexão
`DirectLan` direta. O requisito atual é outro: **Basalt BDS, plugin e servidor
WebSocket na mesma host**, sem segundo processo de relay e sem nuvem, com o app
conectando direto na host e autenticando por token.

A documentação pública de `@minecraft/server-net` só expõe WebSocket **cliente**
(`new WebSocket(url)` e `websocket.connect`), e o behavior pack TypeScript não
consegue abrir uma porta. O Basalt, porém, tem uma API interna de plugins nativos
em Rust (`plugin::Plugin`, barramento de eventos e `Server`), compilada no próprio
binário. Essa API é a única forma de escutar uma porta dentro do processo do
Basalt sem um processo auxiliar.

## Decisão

1. **Plugin nativo `basalt-map-net`:** o addon passa a ser um `impl Plugin` em
   Rust, registrado em `plugin::builtin()`. Ele escuta o barramento de eventos do
   Basalt (colocação, quebra, explosão e fluxo de líquido), consulta seed e
   jogadores pelo `Server` e roda o servidor WebSocket em uma task Tokio no
   mesmo processo.
2. **Código-fonte no `basalt-map`:** a lógica de rede fica no crate standalone
   [`basalt-plugin/`](../../basalt-plugin/) (`bm-basalt-plugin`), testável sem
   compilar o Basalt. O arquivo `basalt_adapter.rs` é a fina camada de ligação
   com a API interna e é copiado para o clone do Basalt no build.
3. **Basalt pinado por patch:** o build clona o Basalt upstream em um commit
   fixado (`scripts/basalt-bds.rev`), aplica um patch pequeno em
   `crates/basalt-server/Cargo.toml` e `src/plugin/mod.rs` e compila. Não há fork
   publicado nem cópia vendorizada do servidor no repositório; atualizações do
   Basalt são rebase do patch.
4. **Host único:** o endpoint padrão é `ws://<host>:8787/ws`. O plugin escuta em
   `basalt-map.toml`, arquivo próprio (recomendado `chmod 600`), com `listen`,
   `token` (mínimo 16 caracteres), nome do servidor e limites. O token não fica em
   `basalt.toml` nem em log; `SecretToken` mascara o `Debug` e a comparação é em
   tempo constante.
5. **Protocolo `v1` preservado:** o app continua usando `WebSocketTransport` e
   `SyncState`; mudam apenas o endpoint e a origem das mensagens. A primeira
   mensagem do app é `hello` com o token; o servidor responde com `world_info`,
   `player_snapshot` e os deltas retidos após o cursor (`since_timestamp_ms`; sem
   cursor, todo o histórico retido). Deltas recebem `updated_at_ms` estritamente
   crescente no servidor, e o histórico é limitado (padrão 4096).
6. **Rede e TLS:** `ws://` é aceito em LAN/VPN confiável. Fora dela, o app deve
   usar `wss://` por um proxy reverso na mesma host (Caddy/nginx) apontando para
   o plugin; implantar TLS diretamente no plugin fica fora desta entrega.
   Conexões simultâneas, tamanho de quadro (1 MiB) e tempo de autenticação são
   limitados.

## Consequências

- **Positivas:** um único processo na host; sem relay, sem segundo serviço, sem
  nuvem; o app conecta direto e o token nunca transita por terceiros; a lógica
  de rede é testável em CI sem o Basalt; o protocolo e o app mudam pouco.
- **Negativas:** exige compilar o Basalt com o patch (o binário oficial não traz
  o plugin); cada atualização do Basalt pode exigir rebase; o celular precisa
  alcançar a host (LAN ou VPN) — NAT/CGNAT continua sendo um problema de rede
  que esta ADR não resolve; o histórico é em memória e se perde ao reiniciar o
  Basalt (o app mantém os deltas já salvos e o cursor local).
- **Riscos:** a API interna de plugins do Basalt pode mudar sem aviso; os testes
  do job `Basalt Native Plugin Check` compilam o commit pinado para detectar
  quebras cedo. Eventos não cobertos pelo barramento (por exemplo, blocos
  movidos por pistão) não geram delta.

## Alternativas descartadas

- **Relay em nuvem (ADR 0004):** contraria o requisito de host única e adiciona
  um serviço para operar.
- **Bridge como processo separado:** funcionaria, mas exige instalar e
  supervisionar um segundo serviço na host; o plugin nativo elimina esse custo.
- **Behavior pack TypeScript como servidor:** não é possível com a API pública;
  só há cliente WebSocket/HTTP.
