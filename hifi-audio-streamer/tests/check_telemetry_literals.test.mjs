/**
 * Check 3 of the three checks no `cargo` command performs (plan V-1 / §28.1):
 * **no constant rendered as telemetry.**
 *
 * The defect class is CF-3 — a value a developer or a user will read as a
 * measurement, which the code never measured. Its worked example was
 * `status_handler` returning `"buffer_health": "optimal"`: a string constant, on
 * a process that owns no jitter buffer. `hifi-server` is signaling plus relay;
 * the buffer lives in the receiver. Nothing consumed the field, so nobody was
 * misled *yet* — but a health endpoint that answers "optimal" without looking is
 * the exact shape of the bug that makes every other number untrustworthy.
 *
 * The rule this enforces: **a telemetry-shaped key may not carry a literal.**
 * Its value must come from a snapshot function, a variable, or a build constant
 * — anything the compiler cannot fold into the response at compile time. Where a
 * value is genuinely unknown, the honest rendering is `null`/absent, which is
 * `health.rs`'s existing `Option<f64>` discipline and is why `null` counts as a
 * literal here only when the key is *not* telemetry-shaped… no: `null` is always
 * accepted, because "unknown" is a legal and visible value (MR-1).
 *
 * Scope, stated so the fence is not mistaken for a wider one. **In:** the JSON
 * response surface of the Rust processes — every `serde_json::json!` site under
 * `hifi-server/src/` and `hifi-core/src/`. **Out:** UI strings such as the
 * `~8 ms` badge, "Near-Bit-Perfect (44100Hz OS Mixer)" and "Zero DSP". Those are
 * CF-1, they are Phase 2's readback work (§20.1, §8.7 step 3), and asserting
 * them here in Phase 0 would only create a failure to suppress.
 *
 * Structure, per V-1's "a test of the test": a pure exported analyser, synthetic
 * negative fixtures proving the detector fires, and then a real run over the
 * tree which must find nothing.
 */

import assert from 'node:assert';
import { readFileSync, readdirSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';

const __dirname = dirname(fileURLToPath(import.meta.url));
const ROOT = join(__dirname, '..');

console.log('── Check 3: no constant rendered as telemetry ──\n');

/**
 * Words that make a key a claim about the running system rather than about its
 * identity or its configuration. Matched case-insensitively as substrings, so
 * `buffer_health`, `bufferHealth` and `target_buffer_ms` all qualify.
 */
const TELEMETRY_WORD =
    /(health|latency|jitter|loss|underrun|overrun|conceal|drop|buffer|depth|target|drift|ppm|rtt|optimal|bitrate|throughput|uptime|fps)/i;

/**
 * Telemetry-shaped keys that are legitimately constant, each with the reason.
 * A *config echo* — the value the user asked for, handed back — can live here.
 * A *measurement* never can. Empty today, and that is the point: the one entry
 * it would have had was deleted instead of excused.
 */
const ALLOWLIST = new Map([
    // 'example_target_ms': 'echoes the caller\'s own request, not a measurement',
]);

/** Values the compiler folds in: a string, a number, or a bare bool. */
const LITERAL = /^(?:"(?:[^"\\]|\\.)*"|-?\d+(?:\.\d+)?|true|false)$/;

/**
 * Walk `src` from `i`, which must sit on the opening delimiter, and return the
 * index just past its match. String literals and `//` comments are skipped so a
 * brace inside either cannot unbalance the scan — the reason this is a scanner
 * and not a regex.
 */
function matchDelimiter(src, i) {
    const OPEN = '([{';
    const CLOSE = ')]}';
    const stack = [CLOSE[OPEN.indexOf(src[i])]];
    for (let j = i + 1; j < src.length; j++) {
        const c = src[j];
        if (c === '"') {
            j++;
            while (j < src.length && src[j] !== '"') j += src[j] === '\\' ? 2 : 1;
            continue;
        }
        if (c === '/' && src[j + 1] === '/') {
            while (j < src.length && src[j] !== '\n') j++;
            continue;
        }
        if (OPEN.includes(c)) stack.push(CLOSE[OPEN.indexOf(c)]);
        else if (CLOSE.includes(c)) {
            if (c !== stack.pop()) return -1;
            if (stack.length === 0) return j + 1;
        }
    }
    return -1;
}

/** Byte offsets of every `json!( … )` body in `src`, outermost only. */
function jsonMacroSpans(src) {
    const spans = [];
    const re = /\bjson!\s*\(/g;
    let m;
    while ((m = re.exec(src)) !== null) {
        const open = m.index + m[0].length - 1;
        // A `json!` nested inside another is already covered by the enclosing
        // span, and counting it twice would report one defect as two.
        if (spans.some(([s, e]) => open > s && open < e)) continue;
        const end = matchDelimiter(src, open);
        if (end > 0) spans.push([open, end]);
    }
    return spans;
}

/**
 * Read the value that begins at `i` and stop at the `,` or closing delimiter
 * that ends it. Nested objects, arrays and calls are consumed whole, so
 * `snapshot(a, b)` is one value rather than two.
 */
function readValue(src, i, limit) {
    let j = i;
    while (j < limit) {
        const c = src[j];
        if (c === '"') {
            j++;
            while (j < limit && src[j] !== '"') j += src[j] === '\\' ? 2 : 1;
            j++;
            continue;
        }
        if (c === '/' && src[j + 1] === '/') {
            while (j < limit && src[j] !== '\n') j++;
            continue;
        }
        if ('([{'.includes(c)) {
            const end = matchDelimiter(src, j);
            if (end < 0) break;
            j = end;
            continue;
        }
        if (c === ',' || ')]}'.includes(c)) break;
        j++;
    }
    return { text: src.slice(i, j).trim(), next: j };
}

/**
 * The analyser. Pure: takes source text, returns findings. Exported so the
 * negative fixtures below can prove it fires without touching the tree.
 */
export function findTelemetryLiterals(source, path = '<memory>') {
    const findings = [];
    for (const [open, end] of jsonMacroSpans(source)) {
        const body = source.slice(open, end);
        const key = /"([A-Za-z_][A-Za-z0-9_]*)"\s*:/g;
        let m;
        while ((m = key.exec(body)) !== null) {
            const abs = open + m.index;
            const value = readValue(source, abs + m[0].length, end);
            const name = m[1];
            // A value that opens a container is walked *into* rather than over,
            // so a literal buried in a nested object is still reached. Scalars
            // are skipped past, which stops a string value from being mistaken
            // for a key.
            if (!/[{[]/.test(value.text)) key.lastIndex = value.next - open;
            if (!TELEMETRY_WORD.test(name)) continue;
            if (ALLOWLIST.has(name)) continue;
            if (!LITERAL.test(value.text)) continue;
            findings.push({
                path,
                line: source.slice(0, abs).split('\n').length,
                key: name,
                value: value.text,
            });
        }
    }
    return findings;
}

// ── A test of the test ───────────────────────────────────────────────────────
// The tree is clean, so a run over it proves nothing on its own: a detector that
// always returns `[]` would pass identically. These fixtures are in-file rather
// than committed broken sources so the other five gates stay green.

const FIRES = [
    ['the deleted defect verbatim (DEL-10)',
        'json!({ "status": "ok", "buffer_health": "optimal" })', 'buffer_health'],
    ['a fabricated number, not just a fabricated word',
        'json!({ "latency_ms": 8 })', 'latency_ms'],
    ['camelCase reaches the same rule',
        'json!({ "bufferDepth": 0 })', 'bufferDepth'],
    ['a false bool is a claim too',
        'json!({ "underrun": false })', 'underrun'],
    ['nesting is not an escape hatch',
        'json!({ "a": { "b": [ { "jitter_us": 250 } ] } })', 'jitter_us'],
];

for (const [why, src, key] of FIRES) {
    const found = findTelemetryLiterals(src);
    assert.strictEqual(found.length, 1, `detector missed ${why}: ${src}`);
    assert.strictEqual(found[0].key, key);
    console.log(`  ✔ fires on ${why}`);
}

const QUIET = [
    ['a snapshot call is the honest form',
        'json!({ "buffer_depth_us": health.snapshot().depth_us() })'],
    ['a variable is not foldable',
        'json!({ "target_buffer_us": effective_target_us })'],
    ['a build constant is identity, not measurement',
        'json!({ "version": env!("CARGO_PKG_VERSION") })'],
    ['`null` is a legal, visible "unknown" (MR-1)',
        'json!({ "loss_per_sec": null })'],
    ['an Option renders itself',
        'json!({ "loss_per_sec": snap.loss_per_sec })'],
    ['identity and liveness keys are not telemetry-shaped',
        'json!({ "status": "ok", "engine": "Rust Axum", "id": "abc" })'],
    ['a literal outside any json! body is out of scope',
        'let buffer_health = "optimal";'],
    ['a string containing a telemetry word is not a key',
        'json!({ "error": "jitter buffer unavailable" })'],
];

for (const [why, src] of QUIET) {
    const found = findTelemetryLiterals(src);
    assert.deepStrictEqual(found, [], `false positive — ${why}: ${src}`);
    console.log(`  ✔ silent on ${why}`);
}

// ── The real run ─────────────────────────────────────────────────────────────

const SCOPE = ['hifi-server/src', 'hifi-core/src'];

const sources = [];
for (const dir of SCOPE) {
    const abs = join(ROOT, dir);
    for (const name of readdirSync(abs)) {
        if (name.endsWith('.rs')) sources.push([`${dir}/${name}`, join(abs, name)]);
    }
}

assert.ok(sources.length >= 15,
    `scope collapsed to ${sources.length} files — a moved module would silently ` +
    'shrink this check to nothing, so the floor is asserted rather than trusted');

let macroSites = 0;
const violations = [];
for (const [rel, abs] of sources) {
    const src = readFileSync(abs, 'utf8');
    macroSites += jsonMacroSpans(src).length;
    violations.push(...findTelemetryLiterals(src, rel));
}

assert.ok(macroSites >= 50,
    `only ${macroSites} json! sites found — the scanner is not seeing the ` +
    'response surface it is supposed to fence');

if (violations.length > 0) {
    for (const v of violations) {
        console.error(`  ✘ ${v.path}:${v.line}  "${v.key}": ${v.value}`);
    }
    assert.fail(
        `${violations.length} telemetry-shaped key(s) carry a literal. A value a ` +
        'reader will take as a measurement must come from a snapshot function, a ' +
        'variable, or `null` for unknown — never from the source text. If the key ' +
        'genuinely echoes configuration rather than reporting state, add it to ' +
        'ALLOWLIST with the reason.');
}

console.log(`\n  ✔ ${sources.length} Rust sources, ${macroSites} json! sites, 0 constants rendered as telemetry`);
console.log('\n✅ Check 3 passed');
