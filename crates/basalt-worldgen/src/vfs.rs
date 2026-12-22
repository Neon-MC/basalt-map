//! Visão somente leitura dos dados do Basalt embutidos no binário.
//!
//! As chamadas de leitura de arquivos do gerador passam por aqui quando o caminho
//! começa pela raiz virtual [`ROOT`]. Nenhum arquivo é lido do disco em tempo de execução.

use std::ffi::OsStr;
use std::io;
use std::path::{Component, Path, PathBuf};

include!(concat!(env!("OUT_DIR"), "/embedded_data.rs"));

/// Prefixo virtual usado nas chamadas a [`crate::generator::Generator::new`].
pub const ROOT: &str = "worldgen-data";

fn missing(path: &Path) -> io::Error {
    io::Error::new(
        io::ErrorKind::NotFound,
        format!("dado embutido não encontrado: {}", path.display()),
    )
}

fn relative(path: &Path) -> io::Result<String> {
    let mut components = path.components();
    match components.next() {
        Some(Component::Normal(first)) if first == OsStr::new(ROOT) => {}
        _ => return Err(missing(path)),
    }
    let mut parts = Vec::new();
    for component in components {
        match component {
            Component::Normal(part) => parts.push(part.to_string_lossy().into_owned()),
            _ => return Err(missing(path)),
        }
    }
    Ok(parts.join("/"))
}

fn lookup_file(rel: &str) -> Option<&'static [u8]> {
    FILES
        .binary_search_by(|(name, _)| (*name).cmp(rel))
        .ok()
        .map(|index| FILES[index].1)
}

fn lookup_dir(rel: &str) -> Option<&'static [&'static str]> {
    DIRS.binary_search_by(|(name, _)| (*name).cmp(rel))
        .ok()
        .map(|index| DIRS[index].1)
}

/// Lê um arquivo embutido como bytes.
pub fn read(path: impl AsRef<Path>) -> io::Result<Vec<u8>> {
    let path = path.as_ref();
    let rel = relative(path)?;
    lookup_file(&rel).map(<[u8]>::to_vec).ok_or_else(|| missing(path))
}

/// Lê um arquivo embutido como texto UTF-8.
pub fn read_to_string(path: impl AsRef<Path>) -> io::Result<String> {
    let bytes = read(path)?;
    String::from_utf8(bytes).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

/// Indica se o caminho virtual corresponde a um diretório embutido.
pub fn is_dir(path: impl AsRef<Path>) -> bool {
    relative(path.as_ref())
        .ok()
        .and_then(|rel| lookup_dir(&rel).map(|_| ()))
        .is_some()
}

/// Entrada de diretório embutido.
#[derive(Clone, Debug)]
pub struct DirEntry {
    path: PathBuf,
}

impl DirEntry {
    /// Caminho virtual completo da entrada.
    pub fn path(&self) -> PathBuf {
        self.path.clone()
    }
}

/// Iterador de entradas de um diretório embutido.
pub struct ReadDir {
    entries: std::vec::IntoIter<io::Result<DirEntry>>,
}

impl Iterator for ReadDir {
    type Item = io::Result<DirEntry>;

    fn next(&mut self) -> Option<Self::Item> {
        self.entries.next()
    }
}

/// Lista os filhos de um diretório virtual, com caminhos completos a partir de [`ROOT`].
pub fn read_dir(path: impl AsRef<Path>) -> io::Result<ReadDir> {
    let path = path.as_ref();
    let rel = relative(path)?;
    let children = lookup_dir(&rel).ok_or_else(|| missing(path))?;
    let entries = children
        .iter()
        .map(|child| {
            Ok(DirEntry {
                path: PathBuf::from(ROOT).join(child),
            })
        })
        .collect::<Vec<_>>();
    Ok(ReadDir {
        entries: entries.into_iter(),
    })
}
