import assert from 'node:assert/strict';
import test from 'node:test';
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { setupI18n } from '@lingui/core';
import { I18nProvider, useLingui } from '@lingui/react';
import { messages as deMessages } from '@/locales/de.js';
import { messages as enMessages } from '@/locales/en.js';
import { FootCalibrationError, FootCalibrationOverlapError } from '@/features/calibration/footCalibration';
import { resolveSliceRunStop } from '@/features/slicing/sliceFailure';

// The real Lingui macro and the real compiled catalogs (R8-5): a message id
// that drifts from the catalog, or a missing German entry, fails here.
function FailureNotice({ error }: { error: unknown }) {
  const { _ } = useLingui();
  const stop = resolveSliceRunStop(_, error);
  return stop.message ? <div role="alert">{stop.message}</div> : <div data-stage={stop.stage} />;
}

async function renderIn(locale: 'de' | 'en', error: unknown) {
  const i18n = setupI18n({ locale, messages: { de: deMessages, en: enMessages } });
  const container = document.createElement('div');
  document.body.appendChild(container);
  const root = createRoot(container);
  await act(async () => {
    root.render(<I18nProvider i18n={i18n}><FailureNotice error={error} /></I18nProvider>);
  });
  const text = container.querySelector('[role="alert"]')?.textContent ?? null;
  await act(async () => root.unmount());
  container.remove();
  return text;
}

test('the foot calibration overlap shows the remedy in German', async () => {
  const text = await renderIn('de', new FootCalibrationOverlapError());
  assert.equal(
    text,
    'Die Kalibrierwürfel stehen zu dicht: Ihre Zonen überlappen. Würfel nur in 90°-Schritten drehen '
      + '(0°, 90°, 180°, 270°), nicht skalieren und andere Teile mindestens 2 mm entfernt halten. Dann erneut slicen.',
  );
});

test('the foot calibration overlap shows the remedy in English', async () => {
  const text = await renderIn('en', new FootCalibrationOverlapError());
  assert.match(text ?? '', /^The foot calibration cubes are too close together: their zones overlap\. Rotate the calibration cubes only in 90° steps/);
});

test('every foot calibration refusal is translated into German (R8-5 review)', async () => {
  const codes = ['foot-calibration-renamed', 'foot-calibration-tilted', 'foot-calibration-scaled', 'foot-calibration-mode'] as const;
  const german = [/ursprünglichen Namen/, /flach auf der Platte/, /nicht skaliert/, /„Slicer“/];
  for (const [i, code] of codes.entries()) {
    const text = await renderIn('de', new FootCalibrationError(code));
    assert.match(text ?? '', german[i], code);
    assert.notEqual(text, await renderIn('en', new FootCalibrationError(code)));
  }
  const engine = 'Slicing failed: invalid compensation: foot-calibration-zone-occupied: calibration zone 3 on layer 1';
  assert.match(await renderIn('de', engine) ?? '', /2 mm/);
  assert.match(await renderIn('de', engine) ?? '', /Stützen/);
});

test('an error without text shows the generic message, translated', async () => {
  assert.equal(await renderIn('de', null), 'Unbekannter Fehler beim Slicen.');
  assert.equal(await renderIn('en', undefined), 'Unknown slicing error.');
  assert.equal(await renderIn('de', new Error('Native slicer crashed')), 'Native slicer crashed');
});
