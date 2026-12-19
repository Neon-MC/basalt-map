# basalt-map

Aplicativo Android nativo (em **Rust + Slint**) para visualização de mapa ao vivo e geração de mapa pela **seed** para servidores **Basalt (Minecraft Bedrock Edition)**.

> **Status:** Fundação inicial (arquitetura, crates base, UI Slint inicial, projeto Android/Gradle, CI/CD e documentação). As integrações pesadas (gerador Bedrock real pela seed e cliente HTTP/WebSocket completo) serão adicionadas por fases seguindo [`docs/roadmap.md`](docs/roadmap.md).

## Proposta

Substituir soluções pesadas baseadas em WebMap/WebView/Python por uma arquitetura híbrida e enxuta:

1. **Seed local no aplicativo (estilo Chunkbase):** o terreno base é gerado em Rust no próprio celular a partir de `world.seed`, evitando que o servidor precise enviar milhares de chunks virgens.
2. **Deltas ao vivo:** o addon do Basalt envia apenas o que realmente mudou (blocos colocados/quebrados, explosões, pistões, líquidos) e a posição dos jogadores.
3. **Interface nativa em Slint:** menus, configuração de token/endpoint, busca de seed, lista de jogadores e waypoints em `.slint`, com renderização de tiles RGBA em Rust.

## Estrutura do repositório

```text
basalt-map/
├── crates/
│   ├── bm-core/        # Tipos de domínio puros (coords, dimensões, seed, deltas, jogadores, waypoints)
│   ├── bm-protocol/    # Protocolo JSON versionado v1 e AuthToken mascarado
│   ├── bm-worldgen/    # Contrato WorldGenerator + gerador placeholder determinístico
│   ├── bm-map/         # Buffer de tile 256x256 RGBA, câmera pan/zoom, cache LRU e composição
│   ├── bm-storage/     # Persistência de configurações e store de deltas LWW
│   ├── bm-sync/        # Máquina de estado de sincronização e trait SyncTransport
│   └── bm-app/         # Casca Rust + Slint (Desktop e Android cdylib)
├── android/            # Projeto Gradle (NativeActivity + cargo-ndk, arm64-v8a)
├── addon/              # Espaço reservado para o plugin TypeScript do Basalt
├── docs/               # Arquitetura, módulos, protocolo, referências open-source, roadmap e ADRs
├── AGENTS.md           # Guia operacional detalhado para agentes de IA
├── CLAUDE.md           # Ponteiro rápido para agentes de IA
└── CONTRIBUTING.md     # Convenções de branches, PRs e commits
```

## Quickstart (verificação local)

Os 6 crates de núcleo não dependem de GUI nem de Android SDK:

```sh
cargo fmt --all -- --check
cargo test --workspace --exclude bm-app
cargo clippy --workspace --exclude bm-app --all-targets -- -D warnings
```

Para desktop (requer libs de sistema do Slint — veja [`.github/workflows/ci.yml`](.github/workflows/ci.yml)):

```sh
cargo run -p bm-app --features desktop
```

Para compilar o APK Android, siga [`docs/android-build.md`](docs/android-build.md).

## Documentação

- [`docs/architecture.md`](docs/architecture.md) — visão geral, camadas e fluxo de dados
- [`docs/modules.md`](docs/modules.md) — responsabilidade e dependências de cada crate
- [`docs/protocol.md`](docs/protocol.md) — especificação do protocolo `v1`
- [`docs/open-source-references.md`](docs/open-source-references.md) — projetos open source analisados e licenças
- [`docs/android-build.md`](docs/android-build.md) — build Android com `cargo-ndk` + Gradle
- [`docs/roadmap.md`](docs/roadmap.md) — plano por fases
- [`docs/adr/`](docs/adr/) — registros de decisões arquiteturais (ADRs)
- [`AGENTS.md`](AGENTS.md) — instruções específicas para agentes de IA

## Licença

Distribuído sob a licença **GPL-3.0-only** ([`LICENSE`](LICENSE)). Veja [`docs/adr/0003-license-gplv3.md`](docs/adr/0003-license-gplv3.md).
