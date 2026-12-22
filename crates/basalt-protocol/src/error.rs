use thiserror::Error;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum Error {
    #[error("unexpected end of packet")]
    UnexpectedEof,
    #[error("varint is too long")]
    VarIntTooLong,
    #[error("list of {count} entries exceeds the {remaining} bytes remaining")]
    ListTooLong { count: usize, remaining: usize },
    #[error("invalid NBT: {0}")]
    InvalidNbt(&'static str),
    #[error("unknown compression id {0:#x}")]
    UnknownCompression(u8),
    #[error("compressed batch failed to decompress")]
    BadCompression,
    #[error("decompressed batch exceeds {limit} bytes")]
    BatchTooLarge { limit: usize },
    #[error("empty batch")]
    EmptyBatch,
    #[error("packet {expected} expected, got id {found}")]
    WrongPacket { expected: u32, found: u32 },
    #[error("{0} can only be encoded")]
    EncodeOnly(&'static str),
    #[error("{0} trailing bytes after packet")]
    TrailingBytes(usize),
    #[error("invalid {0}")]
    Invalid(&'static str),
}
