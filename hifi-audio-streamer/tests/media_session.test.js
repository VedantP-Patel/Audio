import assert from 'assert';
import { MediaSessionController } from '../public/js/media-session.js';

// Mock Browser Globals
global.MediaMetadata = class MediaMetadata { constructor(opts) { Object.assign(this, opts); } };
const mockListeners = {};
global.document = {
    visibilityState: 'hidden',
    addEventListener: (evt, cb) => { mockListeners[evt] = cb; }
};

const mockMediaSession = {
    metadata: null,
    playbackState: 'none',
    handlers: {},
    setActionHandler: function(action, handler) { this.handlers[action] = handler; }
};

const mockWakeLock = {
    released: false,
    addEventListener: () => {},
    release: async function() { this.released = true; }
};

if (global.navigator) {
    global.navigator.mediaSession = mockMediaSession;
    global.navigator.wakeLock = { request: async () => mockWakeLock };
} else {
    global.navigator = {
        mediaSession: mockMediaSession,
        wakeLock: { request: async () => mockWakeLock }
    };
}

async function runTests() {
    console.log('[Test] Running media_session.test.js');

    let audioContextResumed = false;
    let audioContextSuspended = false;
    
    const mockAudioContext = {
        state: 'suspended',
        resume: async () => { 
            mockAudioContext.state = 'running'; 
            audioContextResumed = true; 
            if (mockAudioContext.onstatechange) mockAudioContext.onstatechange();
        },
        suspend: async () => { 
            mockAudioContext.state = 'suspended'; 
            audioContextSuspended = true; 
            if (mockAudioContext.onstatechange) mockAudioContext.onstatechange();
        },
        onstatechange: null
    };

    let reconnectEmitted = false;
    const mockSocket = {
        connected: true,
        emit: (evt) => { if (evt === 'viewer-reconnect-request') reconnectEmitted = true; }
    };

    const controller = new MediaSessionController({
        audioContext: mockAudioContext,
        socket: mockSocket
    });

    // Test 1: Initialization sets up metadata
    assert.ok(mockMediaSession.metadata !== null, "Media metadata should be initialized");
    assert.strictEqual(mockMediaSession.metadata.title, 'HiFi Studio Audio Stream');

    // Test 2: AudioContext state change updates MediaSession playbackState
    await mockAudioContext.resume();
    assert.strictEqual(mockMediaSession.playbackState, 'playing', "Playback state should track AudioContext running");
    
    await mockAudioContext.suspend();
    assert.strictEqual(mockMediaSession.playbackState, 'paused', "Playback state should track AudioContext suspended");

    // Test 3: MediaSession action handlers (play/pause)
    await mockMediaSession.handlers['play']();
    assert.strictEqual(mockAudioContext.state, 'running', "Play action should resume AudioContext");

    await mockMediaSession.handlers['pause']();
    assert.strictEqual(mockAudioContext.state, 'suspended', "Pause action should suspend AudioContext");

    // Test 4: Tab visibility unlock triggers reconnect & wake lock
    assert.ok(mockListeners['visibilitychange'], "Visibility change listener should be registered");
    
    // Simulate lock screen waking up
    mockAudioContext.state = 'suspended';
    audioContextResumed = false;
    global.document.visibilityState = 'visible';
    controller.wakeLockEnabled = true; // Pretend user had it on
    
    await mockListeners['visibilitychange']();
    
    assert.ok(audioContextResumed, "Visibility unlock should auto-resume AudioContext");
    assert.ok(reconnectEmitted, "Visibility unlock should emit viewer-reconnect-request to server");

    console.log('[Test] media_session.test.js passed! ✅');
}

runTests().catch(err => {
    console.error('Test failed:', err);
    process.exit(1);
});


