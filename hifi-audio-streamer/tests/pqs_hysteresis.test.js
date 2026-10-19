import { readFileSync } from 'fs';
import { resolve, dirname } from 'path';
import { fileURLToPath } from 'url';
import assert from 'assert';
// `path_coordinator.ts` no longer carries `// @ts-nocheck`, so its `interface`
// declarations and parameter annotations have to be stripped before the text can
// be evaluated. Node's own stripper, not the TypeScript compiler API: the
// installed `typescript` is 7.x, which exports only `version`.
import { stripTypeScriptTypes } from 'node:module';

const __filename = fileURLToPath(import.meta.url);
const __dirname = dirname(__filename);
const coordinatorCode = stripTypeScriptTypes(
    readFileSync(resolve(__dirname, '../src/workers/path_coordinator.ts'), 'utf8'),
);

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

// C3/U2. This suite used to assert hysteresis of the *tier* — "Should degrade to
// Tier 3 after sustained massive drops", "Hysteresis prevents rapid flip" — over a
// tier that selected an FEC density and a `formatTag` this project has no consumer
// for, driven through a `recordPacketArrival` sequence-gap estimator that the
// worklet never called and an `evaluateMetrics` that `setInterval` could never have
// scheduled inside an AudioWorkletGlobalScope.
//
// The property worth keeping is the one hysteresis was there to provide, and it now
// lives in the score itself: adaptation is asymmetric. Impairment must register
// immediately, because a link failing now is failing now; recovery must be earned
// over several clean epochs, because one good epoch on a bad link is noise. That
// asymmetry is what stops a score from flapping, and it is what M9 requires of the
// browser's headroom controller too.
function runTest() {
    console.log('--- PathCoordinator score inertia ---');

    // 1: a clean link reaches and holds the top of the range.
    const pc = new PathCoordinator();
    for (let e = 0; e < 5; e++) pc.recordEpoch(375, 0);
    assert.strictEqual(pc.getSummary().pqs, 1.0, 'a clean link scores 1.0');
    assert.ok(pc.hasReading, 'and it is a reading, not an initial value');

    // 2: a single minor drop burst dips the score without collapsing it. 1 lost in
    //    375 is 0.27% — visible, but not a broken link, and it must not read as one.
    pc.recordEpoch(374, 1);
    const minor = pc.getSummary();
    assert.ok(minor.pqs < 1.0, 'a real drop must move the score');
    assert.ok(minor.pqs > 0.7, `0.27% loss must not read as a failing link, got ${minor.pqs}`);

    // 3: recovery from that dip is gradual, not a snap back to perfect.
    pc.recordEpoch(375, 0);
    assert.ok(pc.getSummary().pqs < 1.0, 'one clean epoch does not erase a measured impairment');
    for (let e = 0; e < 10; e++) pc.recordEpoch(375, 0);
    assert.strictEqual(pc.getSummary().pqs, 1.0, 'sustained clean audio does fully restore it');

    // 4: severe sustained loss registers at once and stays down.
    for (let e = 0; e < 5; e++) pc.recordEpoch(125, 250); // 66% loss
    const severe = pc.getSummary();
    assert.ok(severe.pqs <= 0.2, `sustained heavy loss must pin the score low, got ${severe.pqs}`);
    assert.ok(severe.lossRatePercent > 60, `and report the loss, got ${severe.lossRatePercent}%`);

    // 5: a single clean epoch after that does not declare the link healthy again —
    //    the asymmetry that the old tier hysteresis existed to provide.
    pc.recordEpoch(375, 0);
    assert.ok(pc.getSummary().pqs < 0.4,
        `one clean epoch must not recover a link that was just losing 66%, got ${pc.getSummary().pqs}`);

    // 6: sustained stability does recover, on the order of tens of epochs.
    for (let e = 0; e < 60; e++) pc.recordEpoch(375, 0);
    assert.ok(pc.getSummary().pqs > 0.95, 'sustained stability recovers the score');

    // 7: jitter alone, with no loss at all, is enough to pin the score — the link
    //    that arrives complete but unusably late is not a good link.
    const jittery = new PathCoordinator();
    for (let e = 0; e < 40; e++) jittery.recordJitter(60);
    jittery.recordEpoch(375, 0);
    assert.ok(jittery.getSummary().pqs <= 0.2,
        `heavy jitter with zero loss must degrade the score, got ${jittery.getSummary().pqs}`);

    console.log('OK score inertia verified: impairment is immediate, recovery is earned.');
}

runTest();
