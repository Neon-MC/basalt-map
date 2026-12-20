# ADR 0008 — Pinça, overlays e versão mínima do Slint

- **Status:** Aceito (Sprint 1 aprovado pelo usuário)
- **Data:** 2026-12-20
- **Donos:** UI & Mapa (com aval do Tech Lead para dependências)

## Contexto
O `MapView` atual usa uma única `slint::Image` composta por `compose_viewport` e um `TouchArea` de um dedo para arrastar. Não há pinça nem camada de overlay. O `Cargo.toml` pede `slint = "1.9"` e o repositório não versiona `Cargo.lock`, então o CI resolveu 1.19.1. O Slint 1.16 trouxe o `ScaleRotateGestureHandler`, com reconhecimento de pinça em telas de toque, expondo `scale` (fator acumulado desde o início do gesto) e `center` (ponto médio entre os dois dedos).

## Decisões

### 1. Versão mínima e lock
- Subir a exigência do workspace para `slint = "1.16"` (aceita 1.16 ou mais novo, compatível com a 1.19.x já usada no CI) e `slint-build = "1.16"`.
- Versionar `Cargo.lock` no repositório para o CI e o Android usarem as mesmas versões.
- Atualizar a MSRV documentada caso a versão do Slint exija toolchain mais nova que a 1.83.

### 2. Gesto de pinça
- Usar `ScaleRotateGestureHandler` sobre a área do mapa; a rotação é ignorada.
- No `started`, guardar o zoom e o ponto do mundo sob o `center`. No `updated`, novo zoom = zoom inicial vezes `scale`, limitado pelo clamp de `Camera`, ajustando o centro para que o mesmo ponto do mundo continue sob `center` na tela.
- Continuar com `TouchArea` só para arraste de um dedo. Nada de código nativo de toque no Android.
- O gesto vira um callback Slint abstrato (ex.: `pinch-by(float, length, length)` ou equivalente); a matemática de ancoragem fica em `bm-map`, testável sem GUI.

### 3. Overlays
- Jogadores e waypoints são desenhados em uma camada RGBA própria gerada por função pura em `bm-map` (`compose_overlay`), projetando o mundo para a tela com a `Camera` existente.
- O Slint recebe duas imagens empilhadas: tiles e overlay. Nenhum widget Slint por jogador, waypoint ou chunk.
- O overlay só é recomposto quando câmera, tamanho da janela, jogadores ou waypoints mudam; o redesenho de tiles não força redesenho do overlay.

## Consequências
- Mudança de dependência registrada aqui, conforme a regra do projeto.
- `bm-map` continua puro e testável (testes de projeção e limites do overlay).
- Validar o gesto e o custo por quadro exige APK em aparelho real; o CI só cobre `cargo check -p bm-app --features desktop` e os testes das crates puras.
