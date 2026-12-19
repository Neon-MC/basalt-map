//! Escrita atômica em disco para evitar arquivos corrompidos em quedas ou encerramento brusco.

use crate::StorageError;
use std::fs;
use std::path::Path;

/// Grava `bytes` em um arquivo temporário no mesmo diretório e renomeia atomicamente.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), StorageError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .map(|n| format!("{n}.tmp"))
        .unwrap_or_else(|| "tmp.part".to_string());
    let tmp_path = path.with_file_name(tmp_name);
    fs::write(&tmp_path, bytes)?;
    fs::rename(&tmp_path, path)?;
    Ok(())
}
