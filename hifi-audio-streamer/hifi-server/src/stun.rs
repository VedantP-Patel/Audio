use std::net::{SocketAddr, UdpSocket};
use std::time::Duration;

pub fn fetch_public_ip() -> Option<SocketAddr> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket
        .set_read_timeout(Some(Duration::from_millis(500)))
        .ok()?;

    let stun_servers = [
        "stun.l.google.com:19302",
        "stun1.l.google.com:19302",
        "stun2.l.google.com:19302",
    ];

    let mut req = [0u8; 20];
    req[0..2].copy_from_slice(&0x0001u16.to_be_bytes()); // Binding Request
    req[4..8].copy_from_slice(&0x2112A442u32.to_be_bytes()); // Magic Cookie
    let tx_id = rand::random::<[u8; 12]>();
    req[8..20].copy_from_slice(&tx_id);

    for server in stun_servers {
        if let Ok(mut addrs) = std::net::ToSocketAddrs::to_socket_addrs(server)
            && let Some(addr) = addrs.next()
        {
            let _ = socket.send_to(&req, addr);
        }
    }

    let mut buf = [0u8; 1024];
    while let Ok((size, _)) = socket.recv_from(&mut buf) {
        if size >= 20 && buf[0..2] == 0x0101u16.to_be_bytes() {
            // Binding Response
            let mut offset = 20;
            while offset < size {
                let attr_type = u16::from_be_bytes([buf[offset], buf[offset + 1]]);
                let attr_len = u16::from_be_bytes([buf[offset + 2], buf[offset + 3]]) as usize;
                offset += 4;

                if attr_type == 0x0020 {
                    // XOR-MAPPED-ADDRESS
                    let family = buf[offset + 1];
                    let port = u16::from_be_bytes([buf[offset + 2], buf[offset + 3]]) ^ 0x2112;
                    if family == 0x01 {
                        // IPv4
                        let ip_bytes = [
                            buf[offset + 4] ^ 0x21,
                            buf[offset + 5] ^ 0x12,
                            buf[offset + 6] ^ 0xA4,
                            buf[offset + 7] ^ 0x42,
                        ];
                        return Some(SocketAddr::new(
                            std::net::IpAddr::V4(std::net::Ipv4Addr::from(ip_bytes)),
                            port,
                        ));
                    }
                }
                offset += attr_len;
            }
        }
    }
    None
}
