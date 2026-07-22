#!/usr/bin/env node
// Dual-bundle Wasm build for the HiFi DSP kernel.
//
// Produces two byte-swappable Wasm modules that share ONE wasm-bindgen JS glue
// (their exports/imports are identical — only the internal DSP hot loops differ):
//   public/dsp-kernel.wasm       — scalar baseline (universal)
//   public/dsp-kernel.simd.wasm  — compiled with +simd128 (f32x4 sinc inner loop)
//
// The browser feature-detects SIMD (see the loaders in receiver.html / broadcaster.html)
// and fetches whichever module it can run, then hands the bytes to the same glue.

import { execFileSync } from 'child_process';
import fs from 'fs';
import path from 'path';
import { fileURLToPath } from 'url';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);

const ROOT = path.resolve(__dirname, '..');
const KERNEL = path.join(ROOT, 'dsp-kernel');
const PUBLIC = path.join(ROOT, 'public');
const SRC_DSP = path.join(ROOT, 'src', 'dsp');

const run = (cmd, args, env) => {
    console.log(`  $ ${cmd} ${args.join(' ')}`);
    execFileSync(cmd, args, { cwd: ROOT, stdio: 'inherit', env: { ...process.env, ...env } });
};
const cp = (from, to) => { fs.copyFileSync(from, to); console.log(`  copied ${path.relative(ROOT, from)} -> ${path.relative(ROOT, to)}`); };

const CARGO_ARGS = ['build', '--manifest-path', 'dsp-kernel/Cargo.toml', '--target', 'wasm32-unknown-unknown', '--release'];

// 1) Base (scalar) build — its wasm-bindgen output provides the shared JS glue + .d.ts.
console.log('\n[1/4] Building base (scalar) kernel...');
run('cargo', [...CARGO_ARGS, '--target-dir', 'dsp-kernel/target']);
run('wasm-bindgen', [
    '--target', 'web', '--out-dir', 'public', '--out-name', 'dsp-kernel',
    'dsp-kernel/target/wasm32-unknown-unknown/release/dsp_kernel.wasm',
]);
// wasm-bindgen emits public/dsp-kernel_bg.wasm (base). Canonical name kept for compatibility.
cp(path.join(PUBLIC, 'dsp-kernel_bg.wasm'), path.join(PUBLIC, 'dsp-kernel.wasm'));

// Build a feature-flagged variant into its own target dir, run wasm-bindgen, and
// keep only its _bg.wasm under the given public output name.
const buildVariant = (label, targetSub, rustflags, outName) => {
    console.log(`\n  building ${label} bundle (${outName})...`);
    run('cargo', [...CARGO_ARGS, '--target-dir', `dsp-kernel/target/${targetSub}`], { RUSTFLAGS: rustflags });
    const tmp = path.join('public', `.${targetSub}-tmp`);
    run('wasm-bindgen', [
        '--target', 'web', '--out-dir', tmp, '--out-name', 'dsp-kernel',
        `dsp-kernel/target/${targetSub}/wasm32-unknown-unknown/release/dsp_kernel.wasm`,
    ]);
    cp(path.join(ROOT, tmp, 'dsp-kernel_bg.wasm'), path.join(PUBLIC, outName));
    fs.rmSync(path.join(ROOT, tmp), { recursive: true, force: true });
};

// 2) SIMD (+simd128) and Relaxed SIMD (+simd128,+relaxed-simd, FMA fusion) bundles.
console.log('\n[2/4] Building SIMD variants...');
buildVariant('SIMD', 'simd', '-C target-feature=+simd128', 'dsp-kernel.simd.wasm');
buildVariant('Relaxed SIMD', 'relaxed', '-C target-feature=+simd128,+relaxed-simd', 'dsp-kernel.relaxed.wasm');

// 3) Mirror into src/dsp for the Node test harness (which imports the glue directly).
console.log('\n[3/4] Mirroring artifacts into src/dsp...');
fs.mkdirSync(SRC_DSP, { recursive: true });
cp(path.join(PUBLIC, 'dsp-kernel.wasm'), path.join(SRC_DSP, 'dsp-kernel.wasm'));
cp(path.join(PUBLIC, 'dsp-kernel.js'), path.join(SRC_DSP, 'dsp-kernel.js'));
// The wasm-bindgen glue is an ES module, but package.json sets "type": "commonjs", so a
// bare .js is treated as CJS. Emit an .mjs copy so ESM consumers (e.g. the E2EE test) can
// import the named exports directly without a bundler.
cp(path.join(PUBLIC, 'dsp-kernel.js'), path.join(PUBLIC, 'dsp-kernel.mjs'));

// 4) Report sizes.
console.log('\n[4/4] Done. Bundle sizes:');
for (const f of ['dsp-kernel.wasm', 'dsp-kernel.simd.wasm', 'dsp-kernel.relaxed.wasm']) {
    const p = path.join(PUBLIC, f);
    if (fs.existsSync(p)) console.log(`  ${f}: ${(fs.statSync(p).size / 1024).toFixed(1)} KiB`);
}
