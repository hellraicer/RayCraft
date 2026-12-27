import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import { getUiZoomShortcut, setupHotkeyListeners } from '../HotkeyRegistryManager';
import { getPrimaryModifierKey } from '../hotkeyStore';
import { UI_SCALE_STORAGE_KEY, setUiScaleLimit } from '@/components/settings/uiScalePreference';

type Ev = Parameters<typeof getUiZoomShortcut>[0];
const ctrl = (key: string, extra: Partial<Ev> = {}): Ev => ({
  key, code: '', ctrlKey: true, metaKey: false, altKey: false, ...extra,
});

describe('getUiZoomShortcut', () => {
  it('maps + = - _ 0 with Ctrl', () => {
    assert.equal(getUiZoomShortcut(ctrl('+'), 'ctrl'), 'in');
    assert.equal(getUiZoomShortcut(ctrl('='), 'ctrl'), 'in');
    assert.equal(getUiZoomShortcut(ctrl('-'), 'ctrl'), 'out');
    assert.equal(getUiZoomShortcut(ctrl('_'), 'ctrl'), 'out');
    assert.equal(getUiZoomShortcut(ctrl('0'), 'ctrl'), 'reset');
  });

  it('maps the numpad keys by code (also with NumLock off)', () => {
    assert.equal(getUiZoomShortcut(ctrl('+', { code: 'NumpadAdd' }), 'ctrl'), 'in');
    assert.equal(getUiZoomShortcut(ctrl('-', { code: 'NumpadSubtract' }), 'ctrl'), 'out');
    assert.equal(getUiZoomShortcut(ctrl('Insert', { code: 'Numpad0' }), 'ctrl'), 'reset');
  });

  it('ignores AltGr (Ctrl+Alt) and the AltGraph modifier state', () => {
    assert.equal(getUiZoomShortcut(ctrl('~', { altKey: true }), 'ctrl'), null);
    assert.equal(getUiZoomShortcut(ctrl('+', { altKey: true }), 'ctrl'), null);
    assert.equal(getUiZoomShortcut(ctrl('0', { altKey: true, code: 'Numpad0' }), 'ctrl'), null);
    assert.equal(getUiZoomShortcut(ctrl('+', { getModifierState: (k) => k === 'AltGraph' }), 'ctrl'), null);
  });

  it('needs the primary modifier', () => {
    assert.equal(getUiZoomShortcut(ctrl('+', { ctrlKey: false }), 'ctrl'), null);
    assert.equal(getUiZoomShortcut(ctrl('+'), 'meta'), null);
    assert.equal(getUiZoomShortcut(ctrl('+', { ctrlKey: false, metaKey: true }), 'meta'), 'in');
    assert.equal(getUiZoomShortcut(ctrl('1'), 'ctrl'), null);
  });
});

describe('setupHotkeyListeners: UI zoom', () => {
  const withMockWindow = (run: (keydown: (e: any) => void, store: Map<string, string>) => void) => {
    const store = new Map<string, string>();
    const listeners = new Map<string, (e: any) => void>();
    const originalWindow = (globalThis as any).window;
    (globalThis as any).window = {
      addEventListener: (type: string, fn: (e: any) => void) => listeners.set(type, fn),
      removeEventListener: () => {},
      dispatchEvent: () => true,
      localStorage: {
        getItem: (k: string) => store.get(k) ?? null,
        setItem: (k: string, v: string) => store.set(k, v),
      },
    };
    const teardown = setupHotkeyListeners();
    try {
      run(listeners.get('keydown')!, store);
    } finally {
      teardown();
      setUiScaleLimit(null);
      (globalThis as any).window = originalWindow;
    }
  };

  const keyEvent = (key: string, extra: Record<string, unknown> = {}) => {
    const primary = getPrimaryModifierKey();
    let prevented = false;
    const event = {
      key, code: '', repeat: false, shiftKey: false, altKey: false,
      ctrlKey: primary === 'ctrl', metaKey: primary === 'meta',
      target: null as unknown,
      preventDefault: () => { prevented = true; },
      ...extra,
    };
    return { event, wasPrevented: () => prevented };
  };

  it('steps, resets and prevents the default — even inside a text field', () => {
    withMockWindow((keydown, store) => {
      const input = { tagName: 'INPUT' };
      const plus = keyEvent('+', { target: input });
      keydown(plus.event);
      assert.equal(plus.wasPrevented(), true);
      assert.equal(store.get(UI_SCALE_STORAGE_KEY), '1.1');

      keydown(keyEvent('+', { code: 'NumpadAdd' }).event);
      assert.equal(store.get(UI_SCALE_STORAGE_KEY), '1.2');

      keydown(keyEvent('-', { code: 'NumpadSubtract', target: input }).event);
      assert.equal(store.get(UI_SCALE_STORAGE_KEY), '1.1');

      const zero = keyEvent('Insert', { code: 'Numpad0' });
      keydown(zero.event);
      assert.equal(zero.wasPrevented(), true);
      assert.equal(store.get(UI_SCALE_STORAGE_KEY), '1');
    });
  });

  it('AltGr does not zoom and is not prevented', () => {
    withMockWindow((keydown, store) => {
      const altGr = keyEvent('~', { ctrlKey: true, altKey: true, target: { tagName: 'INPUT' } });
      keydown(altGr.event);
      assert.equal(altGr.wasPrevented(), false);
      assert.equal(store.has(UI_SCALE_STORAGE_KEY), false);
    });
  });

  it('Ctrl + at the window limit leaves the wish alone; Ctrl − acts at once', () => {
    withMockWindow((keydown, store) => {
      store.set(UI_SCALE_STORAGE_KEY, '1.5');
      setUiScaleLimit(1.25);
      keydown(keyEvent('+').event);
      assert.equal(store.get(UI_SCALE_STORAGE_KEY), '1.5');
      keydown(keyEvent('-').event);
      assert.equal(store.get(UI_SCALE_STORAGE_KEY), '1.2');
    });
  });
});
