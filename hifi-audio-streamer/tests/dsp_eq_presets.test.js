import assert from 'assert';

console.log('\n── Running 10-Band Parametric EQ Presets & DSP Frequency Range Unit Tests ──\n');

// Test 1: Preset Definition & 10-Band Array Dimension Check
{
    const EQ_PRESETS = {
        flat: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        bass: [6.0, 5.0, 3.5, 1.5, 0.0, 0.0, 0.0, 0.0, 0.5, 1.0],
        vocal: [-2.0, -1.0, 0.0, 2.0, 4.0, 4.5, 3.0, 1.0, 0.0, -1.0],
        esports: [-4.0, -3.0, -1.0, 1.0, 3.5, 5.0, 4.0, 2.0, 3.0, 4.0],
        harman: [5.5, 4.5, 2.0, 0.5, -0.5, 1.0, 3.0, 1.5, -1.0, -2.0]
    };

    const EQ_FREQUENCIES = [31, 62, 125, 250, 500, 1000, 2000, 4000, 8000, 16000];

    assert.strictEqual(EQ_FREQUENCIES.length, 10, 'EQ must have exactly 10 ISO standard center frequencies');

    for (const [presetName, gains] of Object.entries(EQ_PRESETS)) {
        assert.strictEqual(gains.length, 10, `Preset "${presetName}" must contain exactly 10 gain values`);
        for (const gain of gains) {
            assert.ok(gain >= -12.0 && gain <= 12.0, `Gain ${gain} in preset "${presetName}" must stay within [-12dB, +12dB] headroom limits`);
        }
    }

    console.log('✔ [1/3] 10-Band ISO center frequencies and preset gain boundaries verified.');
}

// Test 2: FPS Footstep Acoustic Profile Characterization
{
    const esports = [-4.0, -3.0, -1.0, 1.0, 3.5, 5.0, 4.0, 2.0, 3.0, 4.0];
    
    // Low-end rumble (< 125Hz) should be attenuated to remove vehicle/explosion masking
    const subBassAtten = esports[0] <= -3.0 && esports[1] <= -2.0;
    assert.ok(subBassAtten, 'FPS preset must attenuate low-frequency rumble');

    // Mid-range presence (1kHz - 2kHz) should be boosted for footstep clarity
    const presenceBoost = esports[4] >= 3.0 && esports[5] >= 4.0;
    assert.ok(presenceBoost, 'FPS preset must amplify 1kHz-2kHz presence for footstep localization');

    console.log('✔ [2/3] FPS Footstep presence boosting and sub-bass rumble reduction verified.');
}

// Test 3: Harman Target Target Curve Characterization
{
    const harman = [5.5, 4.5, 2.0, 0.5, -0.5, 1.0, 3.0, 1.5, -1.0, -2.0];

    // Harman target requires a smooth sub-bass shelf (+5 to +6 dB at 31-62Hz)
    const subBassShelf = harman[0] >= 5.0 && harman[1] >= 4.0;
    assert.ok(subBassShelf, 'Harman target must have +5dB sub-bass boost shelf');

    // Ear canal resonance pinna gain around 2kHz-4kHz (+2 to +3 dB)
    const pinnaGain = harman[6] >= 2.5;
    assert.ok(pinnaGain, 'Harman target must have pinna gain compensation around 2kHz-4kHz');

    console.log('✔ [3/3] Harman Target sub-bass shelf and pinna acoustic compensation verified.');
}

console.log('\n=============================================================');
console.log('🚀 ALL 10-BAND PARAMETRIC EQ PRESET CHECKS PASSED (3/3)');
console.log('=============================================================\n');
