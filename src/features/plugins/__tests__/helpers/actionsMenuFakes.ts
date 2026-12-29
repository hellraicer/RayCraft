import type { ActionsMenuView, MenuAction } from '../../pluginActions';

const t = (en: string, de: string) => ({ en, de });

/** One menu action as the host's `plugin_actions_menu` returns it. */
export function menuAction(id: string, extra: Partial<MenuAction> = {}): MenuAction {
  return {
    id,
    group: 'check',
    order: 10,
    icon: 'cube',
    title: t(`Action ${id}`, `Aktion ${id}`),
    subtitle: t(`What ${id} does`, `Was ${id} macht`),
    category: 'analysis',
    requires: ['sceneRead'],
    scopes: ['all', 'models'],
    defaultScope: 'all',
    timeoutS: 600,
    needs: [],
    accepts: [],
    options: [],
    ...extra,
  };
}

/** A small menu: two groups (given out of order), every option type, a locked and a sceneless action. */
export function actionsMenu(): ActionsMenuView {
  return {
    state: 'ok',
    problems: [],
    hostFeatures: ['actions2'],
    menu: {
      groups: [
        { id: 'data', order: 20, title: t('Plugin data', 'Plugin-Daten') },
        { id: 'check', order: 10, title: t('Checks', 'Prüfungen') },
        { id: 'empty', order: 5, title: t('Empty', 'Leer') },
      ],
      actions: [
        menuAction('layers.check', {
          order: 20,
          icon: 'layers',
          title: t('Layer check', 'Schichtprüfung'),
          options: [
            { id: 'detail', type: 'choice', default: 'normal', label: t('Detail', 'Genauigkeit'),
              choices: [{ value: 'fast', label: t('Fast', 'Schnell') }, { value: 'normal', label: t('Normal', 'Normal') }] },
            { id: 'peel-limit', type: 'toggle', default: false, label: t('Peel limit', 'Abzugsgrenze') },
            { id: 'peel-limit-n', type: 'number', unit: 'n', min: 1, max: 500, step: 1, decimals: 0, default: 50,
              visibleIf: { option: 'peel-limit', equals: true }, label: t('Limit', 'Grenze'),
              help: t('Force per layer', 'Kraft je Schicht') },
            { id: 'passes', type: 'integer', min: 1, max: 9, default: 2, label: t('Passes', 'Durchgänge') },
            { id: 'note', type: 'text', maxLength: 20, default: '', label: t('Note', 'Notiz'), required: false },
            { id: 'printer', type: 'profile', source: 'host.printer', required: false, label: t('Printer', 'Drucker') },
          ],
        }),
        menuAction('geometry.check', { order: 10, title: t('Geometry check', 'Geometrie prüfen') }),
        menuAction('future.thing', { order: 30, locked: "option 'x' has the unknown type 'curve'" }),
        menuAction('models.rollback', {
          group: 'data',
          icon: 'model',
          category: 'input',
          requires: ['pluginData'],
          scopes: ['none'],
          defaultScope: 'none',
          title: t('Roll back model', 'Modell zurücksetzen'),
          confirm: t('This deletes the newest model.', 'Das löscht das neueste Modell.'),
          options: [
            { id: 'model', type: 'profile', source: 'plugin.list', listId: 'models', required: false, label: t('Model', 'Modell') },
          ],
        }),
      ],
      hidden: [],
    },
  };
}
