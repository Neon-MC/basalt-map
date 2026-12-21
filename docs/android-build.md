# Build para Android (`cargo-ndk` + Gradle)

O aplicativo usa **`NativeActivity`** (`android-activity` 0.6 via feature `slint/backend-android-activity-06`) compilado como biblioteca nativa (`libbasalt_map_app.so`) para `arm64-v8a`.

## Pré-requisitos

- **Rust stable** com target Android:
  ```sh
  rustup target add aarch64-linux-android
  ```
- **cargo-ndk**:
  ```sh
  cargo install --locked cargo-ndk
  ```
- **JDK 17**, **Android SDK** (`platforms;android-35`, `build-tools;35.0.0`) e **NDK `30.0.16248370`**.
- **Gradle** instalado (ou wrapper gerado via `gradle wrapper` em `android/`).

## Variáveis de ambiente

```sh
export ANDROID_SDK_ROOT="$HOME/Android/Sdk"
export ANDROID_NDK_HOME="$ANDROID_SDK_ROOT/ndk/30.0.16248370"
```

## Compilar a biblioteca Rust e o APK

```sh
# 1. Compilar cdylib Rust para arm64-v8a
cargo ndk -t arm64-v8a -o android/app/src/main/jniLibs \
  build --release -p bm-app --lib --no-default-features --features android

# 2. Gerar APK debug via Gradle
cd android
gradle assembleDebug
```

O APK será gerado em `android/app/build/outputs/apk/debug/`.

> **Compatibilidade de C++:** o backend Android do Slint usa Skia, cujas bibliotecas pré-compiladas do `skia-safe` 0.157 são geradas com o NDK 30 (clang 21). Use o mesmo NDK no build Rust para que `c++_static`/`libc++` forneçam símbolos como `std::__ndk1::__hash_memory`; com NDK 27 o `.so` fica com esse símbolo pendente e o app falha ao abrir com `UnsatisfiedLinkError`. O CI verifica com `llvm-nm` que não restam símbolos C++ (`_Z*`) indefinidos em `libbasalt_map_app.so`.

## Build automatizado no GitHub Actions

O workflow [`.github/workflows/android.yml`](../.github/workflows/android.yml) executa exatamente esses passos em pull requests que tocam código Android/nativo, em tags `v*` e via `workflow_dispatch`. Nessas execuções automáticas o APK fica apenas como artifact do run, sem publicar nada.

### Publicar um APK para teste manual em aparelho

A publicação em **GitHub Releases** é opt-in e existe só para quando um APK precisa de validação manual em um Android real:

1. Abra **Actions → Android Build → Run workflow**.
2. Escolha a branch **`main`** (a publicação é recusada em qualquer outra branch).
3. Marque **`publish_release`** e informe uma **`release_tag`** curta e única, por exemplo `android-test-20261221-pinca` (letras, números, `.`, `_` ou `-`, até 64 caracteres).
4. Rode o workflow. Depois que o build e a verificação do APK passarem, o job `Publish APK to GitHub Releases` cria uma **prerelease** em **Releases** com:
   - `basalt-map-<release_tag>-arm64-v8a-debug.apk`
   - o `.sha256` correspondente
   - commit, link do run e aviso de que é um build debug de validação.

PRs, pushes para a `main` e tags `v*` nunca publicam em Releases. Se a tag já existir, o job de publicação falha sem sobrescrever nada; basta rodar de novo com outra `release_tag`. A permissão de escrita (`contents: write`) fica restrita ao job de publicação, enquanto o build continua com permissão somente de leitura.

Para instalar no aparelho, baixe o APK na página da release, opcionalmente confira o SHA256 e habilite a instalação de fontes desconhecidas para o navegador/gerenciador de arquivos. O APK é debug, arm64-v8a e exige Android compatível com o `minSdk` do projeto.

## Próximos ajustes previstos para Android

- Gerar `gradlew` / `gradle/wrapper/` com Gradle oficial caso queira evitar exigir Gradle global no host.
- Adicionar assinatura de release via secrets no GitHub Actions.
- Adicionar pequena camada Kotlin (opcional) para integração com **Android Keystore** (armazenamento seguro do token) e compartilhamento/QR Code.
