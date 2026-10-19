/**
 * The receiver's buffering presets — one table, one place.
 *
 * C1/U1. Before this file there were **five** disagreeing preset→millisecond
 * mappings, three of them in `main-receiver.ts` and two in `receiver.html`, and they
 * did not agree with each other before they were ever compared to reality:
 *
 * | Where | `native` | `esports` | `bluetooth` |
 * |---|---|---|---|
 * | `applySyncPreset` | 3 ms | 4 ms | 200 ms |
 * | broadcaster-override handler | 3 ms | 4 ms | 200 ms |
 * | sidebar card labels | "40ms" | "15ms" | "200ms" |
 * | header pill tooltips | "5ms" | "3.5ms" | "200ms" |
 * | `handleLosslessToggle` | — | 1.5 ms | — |
 *
 * Against a receive chain measured at **~140 ms** (`LATENCY_BASELINE.md`), and an
 * architecture that could not go below ~55 ms even perfectly tuned before B1 removed
 * the second buffer. Every one of those figures was false by one to two orders of
 * magnitude, and the app *volunteered* the worst of them in an unprompted toast.
 *
 * So: no preset carries a millisecond figure in its label. A preset names the trade it
 * makes — responsiveness against tolerance for a bad link — because that is the part
 * that is true regardless of what the pipeline's floor turns out to be. The measured
 * depth belongs in the live readout (C3/U2), next to the other numbers the receiver
 * actually knows, not baked into a button caption.
 *
 * `targetMs` survives because it is not a claim: it is the request sent to the worklet,
 * which honours it as `TARGET_HEADROOM`. It is deliberately not rendered anywhere.
 */

/** The three stops. Ordered least to most buffering — this is the slider's order too. */
export type PresetId = 'responsive' | 'balanced' | 'stable';

export interface Preset {
    id: PresetId;
    /** Button caption. No units, no numbers. */
    label: string;
    /** One line naming what is given up. This is the honest half of the old label. */
    trade: string;
    /**
     * Profile name for `pcm-player`'s `set-profile`. Selects the *tracking* behaviour
     * (jitter-estimate alpha, studio handling) — not the depth, which `targetMs` sets.
     * Only names the worklet's table actually contains.
     */
    workletProfile: 'studio' | 'auto' | 'robust';
    /** Requested ring headroom in milliseconds. Internal; never displayed. */
    targetMs: number;
}

export const PRESETS: readonly Preset[] = [
    {
        id: 'responsive',
        label: 'Responsive',
        trade: 'Least delay. Wants a wired link or strong Wi-Fi — more likely to drop out.',
        workletProfile: 'studio',
        targetMs: 5,
    },
    {
        id: 'balanced',
        label: 'Balanced',
        trade: 'Default. Absorbs ordinary Wi-Fi jitter without much added delay.',
        workletProfile: 'auto',
        targetMs: 30,
    },
    {
        id: 'stable',
        label: 'Stable',
        trade: 'Most tolerant of weak links and Bluetooth output. Most delay.',
        workletProfile: 'robust',
        targetMs: 120,
    },
] as const;

export const DEFAULT_PRESET: PresetId = 'balanced';

/**
 * Every preset name that has ever been sent by a broadcaster override, stored in
 * `localStorage`, or written into an `onclick` in the HTML, mapped onto the three that
 * exist now.
 *
 * This map is the compatibility surface, and it is the reason the vocabulary could be
 * collapsed without a migration: an older broadcaster asking for `esports` gets the
 * responsive stop rather than falling through to a default, which is what used to
 * happen inside the worklet — `instant`, `esports`, `max` and `bluetooth` were never in
 * its profile table, so all four silently landed on its 50 ms fallback.
 */
const ALIASES: Readonly<Record<string, PresetId>> = {
    responsive: 'responsive',
    instant: 'responsive',
    esports: 'responsive',
    audiophile: 'responsive',
    low_latency: 'responsive',
    studio: 'responsive',

    balanced: 'balanced',
    native: 'balanced',
    standard: 'balanced',
    auto: 'balanced',
    max: 'balanced',

    stable: 'stable',
    double: 'stable',
    bluetooth: 'stable',
    robust: 'stable',
};

/** Resolve any historical or current preset name. Unknown names fall to the default. */
export function resolvePreset(name: string | null | undefined): Preset {
    const id = ALIASES[String(name ?? '').toLowerCase()] ?? DEFAULT_PRESET;
    return PRESETS.find(p => p.id === id) as Preset;
}

export function presetById(id: PresetId): Preset {
    return PRESETS.find(p => p.id === id) as Preset;
}

/**
 * The worklet profile for a free-chosen buffer depth, for the manual override slider.
 *
 * Here rather than in the receiver so the slider and the presets cannot disagree about
 * which tracking behaviour a given depth wants — the thresholds are the presets' own
 * `targetMs` values, read from the table rather than restated.
 */
export function workletProfileForMs(ms: number): Preset['workletProfile'] {
    const sorted = [...PRESETS].sort((a, b) => a.targetMs - b.targetMs);
    for (const p of sorted) {
        if (ms <= p.targetMs) return p.workletProfile;
    }
    return sorted[sorted.length - 1].workletProfile;
}

/** The preset a manual depth sits closest to, for highlighting the right control. */
export function presetNearestMs(ms: number): Preset {
    return PRESETS.reduce((best, p) =>
        Math.abs(p.targetMs - ms) < Math.abs(best.targetMs - ms) ? p : best
    );
}
