#!/usr/bin/env node
/**
 * build-worklets.js — Bundle AudioWorklet processor files into self-contained
 * ES-module scripts that can be served directly from /public/ and loaded via
 * audioCtx.audioWorklet.addModule().
 *
 * Produces:
 *   public/pcm-extractor.js  — from src/audio/PCMExtractorWorklet.ts
 *   public/pcm-player.js     — from src/audio-worklets/pcm-player.ts
 *
 * Both files have all imports inlined (no external dependencies at runtime).
 * The dsp-kernel_bg.wasm reference inside dsp-kernel.js is resolved via
 * import.meta.url at runtime from the /public/ root, so dsp-kernel_bg.wasm
 * must already be present in /public/ (ensured by build-wasm.js).
 */

import { build } from 'vite';
import { resolve, dirname } from 'path';
import { fileURLToPath } from 'url';
import fs from 'fs';
import { execFileSync } from 'child_process';

const __filename = fileURLToPath(import.meta.url);
const __dirname = dirname(__filename);
const ROOT = resolve(__dirname, '..');
const PUBLIC = resolve(ROOT, 'public');

/**
 * Build a single worklet entry to a self-contained ESM bundle.
 * @param {string} entry   - Absolute path to the TypeScript/JS worklet entry.
 * @param {string} outFile - Output filename (placed in /public/).
 */
async function buildWorklet(entry, outFile) {
    const outPath = resolve(PUBLIC, outFile);
    console.log(`\nBundling: ${entry.replace(ROOT + '\\', '')}`);
    console.log(`      --> public/${outFile}`);

    await build({
        root: ROOT,
        // Don't load the project vite.config.ts (it configures a multi-page app)
        configFile: false,
        logLevel: 'warn',
        publicDir: false,  // We output TO public/ — avoid self-referential copy
        build: {
            outDir: PUBLIC,
            emptyOutDir: false,  // Never wipe public/ — other files live there
            write: true,
            lib: {
                entry,
                formats: ['es'],
                fileName: () => outFile,
            },
            rollupOptions: {
                external: [],
                output: {
                    entryFileNames: outFile,
                    chunkFileNames: outFile,
                    assetFileNames: '[name][extname]',
                },
            },
            // Disable code splitting so all imports are inlined into a single file
            // (required: AudioWorklet addModule() loads one self-contained module)
            chunkSizeWarningLimit: 5000,
            minify: false,
            target: 'esnext',
            sourcemap: false,
        },
        resolve: {
            extensions: ['.ts', '.js', '.mjs'],
        },
        plugins: [],
    });

    if (fs.existsSync(outPath)) {
        const size = (fs.statSync(outPath).size / 1024).toFixed(1);
        console.log(`  OK  ${outFile}  (${size} KiB)`);
    } else {
        console.error(`  FAIL Output file not found: ${outPath}`);
        process.exit(1);
    }
}

console.log('\nBuilding wasm-pcm-extractor (Rust)...');
execFileSync('cargo', ['build', '--manifest-path', 'wasm-pcm-extractor/Cargo.toml', '--target', 'wasm32-unknown-unknown', '--release'], { cwd: ROOT, stdio: 'inherit' });

console.log('Running wasm-bindgen for wasm-pcm-extractor...');
execFileSync('wasm-bindgen', [
    '--target', 'web', '--out-dir', 'public/wasm-pcm-extractor', '--out-name', 'wasm-pcm-extractor',
    'target/wasm32-unknown-unknown/release/wasm_pcm_extractor.wasm',
], { cwd: ROOT, stdio: 'inherit' });

await buildWorklet(
    resolve(ROOT, 'src/audio/PCMExtractorWorklet.ts'),
    'pcm-extractor.js'
);

await buildWorklet(
    resolve(ROOT, 'src/audio-worklets/pcm-player.ts'),
    'pcm-player.js'
);

console.log('\nDone. Worklet bundles written to /public/');
