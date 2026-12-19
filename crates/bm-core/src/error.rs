//! Erros de domínio da crate `bm-core`.

use thiserror::Error;

/// Tipo de resultado padrão da crate `bm-core`.
pub type Result<T> = std::result::Result<T, CoreError>;

/// Erros de validação e conversão do domínio.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum CoreError {
    /// Identificador de dimensão não reconhecido.
    #[error("dimensão inválida: {0}")]
    InvalidDimension(String),

    /// Seed em formato inválido (esperado inteiro de 64 bits com sinal).
    #[error("seed inválida: {0}")]
    InvalidSeed(String),
}
