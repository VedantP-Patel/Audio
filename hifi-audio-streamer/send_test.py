import socket, struct
sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
hdr = bytearray(16)
hdr[0] = 1                       # format = Float32
sr = 48000
hdr[1] = sr & 0xFF
hdr[2] = (sr >> 8) & 0xFF
hdr[3] = (sr >> 16) & 0xFF
hdr[4:8] = (1).to_bytes(4, 'little')   # seq=1
payload = struct.pack('<f', 0.1) + struct.pack('<f', 0.1)  # one stereo float32 frame
pkt = hdr + payload
sock.sendto(pkt, ('10.198.184.79', 41234))
print('sent', len(pkt))
