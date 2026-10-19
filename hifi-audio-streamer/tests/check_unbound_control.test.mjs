/**
 * V-1 check 2 of three: **no unbound control**.
 *
 * The rule, stated once: *a control that reaches no consumer is deleted or wired.*
 * That is CF-5. Its sibling CF-6 — *a UI state whose trigger no code path emits* — is
 * the same defect seen from the consumer end, so both are enforced here.
 *
 * The worked example is `'multi-room'` (ND-5). `signaling.rs` broadcasts the constant
 * `"auto"`; the receiver had a `profile === 'multi-room'` branch that printed
 * "MULTI-ROOM SYNC LOCKED"; and because `'multi-room'` was absent from the worklet's
 * `rates` table it would silently have taken the `|| 2400` (50 ms) fallback *while
 * printing that claim*. No code path could emit it. Today it is deleted. After this
 * file it is a red build.
 *
 * Four sub-assertions, each fencing a defect that was live in this tree:
 *
 *   (a) **profile-branch** — a consumer branching on a profile identifier that is
 *       neither producer-emittable nor a key in the consumer's own `rates` table.
 *       The two-part test is the rule, not an exception: `'audiophile'` and
 *       `'low_latency'` are branched but unemittable, and they are *tolerated* because
 *       they are rates keys, so the depth still resolves through the table. Deleting
 *       those disjuncts is Phase 2/3 work (it needs a worklet rebuild and a rewrite of
 *       `tests/mastering_profile.test.js`), and it is deliberately not this file's job.
 *       `'multi-room'` was in neither set, which is why it was a false claim rather
 *       than merely a dead branch.
 *
 *   (b) **set-profile-depth** — a `set-profile` post that carries no `targetMs` and
 *       whose `profile` is not a literal rates key. Depth is authoritative; the name
 *       selects tracking behaviour only. `targetMs` is rate-independent, the `rates`
 *       table is not, so routing through `targetMs` is strictly better at any sample
 *       rate other than 48 kHz.
 *
 *   (c) **storage-read-no-writer** — a `localStorage` key read with no writer anywhere
 *       in scope. Aggregated across files on purpose: `hifi-theme` is written on one
 *       page and read on three.
 *
 *   (d) **processor-option-no-reader** — an `AudioWorkletNode` `processorOptions` key
 *       with no `opts.<key>` reader anywhere in scope. Port-message payloads are
 *       deliberately *not* fenced: those keys cross two thread boundaries in both
 *       directions and a key-name check there would be noise. Stated rather than
 *       silently omitted.
 *
 * **Comments are stripped before anything is scanned**, and that is not a nicety. Two
 * places in this tree name a deleted defect inside a comment explaining its deletion —
 * `main-broadcaster.ts`'s CF-5 note contains the word `processorOptions`, and
 * `main-receiver.ts`'s DEL-9 note contains `localStorage.getItem('audio_buffer_mode')`
 * verbatim. Without the strip pass, this check's first act would be to report the
 * repairs as the defects. `QUIET` fixture 9 is the regression test for exactly that.
 */

import assert from 'assert';
import { readFileSync, readdirSync, statSync } from 'fs';
import { fileURLToPath } from 'url';
import { dirname, extname, join, relative, resolve } from 'path';

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');

console.log('\n── Running V-1 Check 2: No Unbound Control (CF-5 / CF-6) ──\n');

/**
 * Index just past the string literal opening at `i`. Shared by the comment stripper and
 * the balanced-span scan so that one rule governs both.
 */
function endOfString(src, i) {
    const q = src[i];
    let j = i + 1;
    while (j < src.length) {
        if (src[j] === '\\') { j += 2; continue; }
        if (src[j] === q) return j + 1;
        if (src[j] === '\n' && q !== '`') return j;
        j++;
    }
    return j;
}

/** 1-based line lookup over `src`, built once per file. */
function lineIndex(src) {
    const starts = [0];
    for (let i = 0; i < src.length; i++) if (src[i] === '\n') starts.push(i + 1);
    return (index) => {
        let lo = 0, hi = starts.length - 1;
        while (lo < hi) {
            const mid = (lo + hi + 1) >> 1;
            if (starts[mid] <= index) lo = mid; else hi = mid - 1;
        }
        return lo + 1;
    };
}
/**
 * Length-preserving comment stripper: comment bytes become spaces, `\n` stays, so every
 * index and line number maps 1:1 onto the original. States: normal / line / block /
 * HTML `<!-- -->` / string (`'` `"` backtick). `/` starts a comment only when followed
 * by `/` or `*`, so regex literals and division survive; a non-backtick string bails at a
 * newline, confining an unterminated quote to one line. Known limits, stated rather than
 * hidden: `${}` interpolation inside a template literal is not re-parsed, and an
 * apostrophe in HTML prose can hide one line — both false *negatives*, not false
 * positives, and the anti-collapse floors guard against wholesale silent collapse.
 */
function stripComments(src) {
    const out = src.split('');
    let i = 0;
    while (i < src.length) {
        const c = src[i];
        if (c === '/' && src[i + 1] === '/') {
            while (i < src.length && src[i] !== '\n') { out[i] = ' '; i++; }
            continue;
        }
        if (c === '/' && src[i + 1] === '*') {
            out[i] = ' '; out[i + 1] = ' '; i += 2;
            while (i < src.length && !(src[i] === '*' && src[i + 1] === '/')) {
                if (src[i] !== '\n') out[i] = ' ';
                i++;
            }
            if (i < src.length) { out[i] = ' '; out[i + 1] = ' '; i += 2; }
            continue;
        }
        if (c === '<' && src.slice(i, i + 4) === '<!--') {
            out[i] = ' '; out[i + 1] = ' '; out[i + 2] = ' '; out[i + 3] = ' '; i += 4;
            while (i < src.length && src.slice(i, i + 3) !== '-->') {
                if (src[i] !== '\n') out[i] = ' ';
                i++;
            }
            if (i < src.length) { out[i] = ' '; out[i + 1] = ' '; out[i + 2] = ' '; i += 3; }
            continue;
        }
        if (c === '\'' || c === '"' || c === '`') { i = endOfString(src, i); continue; }
        i++;
    }
    return out.join('');
}
/**
 * Given the offset of an opener, return the index just past its match. Two openers only,
 * and anything else throws rather than silently returning a garbage span: rule (b) hands
 * it a `(` (so a `normalizeWorkletMessage({…})` wrapper is measured whole rather than up
 * to its first `)`), rule (d) hands it a `{` (the tree's one `processorOptions` literal is
 * *nested* inside the AudioWorkletNode options object, so a paren scan would run to EOF and
 * harvest every `key:` in the rest of the file). Operates on already-stripped source.
 */
const SPAN_PAIRS = { '(': ')', '{': '}' };
function balancedSpan(src, open) {
    const o = src[open];
    const c = SPAN_PAIRS[o];
    if (!c) throw new Error(`balancedSpan: not an opener at ${open}: ${JSON.stringify(o)}`);
    let depth = 0;
    for (let i = open; i < src.length; i++) {
        const ch = src[i];
        if (ch === '\'' || ch === '"' || ch === '`') { i = endOfString(src, i) - 1; continue; }
        if (ch === o) depth++;
        else if (ch === c && --depth === 0) return i + 1;
    }
    return src.length;
}
/** Split an object-literal body on its *depth-0* commas, skipping strings. */
function topLevelSegments(body) {
    const segs = [];
    let depth = 0, start = 0;
    for (let i = 0; i < body.length; i++) {
        const c = body[i];
        if (c === '\'' || c === '"' || c === '`') { i = endOfString(body, i) - 1; continue; }
        if (c === '(' || c === '[' || c === '{') depth++;
        else if (c === ')' || c === ']' || c === '}') depth--;
        else if (c === ',' && depth === 0) { segs.push(body.slice(start, i)); start = i + 1; }
    }
    segs.push(body.slice(start));
    return segs;
}
/**
 * Key names declared by an object-literal body. Depth-aware by necessity, not by taste:
 * the tree's one `processorOptions` literal computes `batchSize` from a nested ternary
 * chain, and a bare `/ident\s*:/` sweep would harvest that chain's branches as phantom
 * keys. Shorthand (`ssrc`) counts as a declared key — `main-broadcaster.ts` passes it
 * shorthand and the worklet reads `opts.ssrc`, so counting it keeps today green while
 * making a future *unread* shorthand key a red build, which is precisely CF-5's rule.
 * Spreads and computed keys are skipped: unnameable here, so a false negative by design.
 */
function objectKeys(body) {
    const keys = [];
    for (const seg of topLevelSegments(body)) {
        if (/^\s*\.\.\./.test(seg)) continue;
        const kv = /^\s*(?:(['"])([A-Za-z_$][\w$]*)\1|([A-Za-z_$][\w$]*))\s*:/.exec(seg);
        if (kv) { keys.push(kv[2] ?? kv[3]); continue; }
        const shorthand = /^\s*([A-Za-z_$][\w$]*)\s*$/.exec(seg);
        if (shorthand) keys.push(shorthand[1]);
    }
    return keys;
}

/**
 * Scan one stripped source file into facts. Pure: no filesystem, no globals, so every
 * fixture and the real run go through the identical code path.
 */
function scanSource(source, path) {
    const src = stripComments(source);
    const lineAt = lineIndex(src);
    const facts = { path, profileComparisons: [], setProfilePosts: [], storageReads: [], storageWrites: [], optionLiterals: [], optionReads: [] };

    // (a) profile-branch. The guard rejects `data.profile` and any `foo_profile`-style
    // identifier, so the alias-absorbing override handler is never the subject.
    const profileToken = '(?<![.\\w])(?:this\\.)?profile';
    const cmpRe = new RegExp(`${profileToken}\\s*(?:===|!==|==|!=)\\s*(['"])([^'"]*)\\1`, 'g');
    const revRe = new RegExp(`(['"])([^'"]*)\\1\\s*(?:===|!==|==|!=)\\s*${profileToken}`, 'g');
    let m;
    while ((m = cmpRe.exec(src))) facts.profileComparisons.push({ value: m[2], line: lineAt(m.index) });
    while ((m = revRe.exec(src))) facts.profileComparisons.push({ value: m[2], line: lineAt(m.index) });

    // (b) set-profile-depth. Capture the whole postMessage(...) argument span, then test
    // what it carries. A literal profile that is also a rates key is fine without
    // targetMs (that key reaches a real consumer); an alias key without targetMs is not.
    const postRe = /\bpostMessage\s*\(/g;
    while ((m = postRe.exec(src))) {
        const end = balancedSpan(src, postRe.lastIndex - 1);
        const span = src.slice(postRe.lastIndex, end - 1);
        if (!/set-profile/.test(span)) continue;
        const hasTargetMs = /targetMs\s*:/.test(span);
        const litRe = /\bprofile\s*:\s*(['"])([^'"]*)\1/;
        const lit = litRe.exec(span);
        facts.setProfilePosts.push({
            line: lineAt(m.index),
            hasTargetMs,
            literalProfile: lit ? lit[2] : null,
        });
    }

    // (c) storage-read-no-writer. Reads are key+line, writes are key+line — the writable
    // backside is aggregated across files by findUnboundControls.
    const readRe = /\b(?:localStorage|sessionStorage)\s*\.\s*getItem\s*\(\s*(['"])([^'"]*)\1/g;
    while ((m = readRe.exec(src))) {
        facts.storageReads.push({ key: m[2], line: lineAt(m.index) });
    }
    const writeRe = /\b(?:localStorage|sessionStorage)\s*\.\s*setItem\s*\(\s*(['"])([^'"]*)\1/g;
    while ((m = writeRe.exec(src))) {
        facts.storageWrites.push({ key: m[2], line: lineAt(m.index) });
    }

    // (d) processor-option-no-reader. Readers: dotted, optional-chained, or destructured
    // — a future destructure must not turn into a false positive, i.e. a broken build.
    // Fenced with a lookbehind so a *member access* is not mistaken for an option
    // literal. `PCMExtractorWorklet.ts:15` reads
    // `(options && options.processorOptions) ? options.processorOptions : {}` — whose
    // ternary colon plus `{}` satisfies the naive pattern. It harvests no keys, so it
    // cannot produce a false finding today, but `x ? o.processorOptions : { foo: 1 }`
    // would demand an `opts.foo` reader that was never promised. QUIET fixture 10
    // pins this. Only a bare `processorOptions:` key introduces a literal.
    const writerRe = /(?<![.\w])processorOptions\s*:\s*\{/g;

    while ((m = writerRe.exec(src))) {
        const brace = src.indexOf('{', m.index);
        const end = balancedSpan(src, brace);
        facts.optionLiterals.push({ line: lineAt(m.index), keys: objectKeys(src.slice(brace + 1, end - 1)) });
    }
    const readerRe = /\b(?:opts|options|processorOptions)\s*\??\s*\.\s*([A-Za-z_$][\w$]*)/g;
    while ((m = readerRe.exec(src))) facts.optionReads.push({ key: m[1], line: lineAt(m.index) });
    const destructureRe = /\{([^}]*)\}\s*=\s*(?:opts|options\.processorOptions|processorOptions)\b/g;
    while ((m = destructureRe.exec(src))) {
        const keyRe = /(?:^|,)\s*(?:\.\.\.)?([A-Za-z_$][\w$]*)/g;
        let k;
        while ((k = keyRe.exec(m[1]))) facts.optionReads.push({ key: k[1], line: lineAt(m.index) });
    }
    return facts;
}
/**
 * Cross-file aggregation and verdicts. `vocab` is parsed from the tree (see
 * `parseVocabulary`): `emittable` = identifiers some producer actually emits;
 * `ratesKeys` = keys of the worklet's own `rates` table. Sub-assertion (a)'s rule is
 * exactly: a consumer-branched identifier must be emittable OR a rates key.
 */
function findUnboundControls(facts, vocab) {
    const findings = [];
    const written = new Set();
    for (const f of facts) for (const w of f.storageWrites) written.add(w.key);

    for (const f of facts) {
        for (const c of f.profileComparisons) {
            if (!vocab.emittable.has(c.value) && !vocab.ratesKeys.has(c.value)) {
                findings.push({ rule: 'profile-branch', path: f.path, line: c.line,
                    detail: `consumer branches on profile '${c.value}', which no producer emits and the rates table has never had` });
            }
        }
        for (const p of f.setProfilePosts) {
            if (!p.hasTargetMs && !(p.literalProfile && vocab.ratesKeys.has(p.literalProfile))) {
                findings.push({ rule: 'set-profile-depth', path: f.path, line: p.line,
                    detail: `set-profile post${p.literalProfile ? ` with literal '${p.literalProfile}'` : ''} carries no targetMs` });
            }
        }
    }
    for (const f of facts) {
        for (const r of f.storageReads) {
            if (!written.has(r.key)) {
                findings.push({ rule: 'storage-read-no-writer', path: f.path, line: r.line,
                    detail: `reads '${r.key}', no setItem anywhere in scope` });
            }
        }
        for (const o of f.optionLiterals) {
            const readKeys = new Set(facts.flatMap(x => x.optionReads.map(r => r.key)));
            for (const k of o.keys) {
                if (!readKeys.has(k)) {
                    findings.push({ rule: 'processor-option-no-reader', path: f.path, line: o.line,
                        detail: `processorOptions key '${k}' has no opts. reader anywhere in scope` });
                }
            }
        }
    }
    return findings;
}

/**
 * Vocabulary parsed from the tree, never hardcoded: a fourth preset is followed
 * automatically instead of silently missing.
 */
function parseVocabulary(files) {
    const emittable = new Set();
    const ratesKeys = new Set();
    for (const c of files) {
        const src = stripComments(c.source);
        if (c.path.endsWith('presets.ts')) {
            // The interface's union type ('studio' | 'auto' | 'robust') and each PRESETS
            // literal all agree; extracting every quoted value after workletProfile:
            // covers both, so a fourth preset is followed from either place.
            for (const m of src.matchAll(/\bworkletProfile\s*:\s*([^;,\n]+)/g)) {
                for (const v of m[1].matchAll(/'([^']+)'/g)) emittable.add(v[1]);
            }
        }
        if (c.path.endsWith('signaling.rs')) {
            for (const m of src.matchAll(/let\s+profile\s*=\s*"([^"]+)"/g)) emittable.add(m[1]);
        }
        if (c.path.endsWith('pcm-player.ts')) {
            const rates = /const\s+rates\s*=\s*\{([^}]*)\}/.exec(src);
            if (rates) for (const m of rates[1].matchAll(/'([^']+)'\s*:/g)) ratesKeys.add(m[1]);
        }
    }
    return { emittable, ratesKeys };
}
/**
 * Collect `{source, path}` under `dir` for the given extensions. `dir !== ROOT/src`
 * handles the synthetic fixtures (which never touch the real tree) and the `PolicyId`
 * hifi-core probe, which walks its own subtree.
 */
function collectSources(dir, exts, skipDirs) {
    const out = [];
    const walk = (d) => {
        for (const name of readdirSync(d)) {
            const full = join(d, name);
            if (statSync(full).isDirectory()) {
                if (!skipDirs.has(name)) walk(full);
            } else if (exts.includes(extname(name).slice(1)) && !name.endsWith('.d.ts')) {
                out.push({ source: readFileSync(full, 'utf8'), path: relative(ROOT, full) });
            }
        }
    };
    walk(dir);
    return out;
}

/**
 * In-scope sources. The excluded directories are `dsp/` (generated wasm-bindgen glue),
 * `dev-dist/` (Vite PWA output), `wasm-broadcaster/` (the generated WASM bundle
 * directory), and `tests/` (in-tree stress fixtures). `public/` is build output
 * duplicating every finding and is outside `src/` anyway, so it never enters the walk.
 * `collectSources` is parameterised over `dir` so the same walker also serves the
 * `PolicyId` hifi-core probe below, which walks `hifi-core/src` for `.rs` with nothing
 * skipped.
 */
const SRC = collectSources(join(ROOT, 'src'), ['ts', 'js', 'html'], new Set(['dsp', 'dev-dist', 'wasm-broadcaster', 'tests']));
const POLICY_SRC = collectSources(join(ROOT, 'hifi-core', 'src'), ['rs'], new Set());

/** Run the real tree through the analyser. The tree is the promise check 2 exists to
 * keep, so this run is allowed to be green — but the floors at the bottom make a
 * silently-collapsed scan (e.g. a walker that yields nothing) fail loudly. */
const realFacts = SRC.map(f => scanSource(f.source, f.path))
    .concat(scanSource(readFileSync(join(ROOT, 'hifi-server', 'src', 'signaling.rs'), 'utf8'), 'hifi-server/src/signaling.rs'));
const realVocab = parseVocabulary(SRC.concat({ source: readFileSync(join(ROOT, 'hifi-server', 'src', 'signaling.rs'), 'utf8'), path: 'hifi-server/src/signaling.rs' }));
const realFindings = findUnboundControls(realFacts, realVocab);
assert.strictEqual(realFindings.length, 0,
    `real tree must be green — first finding: ${JSON.stringify(realFindings[0] ?? null)}`);

console.log(`unbound-control: ${realFacts.length} files scanned, 0 findings; emittable=${[...realVocab.emittable].join(',')}; ratesKeys=${[...realVocab.ratesKeys].join(',')}`);

// ---------------------------------------------------------------------------
// A test of the test (plan App. D.2): synthetic negative fixtures. Each `FIRES`
// is a deliberately-introduced regression that must produce exactly the one
// finding named on the same line the plan describes; each `QUIET` is a real-tree
// pattern that must stay silent. These are the only reason a green tree proves
// the detector is not a constant.
//
// Fixture 9 (QUIET) carries in-tree comment text verbatim: `main-receiver.ts`
// has a comment line reading `localStorage.getItem('audio_buffer_mode')` and
// `main-broadcaster.ts` has one containing `processorOptions: { profile: ... }`.
// Both are notes explaining a *deleted* defect, so without the comment-strip
// pass check 2's first act would be to report the repairs as the defects.

function lit(src, lineNo) {
    return { source: src, path: 'fx/fire.mjs', line: lineNo };
}
function quiet(src, path) {
    return { source: src, path };
}
/**
 * The fixtures' vocabulary is **hardcoded**, not taken from `realVocab`. A fixture
 * whose verdict depended on the tree could silently turn from FIRES into QUIET the
 * day someone adds a profile name, which would delete the proof without failing
 * anything. These are the two vocabularies as of Phase 0: the producers emit exactly
 * `{studio, auto, robust}` (`presets.ts`'s `workletProfile` union plus
 * `signaling.rs`'s hardcoded `"auto"`), and the consumer's own `rates` table in
 * `pcm-player.ts` has six keys. `'multi-room'` and `'esports'` are in neither set,
 * which is precisely why they are the FIRES.
 */
const fixtVocab = {
    emittable: new Set(['studio', 'auto', 'robust']),
    ratesKeys: new Set(['audiophile', 'studio', 'low_latency', 'standard', 'robust', 'auto']),
};

const fire1src = `const label = 'multi-room';
if (this.profile === 'multi-room') { /* dead */ }`;
// Line 1 names the same string but is not a comparison, so exactly one finding must
// land on line 2 — which is what proves the scanner reports the line of the
// comparison rather than the first line of the file.

const fire2src = `this.profile = 'multi-room';
if ('multi-room' === this.profile) { /* dead */ }`;
// Line 1 is an assignment (`=`, not `===`), so again the sole finding is on line 2 —
// here reached through the *reversed* comparison, literal-first.

const fire3src = `const ms = localStorage.getItem('audio_buffer_mode');`;

const fire4src = `node.port.postMessage({ command: 'set-profile', profile: 'esports' });`;

const fire5src = `new AudioWorkletNode(ctx, 'pcm-extractor', { processorOptions: { profile: sampleRateMode } });`;

const fire1 = [lit(fire1src, 2)];
const fire2 = [lit(fire2src, 2)];
const fire3 = [lit(fire3src, 1)];
const fire4 = [lit(fire4src, 1)];
const fire5 = [lit(fire5src, 1)];

// QUIET fixtures — 1: a comparison against an emittable profile, plus a depth-carrying post.
const quiet1src = `if (this.profile === 'studio') { /* emittable */ }
postMessage({ command: 'set-profile', profile: workletProfileForMs(30), targetMs: 30 });`;

// 2: a rates-table key, which sub-assertion (a) deliberately tolerates — the consumer
// may branch on any key of its own table even when no producer emits that name.
const quiet2src = `if (this.profile === 'audiophile') { /* tracking branch */ }`;

// 3: `data.profile` is a field read off an inbound message, not the consumer's own
// profile state. The `(?<![.\w])` fence in front of the `profile` token rejects it,
// so this stays silent even though the compared literal is the unreachable one.
const quiet3src = `if (data.profile === 'multi-room') { /* inbound field, not consumer state */ }`;

// 4: a user-facing string the setter surface arms but the profile control does not scope.
const quiet4src = `sampleRateMode = 'esports';
if (sampleRateMode === 'esports') { }`;

// 5: a storage read with a writer (write in a second synthetic file proves cross-file aggregation).
const quiet5a = { source: `const ms = localStorage.getItem('hifi_rx_buffer_ms');`, path: 'fx/q5a.mjs' };
const quiet5b = { source: `localStorage.setItem('hifi_rx_buffer_ms', '30');`, path: 'fx/q5b.mjs' };

// 6: a non-literal profile with a targetMs; the profile *value* is a call, not a string literal.
const quiet6src = `postMessage({ command: 'set-profile', profile: workletProfileForMs(ms), targetMs: ms });`;

// 7: a literal profiles-key with no targetMs (key exists in the worklet's rates table).
const quiet7src = `postMessage({ command: 'set-profile', profile: 'low_latency' });`;

// 8: an option literal whose every key has a reader, with the reader in another file.
const quiet8a = { source: `new AudioWorkletNode(ctx, 'pcm-extractor', { processorOptions: { mode: fmt, sampleRate: sr, ssrc } });`, path: 'fx/q8a.mjs' };
const quiet8b = { source: `const mode = opts.mode; const sr = opts.sampleRate; const s = opts.ssrc;`, path: 'fx/q8b.mjs' };

// 9: the in-tree comment situation — comment text about a storage read and an option
// literal must stay silent, even though the *comment* names the same keys as a real finding.
const quiet9a = { source: `// this read \`localStorage.getItem('audio_buffer_mode')\`, a key nothing writes
const restoredMs = Number(localStorage.getItem('hifi_rx_buffer_ms'));
localStorage.setItem('hifi_rx_buffer_ms', '30');`, path: 'fx/q9a.mjs' };
const quiet9b = { source: `// CF-5: \`processorOptions: { profile: sampleRateMode }\` used to ride this message
node.port.postMessage({ command: 'set-profile', profile: workletProfileForMs(30), targetMs: 30 });`, path: 'fx/q9b.mjs' };

// 10: a member access, not a literal. This is `PCMExtractorWorklet.ts:15` verbatim —
// the ternary's `: {}` satisfies an unfenced `processorOptions\s*:\s*\{`, and its
// alternative is given a key here so that a regression would actually fire rather than
// harvest an empty object and pass by luck. `unread` has no reader anywhere.
const quiet10src = `const opts = (options && options.processorOptions) ? options.processorOptions : { unread: 1 };`;

const fixtureFires = [
    { name: "profile-branch (CF-5/'multi-room')", files: fire1, expect: { rule: 'profile-branch', line: 2 } },
    { name: 'reversed comparison', files: fire2, expect: { rule: 'profile-branch', line: 2 } },
    { name: 'storage read, no writer', files: fire3, expect: { rule: 'storage-read-no-writer', line: 1 } },
    { name: 'set-profile without targetMs, literal esports', files: fire4, expect: { rule: 'set-profile-depth', line: 1 } },
    { name: 'processorOption without reader', files: fire5, expect: { rule: 'processor-option-no-reader', line: 1 } },
];
for (const f of fixtureFires) {
    const findings = findUnboundControls(f.files.map(x => scanSource(x.source, x.path)), fixtVocab);
    assert.strictEqual(findings.length, 1, `${f.name}: expected exactly one finding, got ${findings.length} — ${JSON.stringify(findings)}`);
    assert.strictEqual(findings[0].rule, f.expect.rule, `${f.name}: rule ${findings[0].rule} !== ${f.expect.rule}`);
    assert.strictEqual(findings[0].line, f.expect.line, `${f.name}: line`);
    console.log(`  neg ${f.name}: fires ${findings[0].rule} at ${f.files[0].path}:${findings[0].line}`);
}

for (const { name, files } of [
    { name: 'emittable branch (studio)', files: [quiet(quiet1src, 'fx/q1.mjs')] },
    { name: 'rates-key branch (audiophile)', files: [quiet(quiet2src, 'fx/q2.mjs')] },
    { name: 'data.profile (non-scoped receiver field)', files: [quiet(quiet3src, 'fx/q3.mjs')] },
    { name: 'sampleRateMode user-facing string', files: [quiet(quiet4src, 'fx/q4.mjs')] },
    { name: 'storage read + writer, cross-file', files: [quiet5a, quiet5b] },
    { name: 'non-literal profile with targetMs', files: [quiet(quiet6src, 'fx/q6.mjs')] },
    { name: 'literal rates-key profile, no targetMs', files: [quiet(quiet7src, 'fx/q7.mjs')] },
    { name: 'option literal with reader, cross-file', files: [quiet8a, quiet8b] },
    { name: 'in-tree comment text (fixture 9: QUIET)', files: [quiet9a, quiet9b] },
    { name: 'processorOptions member access, not a literal', files: [quiet(quiet10src, 'fx/q10.mjs')] },
]) {
    const findings = findUnboundControls(files.map(x => scanSource(x.source, x.path)), fixtVocab);
    assert.deepStrictEqual(findings, [], `${name}: expected no findings, got ${JSON.stringify(findings)}`);
}
console.log('  neg all 10 QUIET fixtures stay silent');

// ---------------------------------------------------------------------------
// CF-6's other half: "every `PolicyId` variant is reachable from some code path."
// `PolicyId` is the plan's §8.7 shared profile enum — one generated source of truth
// replacing the five disagreeing namespaces, of which `pcm-player.ts`'s `rates` table
// is one. It does not exist yet: nothing in `hifi-core/src` mentions the identifier,
// which the probe below asserts directly rather than taking on trust. Phase 3 lands
// the type and prunes the dead disjuncts in `pcm-player.ts`; at that point this
// assert is replaced by the reachability rule it is standing in for. Failing loudly
// on the *arrival* of `PolicyId` is what stops that half from being silently dropped.
const policyIdHits = POLICY_SRC.filter(c => /PolicyId/.test(c.source)).map(c => c.path);
assert.deepStrictEqual(policyIdHits, [],
    'hifi-core gained a `PolicyId` type. Now replace this detect-absence assert with the Phase 3 ' +
    'reachability rule: every variant must be emitted by some Rust code path.');

// ---------------------------------------------------------------------------
// Anti-collapse floors. Deliberately below the current tree's numbers (so a normal
// day stays green) but far above zero (so a walker that silently returns nothing —
// or a source set that gets sundered — fails the gate loudly). Check 3 set its
// floors at 55–83 % of measured; these sit in the same band. Each tuple is
// [measured at Phase 0, floor].
const measured = {
    files: realFacts.length,
    profileFiles: realFacts.filter(f => f.profileComparisons.length > 0).length,
    posts: realFacts.flatMap(f => f.setProfilePosts).length,
    storageKeys: new Set(realFacts.flatMap(f => f.storageWrites.map(w => w.key))).size,
    optionLiterals: realFacts.flatMap(f => f.optionLiterals).length,
    emittable: realVocab.emittable.size,
    ratesKeys: realVocab.ratesKeys.size,
};
const floorRe = {
    files: [21, 14],             // ≥ 14 scanned files (20 under src/ + signaling.rs)
    profileFiles: [1, 1],        // ≥ 1 file comparing a profile identifier (all five
                                 //   live comparisons are in `pcm-player.ts`)
    posts: [3, 2],               // ≥ 2 set-profile posts
    storageKeys: [14, 8],        // ≥ 8 distinct storage keys written
    optionLiterals: [1, 1],      // ≥ 1 processorOptions literal (exactly one exists:
                                 //   `main-broadcaster.ts:967`)
    emittable: [3, 3],           // exactly the producer vocabulary {studio,auto,robust}.
                                 //   Strict on purpose: all three are *also* rates keys,
                                 //   so a collapsed `parseVocabulary` would leave the
                                 //   real run green and this floor is the only guard.
    ratesKeys: [6, 4],           // ≥ 4 worklet rates-table keys
};
for (const [name, [, floor]] of Object.entries(floorRe)) {
    assert.ok(measured[name] >= floor,
        `anti-collapse: ${name} measured ${measured[name]} < floor ${floor} — the scanner has collapsed, ` +
        `not the tree. Verify the walker before lowering this floor.`);
}

console.log(`unbound-control: real tree green over ${measured.files} files; ` +
    `${measured.emittable} emittable, ${measured.ratesKeys} rates keys; ` +
    `${measured.profileFiles} files branch on profile, ${measured.posts} set-profile posts, ` +
    `${measured.storageKeys} written storage keys, ${measured.optionLiterals} processorOptions literals; ` +
    `all floors honoured; PolicyId absent (Phase 3 flips this to the reachability rule).`);
