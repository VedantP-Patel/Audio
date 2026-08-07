// @ts-nocheck
import { io, Socket } from 'socket.io-client';

export type SignalingRole = 'receiver' | 'broadcaster';

export class SignalingClient {
    private socket: Socket;
    public onPinValidated?: (valid: boolean) => void;
    public onBroadcasterJoined?: () => void;
    
    public onReceiverRegistered?: (data: any) => void;
    public onBroadcasterRegistered?: (data: any) => void;
    public onViewerJoined?: (data: any) => void;
    public onJoinError?: (data: any) => void;
    
    public onOffer?: (offer: RTCSessionDescriptionInit) => void;
    public onCandidate?: (candidate: RTCIceCandidateInit) => void;

    constructor() {
        this.socket = io({ transports: ['websocket'], reconnectionDelayMax: 10000, auth: { version: '7.0.0' } });
        this.socket.binaryType = 'arraybuffer';
        this.setupListeners();
    }

    private setupListeners() {
        // Legacy fallbacks (optional)
        this.socket.on('pin_validated', (res) => {
            if (this.onPinValidated) this.onPinValidated(res.valid);
        });
        this.socket.on('broadcaster_joined', () => {
            if (this.onBroadcasterJoined) this.onBroadcasterJoined();
        });

        // Current Server Events
        this.socket.on('receiver-registered', (data) => {
            if (this.onReceiverRegistered) this.onReceiverRegistered(data);
            if (this.onPinValidated) this.onPinValidated(true);
        });
        
        this.socket.on('broadcaster-registered', (data) => {
            if (this.onBroadcasterRegistered) this.onBroadcasterRegistered(data);
            if (this.onPinValidated) this.onPinValidated(true);
        });
        
        this.socket.on('viewer-joined', (data) => {
            if (this.onViewerJoined) this.onViewerJoined(data);
            if (this.onBroadcasterJoined) this.onBroadcasterJoined(); // map for legacy consumers
        });
        
        this.socket.on('join-error', (data) => {
            if (this.onJoinError) this.onJoinError(data);
            if (this.onPinValidated) this.onPinValidated(false); // map for legacy consumers
        });

        this.socket.on('offer', (data: { offer: RTCSessionDescriptionInit }) => {
            if (this.onOffer) this.onOffer(data.offer);
        });

        this.socket.on('ice-candidate', (data: { candidate: RTCIceCandidateInit }) => {
            if (this.onCandidate) this.onCandidate(data.candidate);
        });
    }

    public joinRoom(pin: string, role: SignalingRole, token?: string, sessionId?: string, clientPubKey?: string) {
        if (role === 'broadcaster') {
            this.socket.emit('join-broadcaster', { pin, token });
        } else {
            this.socket.emit('join-receiver', { pin, sessionId, clientPubKey });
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
