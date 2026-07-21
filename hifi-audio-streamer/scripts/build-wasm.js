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

const { execFileSync } = require('child_process');
const fs = require('fs');
const path = require('path');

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

// 2) SIMD build — separate target dir so it doesn't clobber the base artifacts.
console.log('\n[2/4] Building SIMD (+simd128) kernel...');
run('cargo', [...CARGO_ARGS, '--target-dir', 'dsp-kernel/target/simd'],
    { RUSTFLAGS: '-C target-feature=+simd128' });
// Run wasm-bindgen on the SIMD wasm into a temp name, then keep only its _bg.wasm.
run('wasm-bindgen', [
    '--target', 'web', '--out-dir', path.join('public', '.simd-tmp'), '--out-name', 'dsp-kernel',
    'dsp-kernel/target/simd/wasm32-unknown-unknown/release/dsp_kernel.wasm',
]);
cp(path.join(PUBLIC, '.simd-tmp', 'dsp-kernel_bg.wasm'), path.join(PUBLIC, 'dsp-kernel.simd.wasm'));
fs.rmSync(path.join(PUBLIC, '.simd-tmp'), { recursive: true, force: true });

// 3) Mirror into src/dsp for the Node test harness (which imports the glue directly).
console.log('\n[3/4] Mirroring artifacts into src/dsp...');
fs.mkdirSync(SRC_DSP, { recursive: true });
cp(path.join(PUBLIC, 'dsp-kernel.wasm'), path.join(SRC_DSP, 'dsp-kernel.wasm'));
cp(path.join(PUBLIC, 'dsp-kernel.js'), path.join(SRC_DSP, 'dsp-kernel.js'));

// 4) Report sizes.
console.log('\n[4/4] Done. Bundle sizes:');
for (const f of ['dsp-kernel.wasm', 'dsp-kernel.simd.wasm']) {
    const p = path.join(PUBLIC, f);
    if (fs.existsSync(p)) console.log(`  ${f}: ${(fs.statSync(p).size / 1024).toFixed(1)} KiB`);
}
