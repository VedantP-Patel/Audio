use axum::body::Bytes;
use axum::extract::ws::Message;
use crate::config::{CHUNK_HEADER, CHUNK_HEADER_TARGETED};

#[allow(dead_code)]
pub fn create_broadcast_chunk_messages(data: Bytes) -> Vec<Message> {
    vec![
        Message::Text(CHUNK_HEADER.into()),
        Message::Binary(data),
    ]
}

#[allow(dead_code)]
pub fn create_targeted_chunk_messages(data: Bytes) -> Vec<Message> {
    vec![
        Message::Text(CHUNK_HEADER_TARGETED.into()),
        Message::Binary(data),
    ]
}
