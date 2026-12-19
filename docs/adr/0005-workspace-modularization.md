# ADR 0005 — Modularização do Workspace Rust

- **Status:** Aceito
- **Data:** 2026-12-19

## Contexto
Misturar lógica de protocolo, cache, geração pela seed e interface Slint em um único pacote dificulta testes rápidos, especialmente em ambientes sem libs gráficas ou sem Android SDK.

## Decisão
Separar o projeto em 7 crates: 6 crates puras de núcleo (`bm-core`, `bm-protocol`, `bm-worldgen`, `bm-map`, `bm-storage`, `bm-sync`) e 1 crate de aplicação (`bm-app`), com feature flags separadas para `desktop` e `android`.

## Consequências
- **Positivas:** `cargo test --workspace --exclude bm-app` roda rápido em qualquer ambiente (inclusive ARM64/Alpine/CI Linux sem GUI) e impõe fronteiras claras tanto para humanos quanto para agentes de IA.
