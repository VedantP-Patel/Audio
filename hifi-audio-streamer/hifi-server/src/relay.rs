use axum::body::Bytes;
use axum::extract::ws::Message;

/// The two-message framing every audio chunk goes out as: a text marker followed
/// by the binary payload.
///
/// This used to be two functions, `create_broadcast_chunk_messages` and
/// `create_targeted_chunk_messages`, with byte-identical bodies and one of them
/// marked `#[allow(dead_code)]` under a comment claiming both were unused (they
/// were not — `signaling.rs` calls both). Two copies of one framing is how the
/// broadcast and targeted paths come to disagree about the marker, so there is one
/// now. If the two paths ever genuinely need different framing, that is a new
/// function with a reason, not a silent divergence.
pub fn create_chunk_messages(data: Bytes) -> Vec<Message> {
    vec![
        Message::Text("__BCAST_CHUNK__".into()),
        Message::Binary(data),
    ]
}
