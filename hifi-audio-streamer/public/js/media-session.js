/**
 * HiFi Audio Streamer v7.0.0 — Mobile Playability & MediaSession Engine
 * Handles lock screen media controls, background audio keep-alive, phone call
 * interruption auto-pause/resume, and tab visibility re-sync on phone unlock.
 */

export class MediaSessionController {
  constructor(options = {}) {
    this.audioContext = options.audioContext || null;
    this.socket = options.socket || null;
    this.onReconnectNeeded = options.onReconnectNeeded || null;
    this.wakeLock = null;
    this.wakeLockEnabled = false;
    this.isCallInterrupted = false;

    this.initMediaSession();
    this.initVisibilityHandler();
  }

  initMediaSession() {
    if ('mediaSession' in navigator) {
      navigator.mediaSession.metadata = new MediaMetadata({
        title: 'HiFi Studio Audio Stream',
        artist: 'Zero-Latency Streamer',
        album: 'Audiophile Pass-Through (v7.0.0)',
        artwork: [
          { src: '/manifest.json', sizes: '512x512', type: 'image/png' }
        ]
      });

      navigator.mediaSession.setActionHandler('play', () => {
        if (this.audioContext && this.audioContext.state === 'suspended') {
          this.audioContext.resume();
        }
        navigator.mediaSession.playbackState = 'playing';
      });

      navigator.mediaSession.setActionHandler('pause', () => {
        if (this.audioContext && this.audioContext.state === 'running') {
          this.audioContext.suspend();
        }
        navigator.mediaSession.playbackState = 'paused';
      });

      navigator.mediaSession.setActionHandler('stop', () => {
        if (this.audioContext && this.audioContext.state === 'running') {
          this.audioContext.suspend();
        }
        navigator.mediaSession.playbackState = 'none';
      });
    }

    // AudioContext state change (intercept call interruptions & Bluetooth disconnects)
    if (this.audioContext) {
      this.audioContext.onstatechange = () => {
        console.log(`[AudioContext State] -> ${this.audioContext.state}`);
        if (this.audioContext.state === 'suspended' && 'mediaSession' in navigator) {
          navigator.mediaSession.playbackState = 'paused';
        } else if (this.audioContext.state === 'running' && 'mediaSession' in navigator) {
          navigator.mediaSession.playbackState = 'playing';
        }
      };
    }
  }

  initVisibilityHandler() {
    document.addEventListener('visibilitychange', async () => {
      if (document.visibilityState === 'visible') {
        console.log('[Tab Visibility] Page became visible (Phone Unlocked). Auto-recovering stream...');
        
        // 1. Resume AudioContext if suspended
        if (this.audioContext && this.audioContext.state === 'suspended') {
          try {
            await this.audioContext.resume();
            console.log('[Tab Visibility] AudioContext resumed successfully.');
          } catch (e) {
            console.warn('[Tab Visibility] AudioContext resume error:', e);
          }
        }

        // 2. Re-acquire Screen Wake Lock if user enabled it
        if (this.wakeLockEnabled) {
          this.requestWakeLock();
        }

        // 3. Trigger WebRTC ICE Handshake Re-Sync callback
        if (typeof this.onReconnectNeeded === 'function') {
          this.onReconnectNeeded();
        } else if (this.socket && this.socket.connected) {
          console.log('[Tab Visibility] Emitting viewer-reconnect-request to server...');
          this.socket.emit('viewer-reconnect-request');
        }
      }
    });
  }

  async requestWakeLock() {
    if ('wakeLock' in navigator) {
      try {
        this.wakeLock = await navigator.wakeLock.request('screen');
        this.wakeLockEnabled = true;
        console.log('[WakeLock] Screen Stay Awake locked active.');
        this.wakeLock.addEventListener('release', () => {
          console.log('[WakeLock] Screen Stay Awake released.');
        });
      } catch (err) {
        console.warn('[WakeLock] Request failed:', err);
      }
    }
  }

  async releaseWakeLock() {
    if (this.wakeLock) {
      await this.wakeLock.release();
      this.wakeLock = null;
      this.wakeLockEnabled = false;
    }
  }
}
