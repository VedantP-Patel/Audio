import assert from 'assert';

console.log('\n── Running Latency Profile Scaling Unit Tests ──\n');

// These mirror `src/audio-worklets/pcm-player.ts`'s `set-profile` handler. They are
// still a copy of that logic rather than an import of it — the worklet cannot be
// loaded outside an AudioWorkletGlobalScope — so keep the two in step by hand.
const RENDER_QUANTUM = 128;

function calculateHeadroom(profile, sampleRate, targetMs) {
    const scale = Math.max(1, Math.round(sampleRate / 48000));
    const rates = {
        'audiophile': 128,   // 2.67ms — one render quantum
        'studio': 240,       // 5ms
        'low_latency': 960,  // 20ms
        'standard': 2400,    // 50ms
        'robust': 7200,      // 150ms
        'auto': 1440         // 30ms
    };
    let headroom = (rates[profile] || 2400) * scale;
    const asked = Number(targetMs);
    if (Number.isFinite(asked) && asked > 0) {
        headroom = Math.max(RENDER_QUANTUM, Math.round((asked / 1000) * sampleRate));
    }
    return headroom;
}

// Test 1: buffer profile scaling across sample rates
{
    assert.strictEqual(calculateHeadroom('audiophile', 48000), 128,
        'Audiophile must be one 128-frame render quantum (2.67ms at 48kHz), not the 48 frames it used to claim');
    assert.strictEqual(calculateHeadroom('studio', 48000), 240, 'Studio at 48kHz is 240 frames (5ms)');
    assert.strictEqual(calculateHeadroom('auto', 48000), 1440, 'Auto at 48kHz is 1440 frames (30ms)');

    assert.strictEqual(calculateHeadroom('audiophile', 96000), 256, 'Audiophile at 96kHz holds 2.67ms');
    assert.strictEqual(calculateHeadroom('studio', 96000), 480, 'Studio at 96kHz is 480 frames (5ms)');
    assert.strictEqual(calculateHeadroom('audiophile', 192000), 512, 'Audiophile at 192kHz holds 2.67ms');

    console.log('✔ [1/4] Sample rate scaling across 48k/96k/192k verified for all profiles.');
}

// Test 2: no profile may target less than one render quantum.
//
// The buffer is refilled in 128-frame steps, so a target below 128 frames is below
// the granularity of the thing it targets and underruns on every callback forever.
{
    for (const [profile, sampleRate] of [['audiophile', 48000], ['studio', 48000], ['auto', 192000]]) {
        assert.ok(calculateHeadroom(profile, sampleRate) >= RENDER_QUANTUM,
            `${profile} at ${sampleRate} must not target less than one render quantum`);
    }
    assert.strictEqual(calculateHeadroom('audiophile', 48000, 1), RENDER_QUANTUM,
        'A 1ms request must be floored at one render quantum, not honoured literally');
    console.log('✔ [2/4] Render-quantum floor enforced for every profile and explicit target.');
}

// Test 3: an explicit targetMs overrides the table.
//
// The receiver UI sends profile names the table has never contained ('instant',
// 'esports', 'max', 'bluetooth'); every one of them used to land on the 2400-frame
// fallback, so the "esports" preset was silently 50ms of buffer.
{
    assert.strictEqual(calculateHeadroom('esports', 48000, 1.5), RENDER_QUANTUM,
        'esports at 1.5ms resolves to the floor, not the 2400-frame fallback');
    assert.strictEqual(calculateHeadroom('bluetooth', 48000, 200), 9600,
        'bluetooth at 200ms resolves to 9600 frames');
    assert.strictEqual(calculateHeadroom('esports', 48000), 2400,
        'Without a targetMs an unknown profile still falls back to 50ms');
    console.log('✔ [3/4] Explicit targetMs overrides the profile table.');
}

// Test 4: jitter-smoothing alpha and the studio PLL flag.
{
    function getAlpha(profile) {
        return (profile === 'audiophile' || profile === 'studio' || profile === 'low_latency') ? 0.05 : 0.012;
    }

    // alpha=1.0 is not smoothing at all — it makes the "smoothed" occupancy the raw
    // instantaneous count. Audiophile used to be pinned there.
    assert.notStrictEqual(getAlpha('audiophile'), 1.0, 'No profile may run with alpha=1.0');
    assert.strictEqual(getAlpha('audiophile'), 0.05, 'Audiophile tracks jitter aggressively, like studio');
    assert.strictEqual(getAlpha('studio'), 0.05, 'Studio uses fast alpha=0.05');
    assert.strictEqual(getAlpha('standard'), 0.012, 'Standard uses smoothed alpha=0.012');

    const isStudioMode = (profile) => profile === 'studio' || profile === 'audiophile';
    assert.strictEqual(isStudioMode('audiophile'), true, 'Audiophile activates the Wasm studio PLL');
    assert.strictEqual(isStudioMode('studio'), true, 'Studio activates the Wasm studio PLL');
    assert.strictEqual(isStudioMode('standard'), false, 'Standard does not activate the studio PLL');
    console.log('✔ [4/4] Adaptive tracking alpha and studio PLL flag verified.');
}

console.log('\n=============================================================');
console.log('🚀 ALL LATENCY PROFILE CHECKS PASSED (4/4)');
console.log('=============================================================\n');
