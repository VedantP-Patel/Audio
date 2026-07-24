// Service Worker — Hi-Fi Audio Streamer
// Keeps the app alive in background on mobile via cache and fetch interception
// IMPORTANT: Bump CACHE_NAME version (e.g. hifi-v20, hifi-v21) after every update
// to force all clients to load fresh code from the network.
const CACHE_NAME = 'hifi-v24';

// Only precache files that are NOT cache-busted with a ?v= query string at the
// call site. pcm-player.js / pcm-extractor.js / dsp-kernel.wasm are requested
// with ?v=N from receiver.html / broadcaster.html, so their versioned URL is
// already the cache key — precaching them here under an unversioned path just
// creates a second, stale entry that the old ignoreSearch fallback used to
// match against instead of the current version.
const PRECACHE = [
    '/receiver.html',
    '/pcm-formats.js',
    '/silence.wav'
];

self.addEventListener('install', (e) => {
    e.waitUntil(
        caches.open(CACHE_NAME)
            .then(c => c.addAll(PRECACHE))
            .then(() => console.log('[sw]', CACHE_NAME, 'precache complete'))
            .catch(err => {
                // Don't swallow this silently — a failed precache under the old
                // behavior still activated normally, giving false confidence that
                // offline assets were available when they weren't.
                console.error('[sw] precache failed, some assets may be missing:', err);
            })
        // Note: skipWaiting() intentionally NOT called here — see 'activate' below.
        // We want the new SW to install and wait until it's told to take over,
        // rather than pre-emptively controlling tabs that are mid-playback.
    );
});

self.addEventListener('activate', (e) => {
    e.waitUntil(
        caches.keys()
            .then(keys => Promise.all(keys.filter(k => k !== CACHE_NAME).map(k => caches.delete(k))))
            .then(() => self.clients.claim())
            .then(() => self.clients.matchAll({ type: 'window' }))
            .then(clients => {
                // Tell open tabs a new SW is active so the page can decide when it's
                // safe to reload (e.g. not mid-stream) instead of silently having
                // its fetches intercepted by new logic under old page JS.
                clients.forEach(client => client.postMessage({ type: 'SW_UPDATED', cacheName: CACHE_NAME }));
            })
    );
});

// Network-first strategy for navigation, worklet files, and all JavaScript/Wasm modules
// to guarantee latest code and prevent version mismatches; cache-first for static assets.
self.addEventListener('fetch', (e) => {
    const url = e.request.url;
    const isCodeAsset = e.request.mode === 'navigate' || url.includes('.html') || url.includes('.js') || url.includes('.wasm') || url.includes('socket.io');

    if (isCodeAsset) {
        e.respondWith(
            fetch(e.request)
                .then(response => {
                    if (response && response.status === 200) {
                        const responseClone = response.clone();
                        caches.open(CACHE_NAME).then(cache => cache.put(e.request, responseClone));
                    }
                    return response;
                })
                // Exact match only — NOT ignoreSearch. A request for pcm-player.js?v=20
                // must never resolve to a cached pcm-player.js?v=17 (or unversioned)
                // entry; that mismatch is what produced stale-worklet static/clicking.
                .catch(() => caches.match(e.request))
        );
    } else {
        e.respondWith(
            // FIX(L4): If both cache miss and network fail, return a proper 503 instead
            // of undefined (which previously caused a silent network error with no message).
            caches.match(e.request).then(cached =>
                cached || fetch(e.request).catch(() =>
                    cached || new Response('Offline: resource unavailable', {
                        status: 503, statusText: 'Service Unavailable',
                        headers: { 'Content-Type': 'text/plain' }
                    })
                )
            )
        );
    }
});

// Message relay: keep client tabs awake
self.addEventListener('message', (e) => {
    if (e.data === 'keepalive') {
        // Respond to ping from client to confirm SW is alive
        e.source.postMessage('alive');
    }
    if (e.data === 'skip-waiting') {
        // Page-initiated activation: call this from the client ONLY when it's safe
        // to swap SW versions (e.g. not actively streaming audio). Pair with the
        // 'controllerchange' listener + a location.reload() on the client side.
        self.skipWaiting();
    }
});
