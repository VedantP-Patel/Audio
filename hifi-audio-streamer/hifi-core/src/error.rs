use thiserror::Error;

#[derive(Debug, Error)]
pub enum HifiCoreError {
    #[error("Opus encode error: {0}")]
    OpusEncode(String),
    #[error("Opus decode error: {0}")]
    OpusDecode(String),
    #[error("Opus initialization error: {0}")]
    OpusInit(String),
    #[error("FLAC encode error: {0}")]
    FlacEncode(String),
    #[error("FLAC decode error: {0}")]
    FlacDecode(String),
    #[error("Packet too short: expected {expected}, got {actual}")]
    PacketTooShort { expected: usize, actual: usize },
    #[error("Unknown error: {0}")]
    Unknown(String),
}
