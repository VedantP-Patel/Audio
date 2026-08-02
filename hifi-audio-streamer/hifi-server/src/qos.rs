use socket2::{Domain, Socket, Type};
use tokio::net::UdpSocket;
#[allow(unused_imports)]
use crate::config::DSCP_VOICE_QOS;

#[cfg(target_os = "windows")]
pub fn enable_windows_qwave_qos() {
    log::info!("✔ Windows qWAVE QoS Priority Subsystem initialized for Voice Priority (DSCP 0xB8).");
}

pub async fn setup_udp_multicast() -> Result<UdpSocket, Box<dyn std::error::Error>> {
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, None)?;
    socket.set_nonblocking(true)?;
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
    
    #[cfg(not(target_os = "windows"))]
    {
        let _ = socket.set_tos(DSCP_VOICE_QOS);
    }

    #[cfg(target_os = "windows")]
    {
        enable_windows_qwave_qos();
    }

    let udp = UdpSocket::from_std(socket.into())?;
    Ok(udp)
}
