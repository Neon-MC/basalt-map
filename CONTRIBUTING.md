# Guia de Contribuição

## Branches

- `main`: branch principal, sempre com `fmt`, `clippy` e `test` verdes.
- Crie branches curtas e focadas a partir de `main`:
  - `feat/<escopo-curto>` — nova funcionalidade
  - `fix/<escopo-curto>` — correção de bug
  - `refactor/<escopo-curto>` — refatoração
  - `docs/<escopo-curto>` — documentação
  - `chore/<escopo-curto>` — manutenção/CI

## Commits (Conventional Commits)

Formato: `<tipo>(<escopo opcional>): <descrição curta no imperativo>`

Exemplos:
- `feat(core): add negative coordinate conversion tests`
- `fix(map): avoid panic when tile buffer offset overflows`
- `docs(protocol): document heartbeat timeout behavior`
- `ci(android): cache cargo-ndk binary in workflow`

Regras:
- Um commit deve representar **uma única mudança lógica**.
- Não misture refatoração estética com mudança de comportamento.
- Nunca commite tokens, keystores, `.env` ou segredos.

## Pull Requests

1. Preencha o template em `.github/pull_request_template.md`.
2. Garanta que os checks locais passem:
   ```sh
   cargo fmt --all -- --check
   cargo clippy --workspace --exclude bm-app --all-targets -- -D warnings
   cargo test --workspace --exclude bm-app
   ```
3. Atualize `docs/`, `AGENTS.md` ou rustdoc sempre que alterar contratos públicos, protocolo ou organização de módulos.

## Padrões de código

- Respeite as fronteiras de dependência documentadas em [`docs/modules.md`](docs/modules.md).
- Evite `unwrap()` em código de produção (use `Result`/`thiserror` em crates de biblioteca).
- Mantenha `bm-core`, `bm-protocol`, `bm-worldgen`, `bm-map`, `bm-storage` e `bm-sync` livres de dependências de GUI ou Android.
- Use `missing_docs = "warn"` — todo item público precisa de rustdoc claro.
