# AGENTS.md — Instruções para Agentes de IA

Este documento orienta agentes de IA que forem desenvolver, revisar ou documentar o **`basalt-map`**.

## 1. Contexto do projeto

- **Objetivo:** aplicativo Android nativo em **Rust + Slint** que substitui o WebMap tradicional para servidores **Basalt (Minecraft Bedrock)**, combinando geração local pela `seed` (estilo Chunkbase) com atualizações incrementais ao vivo (deltas de blocos + jogadores).
- **Licença:** `GPL-3.0-only`. Não introduza dependências ou trechos de código incompatíveis com GPLv3.
- **MSRV atual:** Rust `1.95` (exigida pelo Slint `1.19.1` fixado em `Cargo.lock`; o mínimo declarado no workspace é `slint = "1.16"`, que exige Rust `1.88`), `edition = "2021"` e CI `stable`.

## 2. Mapa de crates e regra de dependência

Siga **estritamente** esta direção (nunca crie dependências circulares nem puxe GUI para o núcleo):

```text
bm-app (Slint + Desktop/Android)
  ├── bm-map      ──► bm-core, bm-worldgen
  ├── bm-sync     ──► bm-core, bm-protocol, bm-storage
  ├── bm-storage  ──► bm-core
basalt-plugin (crate standalone) ──► sem crates internas; cópia pinada dentro do Basalt
  ├── bm-protocol ──► bm-core
  ├── bm-worldgen ──► bm-core
  └── bm-core     (sem dependências internas)
```

Consulte [`docs/modules.md`](docs/modules.md) para detalhes de responsabilidade de cada crate.

## 3. Regras obrigatórias de implementação

1. **Pureza do núcleo:** `bm-core`, `bm-protocol`, `bm-worldgen`, `bm-map`, `bm-storage` e `bm-sync` **não** podem importar `slint`, `android-activity` ou APIs gráficas.
2. **Coordenadas seguras:** use sempre `div_euclid` / `rem_euclid` (via `BlockPos::chunk`, `BlockPos::tile`, etc.) — nunca `/` ou `%` em coordenadas negativas.
3. **Segredos e tokens:** sempre encapsule tokens em `bm_protocol::AuthToken` (que mascara o valor em `Debug`). Nunca logue tokens em claro.
4. **Performance de UI:** nunca crie widgets Slint por bloco ou chunk. Renderize tiles em buffers RGBA (`bm-map::TileBuffer`) fora da thread de UI e envie apenas `slint::Image` dos tiles necessários.
5. **Documentação viva:** todo item público em Rust precisa de rustdoc (o workspace ativa `missing_docs = "warn"`). Ao alterar arquitetura ou protocolo, atualize `docs/` e adicione um ADR em `docs/adr/`.
6. **Erros explícitos:** em crates de biblioteca, prefira `thiserror` e `Result` em vez de `unwrap()` / `panic!`.
7. **Commits pequenos:** siga Conventional Commits (ex.: `feat(worldgen): ...`, `fix(sync): ...`, `docs(adr): ...`).

## 4. Comandos de verificação

Antes de concluir qualquer alteração em Rust:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --exclude bm-app --all-targets -- -D warnings
cargo test --workspace --exclude bm-app
```

Se alterar arquivos em `crates/bm-app/` (quando as libs de sistema do Slint estiverem disponíveis):

```sh
cargo check -p bm-app --features desktop
```

## 5. Leituras recomendadas antes de codificar

1. [`docs/architecture.md`](docs/architecture.md)
2. [`docs/modules.md`](docs/modules.md)
3. [`docs/protocol.md`](docs/protocol.md)
4. [`docs/open-source-references.md`](docs/open-source-references.md)
5. [`docs/roadmap.md`](docs/roadmap.md)
6. [`docs/adr/`](docs/adr/)

## 6. Estado atual das integrações

- O addon de produção é o **plugin nativo** em `basalt-plugin/` (`bm-basalt-plugin` + `basalt_adapter.rs`), compilado dentro do Basalt pinado por `scripts/build-basalt-plugin.sh` (ADR 0011). O antigo behavior pack em `addon/` é legado e não é mais o caminho de produção.
- O app fala WebSocket/WSS direto com o plugin usando `bm-sync` (`features = ["ws"]`), protocolo `v1` e token no primeiro `hello`.
- Ainda pendentes: validação em aparelho/servidor reais, `wss://` por proxy reverso na host, Keystore para o token, pinça nativa no Android (ADR 0008) e o adaptador final do gerador real na Fase 3.

## 7. Equipe multiagente

- Papéis e donos de pasta: Tech Lead (docs/, contratos), Worldgen (bm-worldgen), Sync & Protocolo (bm-protocol, bm-sync), Addon & Relay (basalt-plugin/, addon/ legado), UI & Mapa (bm-app, bm-map), Android/CI/QA (android/, scripts/, .github/).
- Cada agente trabalha em seu próprio worktree e branch curta; PR obrigatório; só o Tech Lead faz merge.
- Mudança de contrato (bm-core, bm-protocol, grafo de dependência) exige ADR aprovado antes do código.
- Compilação e testes só no GitHub Actions; o agente só considera a tarefa pronta com o PR verde (`gh pr checks`).
- Quadro de tarefas em `docs/team/BOARD.md` ou GitHub Issues. Relatório curto ao fim de cada tarefa.
