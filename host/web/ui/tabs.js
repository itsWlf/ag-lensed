// Tabs over panels that share one place: a tab strip and one panel shown at a time, the choice saved per viewer.
// The strip follows the tab pattern of the WAI-ARIA Authoring Practices: role tablist, tab, and tabpanel, the selected tab alone in the tab order, and the arrow keys, Home, and End moving the selection.
// A reveal() from inside a hidden panel (ui/layout.js) selects that panel's tab first, so a jump to a control in it lands on a shown control.

import { h, prefs } from './dom.js';
import { REVEAL_EVENT } from './layout.js';

// Creates tabs for items [{id, label, panel, doc}], panel being the element the tab shows; key names the saved choice (prefs "tabs.<key>").
// The first item is selected when nothing is saved.
// Returns {strip, select(id), selected()}.
export function createTabs(items, { key, label = '' }) {
  const tabs = new Map();
  const strip = h('div', { class: 'tab-strip', role: 'tablist', 'aria-label': label || key });
  let current = null;

  const select = (id, { focus = false } = {}) => {
    if (!tabs.has(id)) return;
    current = id;
    for (const [tid, { tab, panel }] of tabs) {
      const on = tid === id;
      tab.setAttribute('aria-selected', String(on));
      tab.tabIndex = on ? 0 : -1;
      tab.classList.toggle('on', on);
      panel.classList.toggle('hidden', !on);
      if (on) panel.removeAttribute('hidden');
      else panel.setAttribute('hidden', '');
    }
    prefs.set(`tabs.${key}`, id);
    if (focus) tabs.get(id).tab.focus();
  };

  const ids = items.map((it) => it.id);
  for (const it of items) {
    const tabId = `tab-${key}-${it.id}`;
    const panelId = it.panel.id || `tabpanel-${key}-${it.id}`;
    it.panel.id = panelId;
    const tab = h('button', { class: 'tab', type: 'button', role: 'tab', id: tabId, 'aria-controls': panelId, doc: it.doc }, it.label);
    it.panel.setAttribute('role', 'tabpanel');
    it.panel.setAttribute('aria-labelledby', tabId);
    tab.addEventListener('click', () => select(it.id));
    tab.addEventListener('keydown', (e) => {
      const i = ids.indexOf(it.id);
      const to = e.key === 'ArrowRight' ? ids[(i + 1) % ids.length]
        : e.key === 'ArrowLeft' ? ids[(i - 1 + ids.length) % ids.length]
          : e.key === 'Home' ? ids[0]
            : e.key === 'End' ? ids[ids.length - 1] : null;
      if (!to) return;
      e.preventDefault();
      select(to, { focus: true });
    });
    it.panel.addEventListener(REVEAL_EVENT, () => {
      if (current !== it.id) select(it.id);
    });
    tabs.set(it.id, { tab, panel: it.panel });
    strip.append(tab);
  }
  const saved = prefs.get(`tabs.${key}`, null);
  select(tabs.has(saved) ? saved : ids[0]);
  return { strip, select: (id) => select(id), selected: () => current };
}
