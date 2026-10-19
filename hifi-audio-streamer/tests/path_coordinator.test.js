import assert from 'assert';
import fs from 'fs';
import path from 'path';
import { fileURLToPath } from 'url';
import { PathCoordinator } from '../src/workers/path_coordinator.ts';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);

// C3/U2. This suite used to assert the tier machine: "must enable 1:2 XOR Parity
// FEC", "must select 24-bit Studio PCM format", "must dispatch DOM custom event for
// UI/worklet sync". Every one of those assertions passed, and every one described a
// mechanism with no consumer — FEC is deleted from this project, nothing acts on a
// receiver-chosen `formatTag`, the only instance of this class lives in an
// AudioWorkletGlobalScope where `window` does not exist, and `start()` used
// `setInterval`, which does not exist there either, so `evaluateMetrics` never ran
// outside these tests. A green suite over dead code is worse than no suite: it is
// what let a frozen `pqs` of 1.0 be reported to the server and drawn in the
// broadcaster UI as a link-quality score for every listener.
//
// What is left is measurement, so that is what is tested: the score responds to
// impairment, recovers, refuses to score an idle link, and is marked unread until an
// epoch has actually been evaluated.
console.log('\n-- PathCoordinator link-quality measurement --\n');

// 1: initial state is explicitly *not* a reading.
{
    const pc = new PathCoordinator({ sampleRate: 48000 });
    assert.strictEqual(pc.hasReading, false, 'a fresh coordinator has measured nothing');
    assert.strictEqual(pc.getSummary().pqs, 1.0, 'the initial score exists but must not be published');
    console.log('OK [1/5] initial state is unread, not "perfect".');
}

// 2: an idle link is not a failing link.
{
    const pc = new PathCoordinator();
    assert.strictEqual(pc.recordEpoch(0, 0), null, 'an empty epoch is not scored');
    assert.strictEqual(pc.recordEpoch(0, 12), null, 'loss with no arrivals is a stopped stream, not 100% loss');
    assert.strictEqual(pc.hasReading, false, 'neither call counts as a reading');
    console.log('OK [2/5] an epoch with no arrivals is refused rather than scored as total loss.');
}

// 3: sustained loss drives the score down; recovery brings it back.
{
    const pc = new PathCoordinator();
    pc.recordRtt(15);
    pc.recordJitter(1.0);
    for (let i = 0; i < 10; i++) pc.recordEpoch(197, 3); // ~1.5% loss
    const degraded = pc.getSummary();
    assert.ok(pc.hasReading, 'epochs were scored');
    assert.ok(degraded.pqs < 0.9, `1.5% sustained loss must degrade the score, got ${degraded.pqs}`);
    assert.ok(degraded.lossRatePercent > 1.0 && degraded.lossRatePercent < 2.0,
        `loss rate must reflect the epoch, got ${degraded.lossRatePercent}`);

    for (let i = 0; i < 200; i++) pc.recordEpoch(500, 0);
    assert.strictEqual(pc.getSummary().pqs, 1.0, 'a clean link must recover fully');
    assert.strictEqual(pc.getSummary().lossRatePercent, 0, 'and report no loss');
    console.log('OK [3/5] score degrades on loss and recovers on a clean link.');
}

// 4: severe impairment is pinned low immediately, not averaged away.
{
    const pc = new PathCoordinator();
    for (let i = 0; i < 100; i++) pc.recordEpoch(500, 0); // a long clean history
    assert.strictEqual(pc.getSummary().pqs, 1.0);
    pc.recordEpoch(90, 10); // 10% loss, one epoch
    assert.ok(pc.getSummary().pqs <= 0.2,
        `a link losing 10% right now must not read as good because it was good, got ${pc.getSummary().pqs}`);
    console.log('OK [4/5] severe impairment bypasses the average.');
}

// 5: the adaptation fiction is gone and stays gone.
{
    const raw = fs.readFileSync(path.join(__dirname, '../src/workers/path_coordinator.ts'), 'utf8');
    assert.ok(raw.includes('export class PathCoordinator'), 'must export PathCoordinator');
    // Comments are stripped first: the file's own docblock names every one of these
    // in the course of explaining why it no longer has them, and a check that a
    // header cannot mention what it deleted is a check on prose, not on code.
    const src = raw.replace(/\/\*[\s\S]*?\*\//g, '').replace(/\/\/[^\n]*/g, '');
    for (const dead of ['fecDensity', 'formatTag', 'currentTier', 'qos-adaptation', 'setInterval']) {
        assert.ok(!src.includes(dead),
            `${dead} belongs to the deleted adaptation path; nothing consumes it and it must not come back`);
    }
    const pc = new PathCoordinator();
    assert.strictEqual(typeof pc.start, 'undefined', 'there is no timer to start inside a worklet');
    console.log('OK [5/5] no FEC density, no format tag, no tier, no worklet-illegal timer.');
}

console.log('\nALL PATH COORDINATOR CHECKS PASSED (5/5)\n');
