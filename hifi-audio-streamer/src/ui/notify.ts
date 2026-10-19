/**
 * C5/U4 — the app's error surface, made non-blocking and screen-reader-visible.
 *
 * What this replaces: seven `window.alert()` calls and two `window.confirm()` calls
 * spread across the receiver and broadcaster entry points. Each one was wrong in the
 * same three ways.
 *
 * 1. **Blocking.** `alert()` spins a nested event loop in the tab that owns the
 *    `AudioContext`. Every one of these sites can fire while a stream is live, and the
 *    ones that matter most (`Audio initialization failed`, `Native Audio Error`) fire
 *    exactly then. The modal is a stall on the same thread that services the worklet's
 *    message port and the socket, so the reaction to a glitch was a longer glitch.
 * 2. **Inaccessible.** A native dialog cannot be announced with a chosen politeness,
 *    cannot be styled to the app's contrast, and — for `confirm()` — gives no way to
 *    label the destructive choice as destructive. There had been no accessibility pass
 *    on this project at all; this module is the first one.
 * 3. **Unstyleable and unstackable.** Two failures in quick succession queued two OS
 *    dialogs, so the user dismissed one message to discover another, with no way to see
 *    both or to scroll back to the first.
 *
 * Design notes that are not obvious:
 *
 * - **Two live regions, not one.** `role="status"` (`aria-live="polite"`) for info and
 *   success, `role="alert"` (`aria-live="assertive"`) for warnings and errors. A single
 *   assertive region would interrupt the user for a routine "recording saved"; a single
 *   polite one would let a failure wait behind whatever is being read. The politeness of
 *   a live region is fixed when it is inserted, so the two regions are separate nodes
 *   created up front, and only their children change.
 * - **Toasts with actions do not auto-dismiss.** An affordance that disappears on a timer
 *   is a trap for anyone reading at their own pace; anything actionable stays until it is
 *   acted on or dismissed.
 * - **`confirmDialog` returns a promise and traps focus.** It is a real modal — that is
 *   the correct pattern for a destructive confirmation — but it is a DOM modal, so the
 *   event loop keeps running and audio keeps playing while it is open. Focus moves in,
 *   is trapped for the lifetime, and is restored to the invoking element on close, which
 *   is the part hand-rolled dialogs usually miss.
 *
 * No dependency: this project has no UI library on the receiver page and adding one for
 * nine call sites would be the larger change.
 */

export type NotifyLevel = 'info' | 'success' | 'warn' | 'error';

export interface NotifyAction {
    /** Button label. Keep it a verb. */
    label: string;
    /** Invoked on activation. The toast closes first, so this may itself notify. */
    onClick: () => void;
    /** Renders as the affirmative/primary button. At most one per toast. */
    primary?: boolean;
}

export interface NotifyOptions {
    /** Optional bold lead-in. Omit for one-line messages. */
    title?: string;
    message: string;
    level?: NotifyLevel;
    /**
     * Auto-dismiss delay. Defaults to 6 s for info/success and 10 s for warn/error —
     * a failure needs longer to read than a confirmation. `0` pins the toast open.
     * Ignored (forced to 0) when `actions` is non-empty.
     */
    timeoutMs?: number;
    actions?: NotifyAction[];
    /**
     * Collapse key. A second notify with the same key replaces the first in place
     * instead of stacking, so a repeating failure does not bury the screen. The
     * sample-rate notice and the per-stream error sites use this.
     */
    dedupeKey?: string;
}

const LEVEL_STYLE: Record<NotifyLevel, { accent: string; ground: string; ink: string }> = {
    info: { accent: '#3b82f6', ground: '#111827', ink: '#f9fafb' },
    success: { accent: '#22c55e', ground: '#111827', ink: '#f9fafb' },
    warn: { accent: '#f59e0b', ground: '#1f2937', ink: '#f9fafb' },
    error: { accent: '#ef4444', ground: '#2a1216', ink: '#fee2e2' },
};

const CONTAINER_CSS =
    'position:fixed;bottom:1.25rem;left:50%;transform:translateX(-50%);z-index:9999;' +
    'display:flex;flex-direction:column;gap:0.5rem;align-items:center;' +
    'max-width:min(92vw,560px);pointer-events:none;';

interface Regions {
    polite: HTMLElement;
    assertive: HTMLElement;
}

let regions: Regions | null = null;
const byKey = new Map<string, HTMLElement>();

function ensureRegions(): Regions | null {
    if (typeof document === 'undefined' || !document.body) return null;
    if (regions && regions.polite.isConnected && regions.assertive.isConnected) return regions;

    const host = document.createElement('div');
    host.id = 'hifiNotifyHost';
    host.style.cssText = CONTAINER_CSS;

    // Two regions because politeness is a property of the container, not the message:
    // a live region's `aria-live` is read when the region is inserted, so a message
    // appended to a polite region cannot be made assertive after the fact.
    const polite = document.createElement('div');
    polite.setAttribute('role', 'status');
    polite.setAttribute('aria-live', 'polite');
    polite.style.cssText = 'display:flex;flex-direction:column;gap:0.5rem;align-items:center;';

    const assertive = document.createElement('div');
    assertive.setAttribute('role', 'alert');
    assertive.setAttribute('aria-live', 'assertive');
    assertive.style.cssText = polite.style.cssText;

    host.appendChild(assertive);
    host.appendChild(polite);
    document.body.appendChild(host);
    regions = { polite, assertive };
    return regions;
}

function dismiss(el: HTMLElement): void {
    const key = el.dataset.dedupeKey;
    if (key && byKey.get(key) === el) byKey.delete(key);
    const timer = (el as { _hideTimer?: ReturnType<typeof setTimeout> })._hideTimer;
    if (timer) clearTimeout(timer);
    el.style.opacity = '0';
    setTimeout(() => el.remove(), 220);
}

/**
 * Show a non-blocking toast. Returns a dismiss function so a caller that owns the
 * lifetime (e.g. "connecting…" replaced by its own outcome) can close it early.
 */
export function notify(opts: NotifyOptions): () => void {
    const level = opts.level ?? 'info';
    const actions = opts.actions ?? [];
    const r = ensureRegions();
    if (!r) {
        // Non-DOM host (tests, worker). Console is the honest fallback; silently
        // dropping a user-facing error would be the defect this module exists to fix.
        (level === 'error' || level === 'warn' ? console.warn : console.log)(
            `[${level}] ${opts.title ? opts.title + ': ' : ''}${opts.message}`
        );
        return () => {};
    }

    const style = LEVEL_STYLE[level];
    const el = document.createElement('div');
    el.style.cssText =
        `pointer-events:auto;background:${style.ground};color:${style.ink};` +
        `border:1px solid ${style.accent};border-left:4px solid ${style.accent};` +
        'border-radius:8px;padding:0.75rem 1rem;font-size:0.85rem;line-height:1.45;' +
        'box-shadow:0 6px 24px rgba(0,0,0,0.4);transition:opacity 0.2s ease;opacity:0;' +
        'width:100%;box-sizing:border-box;';

    const body = document.createElement('div');
    if (opts.title) {
        const strong = document.createElement('strong');
        strong.textContent = opts.title;
        body.appendChild(strong);
        body.appendChild(document.createTextNode(' '));
    }
    // textContent, not innerHTML: several call sites interpolate an exception message
    // or a device-supplied name, and neither is trusted markup.
    body.appendChild(document.createTextNode(opts.message));
    el.appendChild(body);

    const row = document.createElement('div');
    row.style.cssText = 'display:flex;gap:0.5rem;justify-content:flex-end;margin-top:0.6rem;';
    for (const action of actions) {
        const btn = document.createElement('button');
        btn.type = 'button';
        btn.textContent = action.label;
        btn.style.cssText =
            'font:inherit;cursor:pointer;border-radius:6px;padding:0.3rem 0.7rem;' +
            (action.primary
                ? `background:${style.accent};color:#0b0b0f;border:1px solid ${style.accent};font-weight:600;`
                : `background:transparent;color:${style.ink};border:1px solid rgba(255,255,255,0.25);`);
        btn.addEventListener('click', () => {
            dismiss(el);
            action.onClick();
        });
        row.appendChild(btn);
    }

    const close = document.createElement('button');
    close.type = 'button';
    close.textContent = 'Dismiss';
    close.setAttribute('aria-label', 'Dismiss notification');
    close.style.cssText =
        'font:inherit;cursor:pointer;border-radius:6px;padding:0.3rem 0.7rem;' +
        `background:transparent;color:${style.ink};border:1px solid rgba(255,255,255,0.25);`;
    close.addEventListener('click', () => dismiss(el));
    row.appendChild(close);
    el.appendChild(row);

    if (opts.dedupeKey) {
        el.dataset.dedupeKey = opts.dedupeKey;
        const prev = byKey.get(opts.dedupeKey);
        if (prev && prev.isConnected) prev.remove();
        byKey.set(opts.dedupeKey, el);
    }

    (level === 'error' || level === 'warn' ? r.assertive : r.polite).appendChild(el);
    if (typeof requestAnimationFrame === 'function') {
        requestAnimationFrame(() => { el.style.opacity = '1'; });
    } else {
        el.style.opacity = '1';
    }

    // An actionable toast never expires: a button that vanishes mid-read is worse than
    // one the user has to dismiss.
    const defaultMs = level === 'error' || level === 'warn' ? 10_000 : 6_000;
    const timeoutMs = actions.length > 0 ? 0 : (opts.timeoutMs ?? defaultMs);
    if (timeoutMs > 0) {
        (el as { _hideTimer?: ReturnType<typeof setTimeout> })._hideTimer = setTimeout(
            () => dismiss(el), timeoutMs
        );
    }
    return () => dismiss(el);
}

/** Convenience wrappers, so call sites read as intent rather than configuration. */
export const notifyError = (message: string, title = 'Something went wrong') =>
    notify({ title, message, level: 'error' });
export const notifyWarn = (message: string, title?: string) =>
    notify({ title, message, level: 'warn' });
export const notifyInfo = (message: string, title?: string) =>
    notify({ title, message, level: 'info' });

export interface ConfirmOptions {
    title: string;
    message: string;
    /** Affirmative button label. Say what will happen, not "OK". */
    confirmLabel?: string;
    cancelLabel?: string;
    /** Styles the affirmative button as destructive and focuses Cancel instead. */
    destructive?: boolean;
}

/**
 * Non-blocking replacement for `window.confirm`. Resolves `true` on confirm and `false`
 * on cancel, Escape, or backdrop click.
 *
 * Focus handling is the substance here: the invoking element is captured before the
 * dialog opens, focus is trapped inside it with Tab/Shift-Tab wrapping, and focus is
 * returned on close. Without the restore, dismissing the dialog drops the caret to
 * `document.body` and a keyboard user has to Tab from the top of the page again.
 */
export function confirmDialog(opts: ConfirmOptions): Promise<boolean> {
    if (typeof document === 'undefined' || !document.body) return Promise.resolve(false);

    const previouslyFocused = document.activeElement as HTMLElement | null;

    const backdrop = document.createElement('div');
    backdrop.style.cssText =
        'position:fixed;inset:0;z-index:10000;background:rgba(0,0,0,0.6);' +
        'display:flex;align-items:center;justify-content:center;padding:1rem;';

    const card = document.createElement('div');
    card.setAttribute('role', 'dialog');
    card.setAttribute('aria-modal', 'true');
    card.style.cssText =
        'background:#111827;color:#f9fafb;border:1px solid rgba(255,255,255,0.14);' +
        'border-radius:12px;padding:1.1rem 1.25rem;max-width:min(92vw,460px);' +
        'box-shadow:0 18px 48px rgba(0,0,0,0.55);font-size:0.9rem;line-height:1.5;';

    const heading = document.createElement('h2');
    heading.textContent = opts.title;
    heading.style.cssText = 'margin:0 0 0.5rem;font-size:1rem;';
    const headingId = `hifiConfirmTitle${Date.now()}`;
    heading.id = headingId;
    card.setAttribute('aria-labelledby', headingId);

    const text = document.createElement('p');
    text.textContent = opts.message;
    text.style.cssText = 'margin:0 0 1rem;color:#d1d5db;';
    const textId = `${headingId}Desc`;
    text.id = textId;
    card.setAttribute('aria-describedby', textId);

    const row = document.createElement('div');
    row.style.cssText = 'display:flex;gap:0.5rem;justify-content:flex-end;';

    const cancel = document.createElement('button');
    cancel.type = 'button';
    cancel.textContent = opts.cancelLabel ?? 'Cancel';
    cancel.style.cssText =
        'font:inherit;cursor:pointer;border-radius:6px;padding:0.4rem 0.85rem;' +
        'background:transparent;color:#f9fafb;border:1px solid rgba(255,255,255,0.25);';

    const accept = document.createElement('button');
    accept.type = 'button';
    accept.textContent = opts.confirmLabel ?? 'Confirm';
    const acceptColor = opts.destructive ? '#ef4444' : '#3b82f6';
    accept.style.cssText =
        'font:inherit;cursor:pointer;border-radius:6px;padding:0.4rem 0.85rem;font-weight:600;' +
        `background:${acceptColor};color:#0b0b0f;border:1px solid ${acceptColor};`;

    row.appendChild(cancel);
    row.appendChild(accept);
    card.appendChild(heading);
    card.appendChild(text);
    card.appendChild(row);
    backdrop.appendChild(card);

    return new Promise<boolean>((resolve) => {
        let settled = false;
        const finish = (value: boolean) => {
            if (settled) return;
            settled = true;
            document.removeEventListener('keydown', onKeyDown, true);
            backdrop.remove();
            // Restore before resolving: the continuation may open another dialog, and
            // it needs a sane element to return to in turn.
            if (previouslyFocused && previouslyFocused.isConnected) {
                try { previouslyFocused.focus(); } catch (_) { /* detached */ }
            }
            resolve(value);
        };

        function onKeyDown(ev: KeyboardEvent): void {
            if (ev.key === 'Escape') {
                ev.preventDefault();
                finish(false);
                return;
            }
            if (ev.key !== 'Tab') return;
            // Two focusables, so the trap is a two-element cycle rather than a general
            // tabbable-tree walk — which is both correct here and impossible to get
            // subtly wrong.
            const order: HTMLButtonElement[] = [cancel, accept];
            const idx = order.indexOf(document.activeElement as HTMLButtonElement);
            ev.preventDefault();
            const next = ev.shiftKey
                ? order[(idx <= 0 ? order.length : idx) - 1]
                : order[(idx + 1) % order.length];
            next.focus();
        }

        cancel.addEventListener('click', () => finish(false));
        accept.addEventListener('click', () => finish(true));
        backdrop.addEventListener('click', (ev) => { if (ev.target === backdrop) finish(false); });
        document.addEventListener('keydown', onKeyDown, true);

        document.body.appendChild(backdrop);
        // Destructive default is Cancel: the affirmative action here disconnects
        // listeners, and Enter-on-open should not be able to do that.
        (opts.destructive ? cancel : accept).focus();
    });
}

/**
 * Mark a control as unavailable in this host, with the reason attached.
 *
 * Replaces the pattern this project used for host-gated features — render the button,
 * then `alert()` on click that it needs the desktop app. A control whose only possible
 * outcome is a refusal is worse than an absent one: it advertises a capability, spends
 * the user's click, and teaches them the UI is unreliable. `disabled` + a `title` +
 * `aria-disabled` keeps it discoverable (the user can see the feature exists and why it
 * is off) without letting it fail.
 */
export function markUnavailable(el: HTMLElement | null, reason: string): void {
    if (!el) return;
    // Cast rather than narrow: the call sites pass whatever `getElementById` returned, and
    // the gate has to work for `<input type=checkbox>` and `<button>` alike. Both carry
    // `disabled`; nothing else here is element-specific.
    (el as unknown as { disabled: boolean }).disabled = true;
    el.setAttribute('aria-disabled', 'true');
    el.title = reason;
    el.style.opacity = '0.45';
    el.style.cursor = 'not-allowed';
}
