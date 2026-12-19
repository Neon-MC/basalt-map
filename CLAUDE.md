# CLAUDE.md

Leia [`AGENTS.md`](AGENTS.md) como fonte principal de instruções para este repositório.

## Resumo rápido

- Projeto: `basalt-map` — App Android nativo (**Rust + Slint**) para mapa ao vivo e seed map do servidor **Basalt (Bedrock)**.
- Licença: `GPL-3.0-only`.
- Verificação obrigatória antes de concluir mudanças:
  ```sh
  cargo fmt --all -- --check
  cargo clippy --workspace --exclude bm-app --all-targets -- -D warnings
  cargo test --workspace --exclude bm-app
  ```
- Não adicione dependências de GUI/Android nas crates de núcleo (`bm-core`, `bm-protocol`, `bm-worldgen`, `bm-map`, `bm-storage`, `bm-sync`).
- Siga Conventional Commits e mantenha `docs/` e `docs/adr/` atualizados.
