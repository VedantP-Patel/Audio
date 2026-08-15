import assert from 'assert';

console.log('\n── Running O(1) 512-Bit Sliding Window Bitmask Deduplication Unit Tests ──\n');

// Test 1: In-order packet sequence processing
{
    const state = {
        highestSeq: 0,
        bitmap: new Uint32Array(16),
        initialized: false
    };
    let dedupDropCount = 0;
    let acceptedPackets = [];

    function processSeq(seq) {
        if (seq === 0) return;
        if (!state.initialized) {
            state.highestSeq = seq;
            state.bitmap[0] = 1;
            state.initialized = true;
            acceptedPackets.push(seq);
            return;
        }
        const diff = (seq - state.highestSeq) | 0;
        if (diff === 0) {
            dedupDropCount++;
            return;
        } else if (diff > 0) {
            if (diff >= 512) {
                state.bitmap.fill(0);
            } else {
                const wordShift = diff >>> 5;
                const bitShift = diff & 31;
                if (wordShift > 0) {
                    for (let i = 15; i >= wordShift; i--) {
                        state.bitmap[i] = state.bitmap[i - wordShift];
                    }
                    for (let i = 0; i < wordShift; i++) {
                        state.bitmap[i] = 0;
                    }
                }
                if (bitShift > 0) {
                    let carry = 0;
                    for (let i = 0; i < 16; i++) {
                        const newCarry = state.bitmap[i] >>> (32 - bitShift);
                        state.bitmap[i] = ((state.bitmap[i] << bitShift) | carry) >>> 0;
                        carry = newCarry;
                    }
                }
            }
            state.highestSeq = seq;
            state.bitmap[0] = (state.bitmap[0] | 1) >>> 0;
            acceptedPackets.push(seq);
        } else {
            const age = -diff;
            if (age >= 512) {
                dedupDropCount++;
                return;
            }
            const wordIdx = age >>> 5;
            const bitIdx = age & 31;
            const mask = (1 << bitIdx) >>> 0;
            if ((state.bitmap[wordIdx] & mask) !== 0) {
                dedupDropCount++;
                return;
            }
            state.bitmap[wordIdx] = (state.bitmap[wordIdx] | mask) >>> 0;
            acceptedPackets.push(seq);
        }
    }

    for (let i = 1; i <= 100; i++) {
        processSeq(i);
    }

    assert.strictEqual(acceptedPackets.length, 100, 'All 100 sequential packets must be accepted');
    assert.strictEqual(dedupDropCount, 0, 'No false drops on sequential stream');
    console.log('✔ [1/3] Sequential packet stream ingestion verified.');

    // Test 2: Exact duplicates & Out-of-order arrival within window
    processSeq(100); // Duplicate of highest
    processSeq(95);  // Duplicate of past packet
    processSeq(50);  // Duplicate of past packet
    assert.strictEqual(dedupDropCount, 3, 'All 3 duplicate arrivals must be detected and dropped');

    // Out of order packet that was missing: seq 105 arrives first, then 102, 103, 104
    processSeq(105);
    processSeq(102);
    processSeq(103);
    processSeq(104);
    assert.strictEqual(acceptedPackets.length, 104, 'Out of order packets within window must be accepted');
    
    // Now simulate duplicate arrival of 103
    processSeq(103);
    assert.strictEqual(dedupDropCount, 4, 'Duplicate of out-of-order packet must be dropped');
    console.log('✔ [2/3] Out-of-order arrival and duplicate drop within 512-bit window verified.');

    // Test 3: Large forward jump and old packet rejection (> 512 packets old)
    processSeq(1000); // Large jump > 512
    assert.strictEqual(state.highestSeq, 1000, 'Highest sequence should advance to 1000');
    
    // Packet 100 is now 900 packets behind highestSeq (> 512)
    processSeq(100);
    assert.strictEqual(dedupDropCount, 5, 'Packet older than 512 window must be dropped');
    console.log('✔ [3/3] Large forward jump and stale packet rejection (> 512) verified.');
}

console.log('\n=============================================================');
console.log('🚀 ALL O(1) BITMASK SLIDING WINDOW DEDUP CHECKS PASSED (3/3)');
console.log('=============================================================\n');
