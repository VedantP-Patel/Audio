import assert from 'assert';
import fs from 'fs';
import path from 'path';
import { fileURLToPath } from 'url';
import { PathCoordinator } from '../src/workers/path_coordinator.ts';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);

console.log('\n── Running v6.0.0 Network QoS Coordinator & Dynamic Shaping Verification Suite ──\n');

// Test 1: Verify module existence and initial state
{
    const coordinator = new PathCoordinator({ sampleRate: 48000, intervalMs: 500 });
    assert.strictEqual(coordinator.currentTier, 1, 'Initial tier must be Tier 1 (Audiophile Ultra-Lossless)');
    assert.strictEqual(coordinator.fecDensity, '0%', 'Initial FEC density must be 0%');
    console.log('✔ [1/3] PathCoordinator initialization and default Tier 1 ultra-lossless profile verified.');
}

// Test 2: Verify exact multi-tier QoS transitions based on loss rate and jitter telemetry
{
    let lastAdaptationEvent = null;
    const coordinator = new PathCoordinator({
        sampleRate: 48000,
        onQosAdaptation: (payload) => {
            lastAdaptationEvent = payload;
        }
    });

    // Simulate moderate packet loss (1.5% loss, 4.0ms jitter) -> Should trigger Tier 2 Studio Protected
    for (let i = 1; i <= 200; i++) {
        coordinator.recordPacketArrival(i, 4.0);
    }
    coordinator.packetsDropped = 3; // 3 / 203 ~= 1.48% loss
    coordinator.lastJitterMs = 4.5;
    coordinator.evaluateMetrics();

    assert.ok(lastAdaptationEvent, 'must emit qos-adaptation event');
    assert.strictEqual(coordinator.currentTier, 2, 'must transition to Tier 2 (Studio Protected Lossless)');
    assert.strictEqual(coordinator.fecDensity, '1:2', 'must enable 1:2 XOR Parity FEC');
    assert.strictEqual(lastAdaptationEvent.newTier, 2);
    assert.strictEqual(lastAdaptationEvent.formatTag, 4, 'must select 24-bit Studio PCM format');

    // Simulate severe network degradation (4.0% loss, 12ms jitter) -> Should trigger Tier 3 Hybrid Safe Mode
    coordinator.packetsDropped = 10;
    coordinator.packetsReceived = 240; // 10 / 250 = 4.0% loss
    coordinator.lastJitterMs = 12.5;
    coordinator.evaluateMetrics();

    assert.strictEqual(coordinator.currentTier, 3, 'must transition to Tier 3 (Hybrid Safe Mode)');
    assert.strictEqual(coordinator.fecDensity, '1:1', 'must enable 1:1 High FEC density');
    assert.strictEqual(lastAdaptationEvent.newTier, 3);
    assert.strictEqual(lastAdaptationEvent.formatTag, 5, 'must select Hybrid Opus/PCM format');

    // Simulate recovery to pristine clean channel (< 0.1% loss, 1.2ms jitter) -> Should recover to Tier 1
    for (let i = 0; i < 60; i++) {
        coordinator.packetsDropped = 0;
        coordinator.packetsReceived = 500;
        coordinator.lastJitterMs = 1.2;
        coordinator.lastRttMs = 15.0;
        coordinator.evaluateMetrics();
    }

    assert.strictEqual(coordinator.currentTier, 1, 'must recover to Tier 1');
    assert.strictEqual(coordinator.fecDensity, '0%', 'must turn off FEC on clean channel');
    assert.strictEqual(lastAdaptationEvent.newTier, 1);
    assert.strictEqual(lastAdaptationEvent.formatTag, 1, 'must restore 32-bit Float Native format');

    console.log('✔ [2/3] Multi-tier transitions (Tier 1 <-> Tier 2 <-> Tier 3) and FEC density shaping verified.');
}

// Test 3: Verify codebase wiring and DOM custom event dispatch
{
    const fileContent = fs.readFileSync(path.join(__dirname, '../src/workers/path_coordinator.ts'), 'utf8');
    assert.ok(fileContent.includes('export class PathCoordinator'), 'must export PathCoordinator class');
    assert.ok(fileContent.includes("CustomEvent('qos-adaptation'"), 'must dispatch DOM custom event for UI/worklet sync');
    console.log('✔ [3/3] Codebase architecture and event dispatch verified.');
}

console.log('\n=============================================================');
console.log('🚀 ALL NETWORK QOS COORDINATOR CHECKS PASSED (3/3)');
console.log('=============================================================\n');


