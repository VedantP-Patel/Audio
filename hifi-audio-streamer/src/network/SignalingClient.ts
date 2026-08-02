// @ts-nocheck
import { io, Socket } from 'socket.io-client';

export type SignalingRole = 'receiver' | 'broadcaster';

export class SignalingClient {
    private socket: Socket;
    public onPinValidated?: (valid: boolean) => void;
    public onBroadcasterJoined?: () => void;
    public onOffer?: (offer: RTCSessionDescriptionInit) => void;
    public onCandidate?: (candidate: RTCIceCandidateInit) => void;

    constructor() {
        this.socket = io({ transports: ['websocket'], reconnectionDelayMax: 10000, auth: { version: '7.0.0' } });
        this.socket.binaryType = 'arraybuffer';
        this.setupListeners();
    }

    private setupListeners() {
        this.socket.on('pin_validated', (res) => {
            if (this.onPinValidated) this.onPinValidated(res.valid);
        });

        this.socket.on('broadcaster_joined', () => {
            if (this.onBroadcasterJoined) this.onBroadcasterJoined();
        });

        this.socket.on('offer', (data: { offer: RTCSessionDescriptionInit }) => {
            if (this.onOffer) this.onOffer(data.offer);
        });

        this.socket.on('ice-candidate', (data: { candidate: RTCIceCandidateInit }) => {
            if (this.onCandidate) this.onCandidate(data.candidate);
        });
    }

    public joinRoom(pin: string, role: SignalingRole) {
        // M6 FIX: The server has no 'join' event handler — it only handles
        // 'join-broadcaster' and 'join-receiver'. Emitting the wrong event name
        // caused all join attempts to be silently ignored by the server.
        if (role === 'broadcaster') {
            this.socket.emit('join-broadcaster', { pin });
        } else {
            this.socket.emit('join-receiver', { pin });
        }
    }

    public sendAnswer(answer: RTCSessionDescriptionInit) {
        this.socket.emit('answer', { answer });
    }

    public sendCandidate(candidate: RTCIceCandidateInit) {
        this.socket.emit('ice-candidate', { candidate });
    }

    public get id() {
        return this.socket.id;
    }
}

