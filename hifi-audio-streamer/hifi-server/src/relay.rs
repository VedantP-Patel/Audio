use axum::body::Bytes;
use axum::extract::ws::Message;
use crate::config::{CHUNK_HEADER, CHUNK_HEADER_TARGETED};

// L1 NOTE: These helpers are currently unused — signaling.rs inlines the two-element
// vecs directly. Removed #[allow(dead_code)] so the compiler warns if they remain
// uncalled after future refactors. Either wire them into signaling.rs or delete them.
pub fn create_broadcast_chunk_messages(data: Bytes) -> Vec<Message> {
    vec![
        Message::Text("__BCAST_CHUNK__".into()),
        Message::Binary(data),
    ]
}

pub fn create_targeted_chunk_messages(data: Bytes) -> Vec<Message> {
    vec![
        Message::Text("__BCAST_CHUNK__".into()),
        Message::Binary(data),
    ]
}
