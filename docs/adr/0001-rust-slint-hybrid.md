# ADR 0001 — Arquitetura Híbrida Rust + Slint

- **Status:** Aceito
- **Data:** 2026-12-19

## Contexto
Precisamos de um aplicativo Android nativo e leve para substituir o WebMap (FastAPI/Leaflet/WebView), oferecendo boa performance na renderização de tiles e também boa produtividade em formulários mobile (token, endpoint, seed, filtros, waypoints e lista de jogadores).

## Decisão
Adotar **Rust puro** para o núcleo de dados, rede, cache, seed e composição de tiles RGBA, combinado com **Slint (`1.9`)** para toda a interface declarativa, menus e navegação mobile.

## Consequências
- **Positivas:** live preview rápido em `.slint`, suporte nativo a teclado/IME Android, código limpo e consumo muito menor que WebView/Electron.
- **Cuidados:** nunca criar widgets Slint por chunk ou bloco; o motor Rust deve entregar buffers RGBA / `slint::Image` prontos e manter trabalho pesado fora da thread de UI.
