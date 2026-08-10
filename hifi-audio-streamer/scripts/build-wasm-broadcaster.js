import { execFileSync } from 'child_process';
import path from 'path';
import { fileURLToPath } from 'url';
import fs from 'fs';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const ROOT = path.resolve(__dirname, '..');
const WASM_DIR = path.join(ROOT, 'wasm-broadcaster');
const PUBLIC = path.join(ROOT, 'public');

const run = (cmd, args) => {
    console.log(`  $ ${cmd} ${args.join(' ')}`);
    execFileSync(cmd, args, { cwd: ROOT, stdio: 'inherit' });
};

console.log('Building wasm-broadcaster...');
run('cargo', ['build', '--manifest-path', 'wasm-broadcaster/Cargo.toml', '--target', 'wasm32-unknown-unknown', '--release']);

console.log('Running wasm-bindgen...');
run('wasm-bindgen', [
    '--target', 'web', '--out-dir', 'public/wasm-broadcaster', '--out-name', 'wasm-broadcaster',
    'target/wasm32-unknown-unknown/release/wasm_broadcaster.wasm',
]);

console.log('Done!');
