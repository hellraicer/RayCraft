import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import {
  MIN_UI_SCALE,
  MAX_UI_SCALE,
  DEFAULT_UI_SCALE,
  UI_SCALE_PRESETS,
  normalizeUiScale,
  getSavedUiScale,
  stepUiScale,
  stepUiScaleFromVisible,
} from './uiScalePreference';

describe('UI scale range (beta.7: 80–200 %)', () => {
  it('uses 0.8–2.0 and the new presets', () => {
    assert.equal(MIN_UI_SCALE, 0.8);
    assert.equal(MAX_UI_SCALE, 2);
    assert.deepEqual([...UI_SCALE_PRESETS], [0.8, 0.9, 1, 1.1, 1.25, 1.5, 1.75, 2]);
  });

  it('clamps legacy saved values from the old 25–400 % range', () => {
    assert.equal(normalizeUiScale(0.75), 0.8);
    assert.equal(normalizeUiScale(0.25), 0.8);
    assert.equal(normalizeUiScale(3), 2);
    assert.equal(normalizeUiScale(1.5), 1.5);
  });
});

describe('stepUiScale (10 % grid)', () => {
  it('snaps off-grid values to the next grid line', () => {
    assert.equal(stepUiScale(1.25, 1), 1.3);
    assert.equal(stepUiScale(1.25, -1), 1.2);
    assert.equal(stepUiScale(1.75, 1), 1.8);
    assert.equal(stepUiScale(1.75, -1), 1.7);
  });

  it('moves a full step from a grid value, despite float noise', () => {
    assert.equal(stepUiScale(1, 1), 1.1);
    assert.equal(stepUiScale(1.1, 1), 1.2);
    assert.equal(stepUiScale(1.1, -1), 1);
    assert.equal(stepUiScale(0.9, -1), 0.8);
  });

  it('stays inside 80–200 %', () => {
    assert.equal(stepUiScale(0.8, -1), 0.8);
    assert.equal(stepUiScale(2, 1), 2);
    assert.equal(stepUiScale(1.95, 1), 2);
  });
});

describe('stepUiScaleFromVisible (window limit)', () => {
  it('does not raise the wish invisibly at the limit', () => {
    assert.equal(stepUiScaleFromVisible(1.5, 1.2, 1), 1.5);
    assert.equal(stepUiScaleFromVisible(1.2, 1.2, 1), 1.2);
    assert.equal(stepUiScaleFromVisible(2, null, 1), 2);
  });

  it('steps up normally below the limit', () => {
    assert.equal(stepUiScaleFromVisible(1, 1.5, 1), 1.1);
    assert.equal(stepUiScaleFromVisible(1.2, null, 1), 1.3);
  });

  it('steps down from the visible value so the first press has an effect', () => {
    assert.equal(stepUiScaleFromVisible(2, 1.25, -1), 1.2);
    assert.equal(stepUiScaleFromVisible(1.5, 1.2, -1), 1.1);
    assert.equal(stepUiScaleFromVisible(1.3, null, -1), 1.2);
  });
});

describe('normalizeUiScale', () => {
  it('clamps values below the custom minimum to MIN_UI_SCALE', () => {
    assert.equal(normalizeUiScale(0.1), MIN_UI_SCALE);
    assert.equal(normalizeUiScale(0), MIN_UI_SCALE);
    assert.equal(normalizeUiScale(-2), MIN_UI_SCALE);
  });

  it('clamps values above the custom maximum to MAX_UI_SCALE', () => {
    assert.equal(normalizeUiScale(10), MAX_UI_SCALE);
    assert.equal(normalizeUiScale(999), MAX_UI_SCALE);
  });

  it('accepts arbitrary finite values within range (custom scale)', () => {
    assert.equal(normalizeUiScale(1.37), 1.37);
    assert.equal(normalizeUiScale(0.25), MIN_UI_SCALE);
    assert.equal(normalizeUiScale(4), MAX_UI_SCALE);
    assert.equal(normalizeUiScale(1), 1);
  });

  it('still accepts every preset quick-pick', () => {
    for (const preset of UI_SCALE_PRESETS) {
      assert.equal(normalizeUiScale(preset), preset);
    }
  });

  it('falls back to the default for non-finite or non-number input', () => {
    assert.equal(normalizeUiScale(NaN), DEFAULT_UI_SCALE);
    assert.equal(normalizeUiScale(Infinity), DEFAULT_UI_SCALE);
    assert.equal(normalizeUiScale('87'), DEFAULT_UI_SCALE);
    assert.equal(normalizeUiScale(null), DEFAULT_UI_SCALE);
    assert.equal(normalizeUiScale(undefined), DEFAULT_UI_SCALE);
    assert.equal(normalizeUiScale({}), DEFAULT_UI_SCALE);
  });

  it('keeps every preset within the custom range bounds', () => {
    for (const preset of UI_SCALE_PRESETS) {
      assert.ok(preset >= MIN_UI_SCALE && preset <= MAX_UI_SCALE);
    }
  });
});

describe('getSavedUiScale (no window in node)', () => {
  it('returns the default outside a browser environment', () => {
    assert.equal(getSavedUiScale(), DEFAULT_UI_SCALE);
  });
});
