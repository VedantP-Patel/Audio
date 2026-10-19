pub const RTCP_NACK_PT: u8 = 205;

#[derive(Debug, Clone)]
pub struct NackPacket {
    pub ssrc: u32,
    pub pid: u16,
    pub blp: u16,
}

impl NackPacket {
    #[must_use]
    pub fn from_missing_sequences(missing: &[u64]) -> Vec<Self> {
        let mut packets = Vec::new();
        if missing.is_empty() {
            return packets;
        }

        let mut i = 0;
        while i < missing.len() {
            let pid = missing[i] as u16;
            let mut blp = 0u16;
            let mut j = i + 1;

            while j < missing.len() {
                let diff = missing[j].wrapping_sub(missing[i]);
                if diff > 0 && diff <= 16 {
                    blp |= 1 << (diff - 1);
                    j += 1;
                } else {
                    break;
                }
            }

            packets.push(Self { ssrc: 0, pid, blp });
            i = j;
        }
        packets
    }

    #[must_use]
    pub fn get_missing_sequences(&self) -> Vec<u16> {
        let mut seqs = vec![self.pid];
        for i in 0..16 {
            if (self.blp & (1 << i)) != 0 {
                seqs.push(self.pid.wrapping_add(i as u16 + 1));
            }
        }
        seqs
    }

    pub fn encode(&self, buf: &mut [u8]) -> usize {
        if buf.len() < 16 {
            return 0;
        }
        buf[0] = 0x81; // V=2, FMT=1
        buf[1] = RTCP_NACK_PT;
        buf[2..4].copy_from_slice(&3u16.to_be_bytes()); // Length=3
        buf[4..8].copy_from_slice(&0u32.to_be_bytes()); // Sender SSRC
        buf[8..12].copy_from_slice(&self.ssrc.to_be_bytes()); // Media SSRC
        buf[12..14].copy_from_slice(&self.pid.to_be_bytes());
        buf[14..16].copy_from_slice(&self.blp.to_be_bytes());
        16
    }

    #[must_use]
    pub fn decode(buf: &[u8]) -> Option<Self> {
        if buf.len() < 16 || (buf[0] & 0xC0) != 0x80 || buf[1] != RTCP_NACK_PT {
            return None;
        }
        let ssrc = u32::from_be_bytes([buf[8], buf[9], buf[10], buf[11]]);
        let pid = u16::from_be_bytes([buf[12], buf[13]]);
        let blp = u16::from_be_bytes([buf[14], buf[15]]);
        Some(Self { ssrc, pid, blp })
    }
}
