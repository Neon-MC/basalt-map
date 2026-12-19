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
- **JDK 17**, **Android SDK** (`platforms;android-35`, `build-tools;35.0.0`) e **NDK `27.2.12479018`**.
- **Gradle** instalado (ou wrapper gerado via `gradle wrapper` em `android/`).

## Variáveis de ambiente

```sh
export ANDROID_SDK_ROOT="$HOME/Android/Sdk"
export ANDROID_NDK_HOME="$ANDROID_SDK_ROOT/ndk/27.2.12479018"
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

## Build automatizado no GitHub Actions

O workflow [`.github/workflows/android.yml`](../.github/workflows/android.yml) executa exatamente esses passos via `workflow_dispatch` ou ao publicar uma tag `v*`, anexando o APK como artifact.

## Próximos ajustes previstos para Android

- Gerar `gradlew` / `gradle/wrapper/` com Gradle oficial caso queira evitar exigir Gradle global no host.
- Adicionar assinatura de release via secrets no GitHub Actions.
- Adicionar pequena camada Kotlin (opcional) para integração com **Android Keystore** (armazenamento seguro do token) e compartilhamento/QR Code.
