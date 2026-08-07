use socket2::{Domain, Socket, Type};
use std::net::UdpSocket;
#[allow(unused_imports)]
use crate::config::DSCP_VOICE_QOS;


pub async fn setup_udp_multicast() -> Result<UdpSocket, Box<dyn std::error::Error>> {
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, None)?;
    socket.set_nonblocking(false)?;
    // M3 FIX: set_reuse_address(true) fails on Windows with WSAENOPROTOOPT for UDP/DGRAM
    // sockets on some OS versions/configurations. The TCP socket in main.rs already guards
    // this with #[cfg(not(target_os = "windows"))]; apply the same guard here.
    #[cfg(not(target_os = "windows"))]
    socket.set_reuse_address(true)?;
    socket.set_broadcast(true)?;
    socket.set_multicast_ttl_v4(16)?; // TTL=16 allows crossing subnets (was 2)
    socket.set_multicast_loop_v4(false)?;
    
    // CRITICAL FIX: Bind the socket to port 41234 so the server can receive UDP
    // ping packets from the Android app to learn its IP and port.
    let bind_addr: std::net::SocketAddr = "0.0.0.0:41234".parse()?;
    socket.bind(&bind_addr.into())?;
    
    // Apply DSCP Expedited Forwarding (QoS) to prioritize audio over standard Wi-Fi traffic.
    if let Err(e) = socket.set_tos(DSCP_VOICE_QOS) {
        tracing::warn!("Could not set TOS/DSCP QoS (requires Admin/Root on some OSs): {}", e);
    }

    // Reverted OPT-8: Pinning OS send buffer to 4KB caused WSAEWOULDBLOCK on Windows,
    // which forced the async send_to to yield, blocking the server broadcast loop and
    // causing massive latency build-up. We now use the OS default buffer size.
    let _ = socket.set_recv_buffer_size(64 * 1024);

    let udp: UdpSocket = socket.into();
    // Revert socket back to blocking mode for dedicated thread
    udp.set_nonblocking(false)?;
    Ok(udp)
}
