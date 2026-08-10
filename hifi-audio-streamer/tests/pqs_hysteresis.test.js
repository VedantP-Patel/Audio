import { readFileSync } from 'fs';
import { resolve, dirname } from 'path';
import { fileURLToPath } from 'url';
import assert from 'assert';

const __filename = fileURLToPath(import.meta.url);
const __dirname = dirname(__filename);
const coordinatorCode = readFileSync(resolve(__dirname, '../src/workers/path_coordinator.ts'), 'utf8');

// Evaluate the file directly to get the PathCoordinator class
let PathCoordinator;
{
    const moduleScope = {};
    const fn = new Function('exports', `
        ${coordinatorCode.replace(/export class/g, 'class').replace(/export /g, '')}
        exports.PathCoordinator = PathCoordinator;
    `);
    fn(moduleScope);
    PathCoordinator = moduleScope.PathCoordinator;
}

function runTest() {
    console.log('--- PathCoordinator PQS Hysteresis Test ---');
    const pc = new PathCoordinator();
    
    // Test 1: Clean network should push PQS to 1.0 and stay Tier 1
    let seq = 1;
    for (let e = 0; e < 5; e++) {
        for (let i = 0; i < 375; i++) pc.recordPacketArrival(seq++, 2.67);
        pc.evaluateMetrics();
    }
    let summary = pc.getSummary();
    assert.strictEqual(summary.tier, 1, 'Should start at Tier 1');
    assert.strictEqual(summary.pqs, 1.0, 'PQS should reach 1.0 on clean network');
    
    // Test 2: Single packet drop burst should NOT flip the tier (Hysteresis)
    seq += 1; // Drop 1 packet (0.26% loss)
    for (let i = 0; i < 374; i++) pc.recordPacketArrival(seq++, 2.67); // rest of epoch
    pc.evaluateMetrics();
    summary = pc.getSummary();
    assert.strictEqual(summary.tier, 1, 'Should remain Tier 1 on minor drop burst due to hysteresis');
    assert(summary.pqs < 1.0 && summary.pqs > 0.7, 'PQS should degrade but stay above degrade threshold');
    
    // Test 3: Sustained drops should degrade to Tier 2 or 3
    for (let e = 0; e < 5; e++) {
        for (let i = 0; i < 200; i++) {
            seq += 2; // massive drop
            pc.recordPacketArrival(seq++, 2.67);
        }
        pc.evaluateMetrics();
    }
    summary = pc.getSummary();
    assert.strictEqual(summary.tier, 3, 'Should degrade to Tier 3 after sustained massive drops');
    assert(summary.pqs < 0.4, 'PQS should be degraded');
    
    // Test 4: Single clean epoch should NOT immediately recover to Tier 1
    for (let i = 0; i < 375; i++) pc.recordPacketArrival(seq++, 2.67);
    pc.evaluateMetrics();
    summary = pc.getSummary();
    assert.strictEqual(summary.tier, 3, 'Should stay in Tier 3 (Hysteresis prevents rapid flip)');
    
    // Test 5: Sustained clean network should recover to Tier 1
    for (let e = 0; e < 60; e++) {
        for (let i = 0; i < 375; i++) pc.recordPacketArrival(seq++, 2.67);
        pc.evaluateMetrics();
    }
    summary = pc.getSummary();
    assert.strictEqual(summary.tier, 1, 'Should recover to Tier 1 after sustained stability');
    assert(summary.pqs > 0.95, 'PQS should be fully recovered');
    
    console.log('✅ PQS Hysteresis verified successfully.');
}

runTest();


