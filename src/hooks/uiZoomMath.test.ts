import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { computeScreenSizeFactor, computeUiZoom, isCollapsedWindowSize } from './uiZoomMath';

const close = (actual: number, expected: number) =>
  assert.ok(Math.abs(actual - expected) < 1e-9, `${actual} ≈ ${expected}`);

describe('computeUiZoom', () => {
  it('100 % looks like beta.6: zoom = screen factor', () => {
    const r = computeUiZoom({ userScale: 1, screenFactor: 0.9, windowWidth: 1920, windowHeight: 1017 });
    close(r.effectiveZoom, 0.9);
    assert.equal(r.visibleScale, 1);
    assert.equal(r.limited, false);
  });

  it('Full HD maximized at 200 % fits (zoom 1.8)', () => {
    const r = computeUiZoom({ userScale: 2, screenFactor: 0.9, windowWidth: 1920, windowHeight: 1017 });
    close(r.effectiveZoom, 1.8);
    assert.equal(r.limited, false);
  });

  it('caps the zoom at min(width/960, height/540) and keeps the wish', () => {
    // 1280×800, factor 1: max zoom = min(1.333, 1.481) → limit 133 %
    const r = computeUiZoom({ userScale: 2, screenFactor: 1, windowWidth: 1280, windowHeight: 800 });
    assert.equal(r.limit, 1.33);
    assert.equal(r.visibleScale, 1.33);
    close(r.effectiveZoom, 1.33);
    assert.ok(r.effectiveZoom <= Math.min(1280 / 960, 800 / 540));
    assert.equal(r.limited, true);
  });

  it('the height can be the binding side', () => {
    const r = computeUiZoom({ userScale: 2, screenFactor: 1, windowWidth: 2560, windowHeight: 700 });
    assert.equal(r.limit, 1.29);
  });

  it('never limits the visible scale below 100 %', () => {
    const r = computeUiZoom({ userScale: 1.5, screenFactor: 1, windowWidth: 800, windowHeight: 450 });
    assert.equal(r.limit, 1);
    assert.equal(r.visibleScale, 1);
    close(r.effectiveZoom, 1);
    const small = computeUiZoom({ userScale: 0.8, screenFactor: 1, windowWidth: 800, windowHeight: 450 });
    assert.equal(small.visibleScale, 0.8);
    assert.equal(small.limited, false);
  });

  it('applies the wish again once the window is larger', () => {
    const small = computeUiZoom({ userScale: 1.5, screenFactor: 1, windowWidth: 1200, windowHeight: 700 });
    const large = computeUiZoom({ userScale: 1.5, screenFactor: 1, windowWidth: 2560, windowHeight: 1400 });
    assert.equal(small.limited, true);
    assert.equal(large.visibleScale, 1.5);
    assert.equal(large.limited, false);
  });

  it('is stable: same logical window size gives the same zoom (no feedback)', () => {
    const input = { userScale: 2, screenFactor: 0.82, windowWidth: 1366, windowHeight: 720 };
    const a = computeUiZoom(input);
    const b = computeUiZoom({ ...input });
    assert.deepEqual(a, b);
  });

  it('without a known window size it only applies the range limit', () => {
    const r = computeUiZoom({ userScale: 2, screenFactor: 1, windowWidth: null, windowHeight: null });
    assert.equal(r.limit, 2);
    assert.equal(r.visibleScale, 2);
  });
});

describe('computeScreenSizeFactor (unchanged from beta.6)', () => {
  it('keeps the four steps', () => {
    assert.equal(computeScreenSizeFactor(2560), 1);
    assert.equal(computeScreenSizeFactor(1920), 0.9);
    assert.equal(computeScreenSizeFactor(1366), 0.82);
    assert.equal(computeScreenSizeFactor(1024), 0.72);
  });
});

describe('isCollapsedWindowSize (minimized window)', () => {
  it('flags 0x0, 0 width or 0 height, but not a real or unknown size', () => {
    assert.equal(isCollapsedWindowSize({ width: 0, height: 0 }), true);
    assert.equal(isCollapsedWindowSize({ width: 0, height: 700 }), true);
    assert.equal(isCollapsedWindowSize({ width: 1200, height: 0 }), true);
    assert.equal(isCollapsedWindowSize({ width: Number.NaN, height: 600 }), true);
    assert.equal(isCollapsedWindowSize({ width: 1280, height: 720 }), false);
    assert.equal(isCollapsedWindowSize(null), false);
  });

  it('0x0 passed to computeUiZoom would lift the cap — the hook must skip it', () => {
    const real = computeUiZoom({ userScale: 2, screenFactor: 1, windowWidth: 1200, windowHeight: 600 });
    assert.ok(real.limited);
    const unknown = computeUiZoom({ userScale: 2, screenFactor: 1, windowWidth: null, windowHeight: null });
    assert.equal(unknown.limited, false);
    assert.equal(isCollapsedWindowSize({ width: 0, height: 0 }), true);
  });
});
