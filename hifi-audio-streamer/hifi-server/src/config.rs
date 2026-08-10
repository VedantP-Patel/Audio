pub const MULTICAST_ADDR: &str = "239.255.0.1:41234";
#[allow(dead_code)]
pub const DSCP_VOICE_QOS: u32 = 0xB8; // Expedited Forwarding (Voice Priority 0xB8)
#[allow(dead_code)]
pub const CHUNK_HEADER: &str = r#"451-["audio-stream-chunk",{"_placeholder":true,"num":0}]"#;
#[allow(dead_code)]
pub const CHUNK_HEADER_TARGETED: &str = r#"451-["audio-stream-chunk-targeted",{"_placeholder":true,"num":0}]"#;
