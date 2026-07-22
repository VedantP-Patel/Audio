/**
 * HiFi Audio Streamer — Automated Maintenance & Pruning Utility (`v5.0.0`)
 * 
 * This tool safely removes legacy JavaScript fallback blocks (`// === [START_LEGACY_JS_FALLBACK] ===`
 * to `// === [END_LEGACY_JS_FALLBACK] ===`) from `pcm-extractor.js` and `pcm-player.js` once the
 * 100% WebAssembly + Rust native architecture has been fully verified across your target devices.
 * 
 * Usage:
 *   Dry-run check:  node scripts/prune-legacy.js
 *   Execute prune:  node scripts/prune-legacy.js --confirm
 *   (or simply run: npm run prune-legacy)
 */

import fs from 'fs';
import path from 'path';
import { fileURLToPath } from 'url';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);

const TARGET_FILES = [
    path.join(__dirname, '../public/pcm-extractor.js'),
    path.join(__dirname, '../public/pcm-player.js')
];

const START_MARKER = '// === [START_LEGACY_JS_FALLBACK] ===';
const END_MARKER = '// === [END_LEGACY_JS_FALLBACK] ===';

const isConfirm = process.argv.includes('--confirm');

console.log('── HiFi Audio Streamer: Legacy Code Maintenance & Pruning Engine ──\n');

let totalPruned = 0;

for (const filePath of TARGET_FILES) {
    if (!fs.existsSync(filePath)) {
        console.warn(`[SKIP] File not found: ${filePath}`);
        continue;
    }

    const content = fs.readFileSync(filePath, 'utf8');
    const fileName = path.basename(filePath);

    // Count blocks
    let blockCount = 0;
    let searchIndex = 0;
    while ((searchIndex = content.indexOf(START_MARKER, searchIndex)) !== -1) {
        blockCount++;
        searchIndex += START_MARKER.length;
    }

    if (blockCount === 0) {
        console.log(`[CLEAN] ${fileName} contains no legacy fallback blocks.`);
        continue;
    }

    console.log(`[FOUND] ${fileName} contains ${blockCount} legacy fallback block(s).`);

    if (isConfirm) {
        // Safety check: ensure active Wasm/DSP processing branch exists before and after pruning
        if (!content.includes('useDspKernel') && !content.includes('useWasm')) {
            console.error(`[ABORT] Cannot prune ${fileName}: No active WebAssembly or DSP kernel branch found outside legacy markers. Pruning would leave audio capture/playback empty!`);
            continue;
        }

        // Create safety backup
        const backupPath = filePath.replace(/\.js$/, '.legacy.backup.js');
        fs.copyFileSync(filePath, backupPath);
        console.log(`  -> Created safety backup at ${path.basename(backupPath)}`);

        // Prune blocks using regex with dotAll across multiple lines
        const regex = new RegExp(`${escapeRegExp(START_MARKER)}[\\s\\S]*?${escapeRegExp(END_MARKER)}`, 'g');
        const prunedContent = content.replace(regex, '// Legacy JavaScript fallback block pruned via automated maintenance tool (npm run prune-legacy)');

        // Post-pruning safety verification
        if (!prunedContent.includes('useDspKernel') && !prunedContent.includes('useWasm')) {
            console.error(`[ABORT] Post-pruning verification failed for ${fileName}: Pruned content lacks active Wasm/DSP branch.`);
            continue;
        }

        fs.writeFileSync(filePath, prunedContent, 'utf8');
        console.log(`  ✔ Successfully pruned ${blockCount} block(s) from ${fileName}.`);
        totalPruned += blockCount;
    }
}

if (!isConfirm && totalPruned === 0) {
    console.log('\n[DRY RUN COMPLETE] To permanently remove these legacy fallback blocks and keep only pure Wasm/Rust paths, run:\n  npm run prune-legacy');
} else if (isConfirm) {
    console.log(`\n✔ [PRUNING COMPLETE] Pruned ${totalPruned} legacy fallback block(s) across target files.`);
}

function escapeRegExp(string) {
    return string.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
}
