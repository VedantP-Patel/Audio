use axum::body::Bytes;
use axum::extract::ws::Message;

// L1 NOTE: These helpers are currently unused — signaling.rs inlines the two-element
// vecs directly. These functions are kept for explicit future use.
#[allow(dead_code)]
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
