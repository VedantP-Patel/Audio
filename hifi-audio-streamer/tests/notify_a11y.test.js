/**
 * C5/U4 — the notification surface that replaced `alert()`/`confirm()`.
 *
 * What is worth testing here is not that a div appears; it is the accessibility contract,
 * because that is the part that silently regresses. Specifically:
 *
 *  - errors land in an ASSERTIVE region and info lands in a POLITE one. A single region
 *    would either interrupt the user for a routine notice or let a failure queue behind
 *    one, and since a live region's politeness is fixed when the region is inserted, this
 *    can only be got right by construction — which is exactly the kind of thing a later
 *    refactor collapses back into one node without noticing.
 *  - `confirmDialog` restores focus to the element that opened it. Without the restore a
 *    keyboard user is dropped at `document.body` and has to tab from the top of the page.
 *  - the destructive variant focuses Cancel, so Enter-on-open cannot disconnect listeners.
 *  - user-supplied strings are inserted as text, never as markup: two call sites
 *    interpolate an exception message and one interpolates a device-reported IP.
 *
 * Runs against a hand-rolled DOM stub rather than a headless browser: the module touches a
 * dozen DOM methods and the rest of this suite is dependency-free node, which is worth
 * keeping.
 */
import assert from 'assert';

// ---------------------------------------------------------------------------
// Minimal DOM stub. Only what notify.ts actually calls.
// ---------------------------------------------------------------------------
class FakeNode {
    constructor(tagName) {
        this.tagName = String(tagName).toUpperCase();
        this.children = [];
        this.parentNode = null;
        this.attributes = {};
        this.style = { cssText: '' };
        this.dataset = {};
        this.listeners = {};
        this._text = '';
        this.id = '';
        this.title = '';
    }
    get isConnected() {
        let n = this;
        while (n.parentNode) n = n.parentNode;
        return n === fakeDocument._root;
    }
    appendChild(child) { child.parentNode = this; this.children.push(child); return child; }
    removeChild(child) {
        const i = this.children.indexOf(child);
        if (i >= 0) { this.children.splice(i, 1); child.parentNode = null; }
        return child;
    }
    remove() { if (this.parentNode) this.parentNode.removeChild(this); }
    setAttribute(k, v) { this.attributes[k] = String(v); }
    getAttribute(k) { return Object.prototype.hasOwnProperty.call(this.attributes, k) ? this.attributes[k] : null; }
    addEventListener(type, fn) { (this.listeners[type] ||= []).push(fn); }
    removeEventListener(type, fn) {
        const l = this.listeners[type];
        if (l) this.listeners[type] = l.filter(f => f !== fn);
    }
    dispatch(type, ev = {}) {
        for (const fn of (this.listeners[type] || []).slice()) fn({ target: this, ...ev });
    }
    click() { this.dispatch('click', { target: this }); }
    focus() { fakeDocument.activeElement = this; }
    set textContent(v) { this._text = String(v); this.children.length = 0; }
    get textContent() {
        return this._text + this.children.map(c => c.textContent).join('');
    }
    /** Concatenated text, for assertions. */
    get allText() { return this.textContent; }
    /** Every descendant, depth-first. */
    descendants() {
        const out = [];
        const walk = n => { for (const c of n.children) { out.push(c); walk(c); } };
        walk(this);
        return out;
    }
    findByTag(tag) { return this.descendants().filter(n => n.tagName === tag.toUpperCase()); }
}

class FakeText extends FakeNode {
    constructor(data) { super('#text'); this._text = String(data); }
}

const fakeDocument = {
    _root: null,
    body: null,
    activeElement: null,
    listeners: {},
    createElement: tag => new FakeNode(tag),
    createTextNode: data => new FakeText(data),
    addEventListener(type, fn) { (this.listeners[type] ||= []).push(fn); },
    removeEventListener(type, fn) {
        const l = this.listeners[type];
        if (l) this.listeners[type] = l.filter(f => f !== fn);
    },
    dispatch(type, ev) { for (const fn of (this.listeners[type] || []).slice()) fn(ev); },
};

function resetDom() {
    fakeDocument._root = new FakeNode('html');
    fakeDocument.body = fakeDocument._root.appendChild(new FakeNode('body'));
    fakeDocument.activeElement = fakeDocument.body;
    fakeDocument.listeners = {};
}
resetDom();
global.document = fakeDocument;
// Deliberately absent: `requestAnimationFrame`. The module feature-detects it and sets
// opacity synchronously when it is missing, which is the path a non-browser host takes.

const { notify, notifyError, confirmDialog, markUnavailable } = await import('../src/ui/notify.ts');

const host = () => fakeDocument.body.children.find(c => c.id === 'hifiNotifyHost');
const regionWith = live =>
    host().children.find(c => c.getAttribute('aria-live') === live);

// ---------------------------------------------------------------------------
// 1. Politeness routing.
// ---------------------------------------------------------------------------
{
    notifyError('boom', 'It broke');
    notify({ message: 'all good', level: 'success' });

    const assertive = regionWith('assertive');
    const polite = regionWith('polite');
    assert.ok(assertive && polite, 'both live regions exist');
    assert.strictEqual(assertive.getAttribute('role'), 'alert');
    assert.strictEqual(polite.getAttribute('role'), 'status');
    assert.strictEqual(assertive.children.length, 1, 'the error went to the assertive region');
    assert.strictEqual(polite.children.length, 1, 'the success went to the polite region');
    assert.ok(assertive.allText.includes('It broke'), 'title rendered');
    assert.ok(assertive.allText.includes('boom'), 'message rendered');
}

// ---------------------------------------------------------------------------
// 2. Untrusted strings are text, not markup. Several sites interpolate `err.message`.
// ---------------------------------------------------------------------------
{
    resetDom();
    notifyError('<img src=x onerror="alert(1)">');
    const toast = regionWith('assertive').children[0];
    assert.strictEqual(toast.findByTag('img').length, 0, 'no element was parsed out of the message');
    assert.ok(toast.allText.includes('<img src=x'), 'the message is shown verbatim as text');
}

// ---------------------------------------------------------------------------
// 3. Dismiss button removes the toast; dedupeKey replaces rather than stacks.
// ---------------------------------------------------------------------------
{
    resetDom();
    notify({ message: 'first', level: 'warn', dedupeKey: 'rate' });
    notify({ message: 'second', level: 'warn', dedupeKey: 'rate' });
    const region = regionWith('assertive');
    assert.strictEqual(region.children.length, 1, 'the keyed toast was replaced, not stacked');
    assert.ok(region.children[0].allText.includes('second'));

    const dismiss = region.children[0].findByTag('button')
        .find(b => b.getAttribute('aria-label') === 'Dismiss notification');
    assert.ok(dismiss, 'every toast carries a labelled dismiss control');
    dismiss.click();
    // Removal is deferred by one fade tick, so drain the timer queue.
    await new Promise(r => setTimeout(r, 260));
    assert.strictEqual(region.children.length, 0, 'dismiss removed the toast');
}

// ---------------------------------------------------------------------------
// 4. Actions suppress auto-dismiss and fire their callback.
// ---------------------------------------------------------------------------
{
    resetDom();
    let fired = 0;
    notify({
        message: 'retry?',
        level: 'error',
        timeoutMs: 1, // must be ignored: an actionable toast never expires
        actions: [{ label: 'Retry', primary: true, onClick: () => { fired++; } }],
    });
    const region = regionWith('assertive');
    await new Promise(r => setTimeout(r, 60));
    assert.strictEqual(region.children.length, 1, 'an actionable toast ignored the timeout');
    region.children[0].findByTag('button').find(b => b.textContent === 'Retry').click();
    assert.strictEqual(fired, 1, 'the action ran');
}

// ---------------------------------------------------------------------------
// 5. confirmDialog: focus restore, destructive default, Escape, aria wiring.
// ---------------------------------------------------------------------------
{
    resetDom();
    const opener = fakeDocument.body.appendChild(new FakeNode('button'));
    opener.focus();

    const p = confirmDialog({
        title: 'Disconnect all 3 devices?',
        message: 'They stop receiving audio immediately.',
        confirmLabel: 'Disconnect all 3',
        destructive: true,
    });

    const backdrop = fakeDocument.body.children.at(-1);
    const card = backdrop.children[0];
    assert.strictEqual(card.getAttribute('role'), 'dialog');
    assert.strictEqual(card.getAttribute('aria-modal'), 'true');
    assert.ok(card.getAttribute('aria-labelledby'), 'the dialog names itself');
    assert.ok(card.getAttribute('aria-describedby'), 'the dialog describes itself');

    const buttons = card.findByTag('button');
    assert.strictEqual(buttons.length, 2);
    assert.strictEqual(
        fakeDocument.activeElement, buttons[0],
        'a destructive dialog opens focused on Cancel, so Enter cannot confirm it'
    );

    // Tab wraps within the dialog rather than escaping into the page behind it.
    let defaulted = false;
    fakeDocument.dispatch('keydown', { key: 'Tab', shiftKey: false, preventDefault: () => { defaulted = true; } });
    assert.ok(defaulted, 'Tab is handled, not left to the document');
    assert.strictEqual(fakeDocument.activeElement, buttons[1], 'Tab moved to the confirm button');
    fakeDocument.dispatch('keydown', { key: 'Tab', shiftKey: false, preventDefault: () => {} });
    assert.strictEqual(fakeDocument.activeElement, buttons[0], 'Tab wrapped back around');

    fakeDocument.dispatch('keydown', { key: 'Escape', preventDefault: () => {} });
    assert.strictEqual(await p, false, 'Escape resolves as a cancel');
    assert.strictEqual(fakeDocument.activeElement, opener, 'focus returned to the invoking element');
    assert.ok(!backdrop.isConnected, 'the dialog was removed from the tree');
    assert.strictEqual(
        (fakeDocument.listeners['keydown'] || []).length, 0,
        'the document-level key handler was unregistered'
    );
}

// ---------------------------------------------------------------------------
// 6. confirmDialog resolves true on the affirmative button.
// ---------------------------------------------------------------------------
{
    resetDom();
    const p = confirmDialog({ title: 'Proceed?', message: 'ok?' });
    const card = fakeDocument.body.children.at(-1).children[0];
    const accept = card.findByTag('button')[1];
    assert.strictEqual(fakeDocument.activeElement, accept, 'a non-destructive dialog focuses Confirm');
    accept.click();
    assert.strictEqual(await p, true);
}

// ---------------------------------------------------------------------------
// 7. markUnavailable: the replacement for a control that only ever errored.
// ---------------------------------------------------------------------------
{
    const el = new FakeNode('input');
    markUnavailable(el, 'needs the desktop app');
    assert.strictEqual(el.disabled, true);
    assert.strictEqual(el.getAttribute('aria-disabled'), 'true');
    assert.strictEqual(el.title, 'needs the desktop app', 'the reason is discoverable, not hidden');
    // Must tolerate a missing element: the gate runs on both hosts and the control is
    // absent from one of the two pages.
    assert.doesNotThrow(() => markUnavailable(null, 'x'));
}

console.log('notify a11y: all assertions passed');
