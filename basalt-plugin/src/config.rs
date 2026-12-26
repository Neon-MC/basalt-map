//! Configuração do plugin nativo (`basalt-map.toml`) e token de pareamento.

use serde::Deserialize;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;
use thiserror::Error;

/// Versão atual do protocolo JSON entre o plugin e o app.
pub const PROTOCOL_VERSION: u16 = 1;

/// Quantidade máxima de deltas aceita em uma única mensagem `delta_batch`.
pub const MAX_DELTAS_PER_BATCH: usize = 1024;

/// Tamanho máximo, em bytes, de um quadro JSON recebido ou enviado.
pub const MAX_FRAME_BYTES: usize = 1024 * 1024;

/// Tamanho mínimo aceito para tokens de pareamento.
pub const MIN_TOKEN_LENGTH: usize = 16;

/// Endereço de escuta padrão: todas as interfaces, porta 8787.
pub const DEFAULT_LISTEN: &str = "0.0.0.0:8787";
/// Nome exibido padrão do servidor.
pub const DEFAULT_SERVER_NAME: &str = "Servidor Basalt";
/// Versão alvo padrão do Bedrock.
pub const DEFAULT_BEDROCK_VERSION: &str = "1.26.70";
/// Histórico máximo padrão de deltas retidos em memória.
pub const DEFAULT_MAX_HISTORY: usize = 4096;
/// Intervalo padrão de heartbeat, em segundos.
pub const DEFAULT_HEARTBEAT_SECONDS: u64 = 15;
/// Intervalo padrão de agrupamento de deltas, em milissegundos.
pub const DEFAULT_FLUSH_INTERVAL_MS: u64 = 500;
/// Máximo padrão de conexões simultâneas.
pub const DEFAULT_MAX_CONNECTIONS: usize = 16;

/// Token de pareamento entre o plugin e o aplicativo.
///
/// O `Debug` nunca mostra o valor, e a comparação é feita em tempo constante.
#[derive(Clone, PartialEq, Eq)]
pub struct SecretToken(String);

impl SecretToken {
    /// Valida e encapsula um token bruto.
    pub fn parse(raw: impl Into<String>) -> Result<Self, BridgeConfigError> {
        let token = raw.into().trim().to_string();
        if token.len() < MIN_TOKEN_LENGTH {
            return Err(BridgeConfigError::InvalidToken);
        }
        Ok(Self(token))
    }

    /// Expõe o valor bruto; use apenas para montar a autenticação.
    pub fn expose_secret(&self) -> &str {
        &self.0
    }

    /// Compara em tempo constante com um candidato recebido.
    pub(crate) fn matches(&self, candidate: &str) -> bool {
        let expected = self.0.as_bytes();
        let received = candidate.as_bytes();
        let max = expected.len().max(received.len());
        let mut diff = expected.len() ^ received.len();
        for index in 0..max {
            let left = expected.get(index).copied().unwrap_or(0);
            let right = received.get(index).copied().unwrap_or(0);
            diff |= usize::from(left ^ right);
        }
        diff == 0
    }
}

impl fmt::Debug for SecretToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretToken([REDACTED])")
    }
}

/// Erros ao carregar ou validar `basalt-map.toml`. Nunca incluem o token.
#[derive(Debug, Error)]
pub enum BridgeConfigError {
    /// O arquivo ainda não existe; o plugin fica desativado.
    #[error("arquivo de configuração não encontrado: {0}")]
    NotConfigured(PathBuf),

    /// Falha de leitura do arquivo.
    #[error("falha ao ler a configuração do plugin: {0}")]
    Read(#[from] io::Error),

    /// TOML inválido. A mensagem exibida é genérica para não vazar valores do arquivo.
    #[error("basalt-map.toml inválido")]
    Toml(#[source] toml::de::Error),

    /// Token ausente ou com menos de 16 caracteres.
    #[error("token do basalt-map.toml ausente ou com menos de {MIN_TOKEN_LENGTH} caracteres")]
    InvalidToken,

    /// Endereço de escuta vazio.
    #[error("listen do basalt-map.toml não pode ficar vazio")]
    InvalidListen,
}

/// Configuração efetiva do bridge.
#[derive(Clone, Debug)]
pub struct BridgeConfig {
    /// Endereço `host:porta` em que o WebSocket escuta.
    pub listen: String,
    /// Token compartilhado com o app.
    pub token: SecretToken,
    /// Nome exibido do servidor no `world_info`.
    pub server_name: String,
    /// Versão alvo do Bedrock no `world_info`.
    pub bedrock_version: String,
    /// Seed do mundo no `world_info`; preenchida pelo adaptador do Basalt.
    pub seed: i64,
    /// Quantidade máxima de deltas retidos no histórico.
    pub max_history: usize,
    /// Intervalo entre heartbeats.
    pub heartbeat_interval: Duration,
    /// Intervalo de agrupamento dos deltas em lote.
    pub flush_interval: Duration,
    /// Máximo de conexões simultâneas.
    pub max_connections: usize,
}

impl Default for BridgeConfig {
    fn default() -> Self {
        Self {
            listen: DEFAULT_LISTEN.to_string(),
            token: SecretToken(String::new()),
            server_name: DEFAULT_SERVER_NAME.to_string(),
            bedrock_version: DEFAULT_BEDROCK_VERSION.to_string(),
            seed: 0,
            max_history: DEFAULT_MAX_HISTORY,
            heartbeat_interval: Duration::from_secs(DEFAULT_HEARTBEAT_SECONDS),
            flush_interval: Duration::from_millis(DEFAULT_FLUSH_INTERVAL_MS),
            max_connections: DEFAULT_MAX_CONNECTIONS,
        }
    }
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
struct RawConfig {
    listen: String,
    token: String,
    server_name: String,
    bedrock_version: String,
    max_history: usize,
    heartbeat_seconds: u64,
    flush_interval_ms: u64,
    max_connections: usize,
}

impl Default for RawConfig {
    fn default() -> Self {
        Self {
            listen: DEFAULT_LISTEN.to_string(),
            token: String::new(),
            server_name: DEFAULT_SERVER_NAME.to_string(),
            bedrock_version: DEFAULT_BEDROCK_VERSION.to_string(),
            max_history: DEFAULT_MAX_HISTORY,
            heartbeat_seconds: DEFAULT_HEARTBEAT_SECONDS,
            flush_interval_ms: DEFAULT_FLUSH_INTERVAL_MS,
            max_connections: DEFAULT_MAX_CONNECTIONS,
        }
    }
}

impl BridgeConfig {
    /// Interpreta o conteúdo de `basalt-map.toml`.
    pub fn from_toml_str(text: &str) -> Result<Self, BridgeConfigError> {
        let raw: RawConfig = toml::from_str(text).map_err(BridgeConfigError::Toml)?;
        let token = SecretToken::parse(raw.token)?;
        let listen = raw.listen.trim().to_string();
        if listen.is_empty() {
            return Err(BridgeConfigError::InvalidListen);
        }
        let server_name = if raw.server_name.trim().is_empty() {
            DEFAULT_SERVER_NAME.to_string()
        } else {
            raw.server_name.trim().to_string()
        };
        let bedrock_version = if raw.bedrock_version.trim().is_empty() {
            DEFAULT_BEDROCK_VERSION.to_string()
        } else {
            raw.bedrock_version.trim().to_string()
        };
        Ok(Self {
            listen,
            token,
            server_name,
            bedrock_version,
            seed: 0,
            max_history: raw.max_history.max(1),
            heartbeat_interval: Duration::from_secs(raw.heartbeat_seconds.max(1)),
            flush_interval: Duration::from_millis(raw.flush_interval_ms.max(10)),
            max_connections: raw.max_connections.max(1),
        })
    }

    /// Carrega `path`, devolvendo [`BridgeConfigError::NotConfigured`] se não existir.
    pub fn load(path: &Path) -> Result<Self, BridgeConfigError> {
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Err(BridgeConfigError::NotConfigured(path.to_path_buf()));
            }
            Err(error) => return Err(BridgeConfigError::Read(error)),
        };
        Self::from_toml_str(&text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN: &str = "bm_secret_token_123456";

    #[test]
    fn rejects_short_or_missing_token_without_echoing_it() {
        let short = "curto";
        let error = SecretToken::parse(short).unwrap_err();
        assert!(matches!(error, BridgeConfigError::InvalidToken));
        assert!(!error.to_string().contains(short));

        let error = BridgeConfig::from_toml_str("listen = \"127.0.0.1:0\"").unwrap_err();
        assert!(matches!(error, BridgeConfigError::InvalidToken));
    }

    #[test]
    fn debug_redacts_token() {
        let token = SecretToken::parse(TOKEN).unwrap();
        let config = BridgeConfig {
            token: token.clone(),
            ..BridgeConfig::default()
        };
        assert_eq!(format!("{token:?}"), "SecretToken([REDACTED])");
        assert!(!format!("{config:?}").contains(TOKEN));
    }

    #[test]
    fn parses_toml_with_defaults_and_overrides() {
        let config = BridgeConfig::from_toml_str(&format!(
            r#"
listen = "127.0.0.1:0"
token = "{TOKEN}"
server_name = "Meu Mundo"
max_history = 0
heartbeat_seconds = 0
flush_interval_ms = 1
max_connections = 0
"#
        ))
        .unwrap();
        assert_eq!(config.listen, "127.0.0.1:0");
        assert_eq!(config.server_name, "Meu Mundo");
        assert_eq!(config.bedrock_version, DEFAULT_BEDROCK_VERSION);
        assert_eq!(config.seed, 0);
        assert_eq!(config.max_history, 1);
        assert_eq!(config.heartbeat_interval, Duration::from_secs(1));
        assert_eq!(config.flush_interval, Duration::from_millis(10));
        assert_eq!(config.max_connections, 1);
        assert!(config.token.matches(TOKEN));
        assert!(!config.token.matches("bm_secret_token_123457"));
        assert!(!config.token.matches("bm_secret_token"));
    }

    #[test]
    fn load_reports_missing_file_as_not_configured() {
        let path = std::env::temp_dir().join(format!(
            "bm-basalt-missing-{}.toml",
            std::process::id()
        ));
        let _ = fs::remove_file(&path);
        let error = BridgeConfig::load(&path).unwrap_err();
        assert!(matches!(error, BridgeConfigError::NotConfigured(_)));
    }
}
