import { SignalingClient } from './SignalingClient.js';

export class WebRTCClient {
    private pc: RTCPeerConnection | null = null;
    private dataChannel: RTCDataChannel | null = null;
    public onAudioPacket?: (data: ArrayBuffer) => void;
    public onConnectionStateChange?: (state: string) => void;

    constructor(private signaling: SignalingClient) {
        this.signaling.onOffer = this.handleOffer.bind(this);
        this.signaling.onCandidate = this.handleCandidate.bind(this);
    }

    private createPeerConnection() {
        this.pc = new RTCPeerConnection({
            iceServers: [
                { urls: 'stun:stun.l.google.com:19302' },
                { urls: 'stun:stun1.l.google.com:19302' }
            ]
        });

        this.pc.onicecandidate = (e) => {
            if (e.candidate) {
                this.signaling.sendCandidate(e.candidate);
            }
        };

        this.pc.onconnectionstatechange = () => {
            if (this.onConnectionStateChange && this.pc) {
                this.onConnectionStateChange(this.pc.connectionState);
            }
        };

        this.pc.ondatachannel = (e) => {
            this.dataChannel = e.channel;
            this.dataChannel.binaryType = 'arraybuffer';
            this.dataChannel.onmessage = (event) => {
                if (this.onAudioPacket && event.data instanceof ArrayBuffer) {
                    this.onAudioPacket(event.data);
                }
            };
        };
    }

    private async handleOffer(offer: RTCSessionDescriptionInit) {
        if (!this.pc) this.createPeerConnection();
        await this.pc!.setRemoteDescription(new RTCSessionDescription(offer));
        const answer = await this.pc!.createAnswer();
        await this.pc!.setLocalDescription(answer);
        this.signaling.sendAnswer(answer);
    }

    private handleCandidate(candidate: RTCIceCandidateInit) {
        // H8 FIX: A null candidate is the valid end-of-candidates signal (RFC 8838 §9).
        // Calling addIceCandidate(null) throws in some browsers. Also guard against the
        // peer connection already being in 'closed' state, which also throws.
        if (!this.pc || !candidate || this.pc.signalingState === 'closed') return;
        this.pc.addIceCandidate(new RTCIceCandidate(candidate)).catch(console.error);
    }
}
