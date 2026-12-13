// Lens packs panel: the installed lens packs with their version, author, lens count, folder, and license line, opened from the library's Packs button (docs/PACKS.md).
// Rows come from GET /api/packs (InstalledPack::to_json of engine/lensed-library); a pack's readme comes from GET /api/packs/readme.
// Install runs the library's pack chooser; Remove shows only on a pack in the user lens folder that is in use, and a pack in a studio folder shows "read only".
// Open folder opens the user folder's packs/ in the file manager, in the desktop app only.

import { h } from '../ui/dom.js';
import { sidecar } from '../io/sidecar.js';
import { isNative, showPacksFolder } from '../io/native.js';

// The name each folder kind shows under.
const ROOT_LABELS = { builtin: 'built in', studio: 'studio folder', user: 'user folder' };

// Creates the panel; choose() runs the pack chooser and install, remove(pack) asks and removes a pack of GET /api/packs, status(text, isError) writes the status line.
// Returns {el, open(anchor), close(), isOpen(), refresh()}.
export function createPacksPanel({ choose, remove, status = () => {} }) {
  const installBtn = h('button', { type: 'button', class: 'lib-mode', doc: 'packs.install', onclick: () => choose() }, 'Install');
  const folderBtn = h('button', {
    type: 'button',
    class: 'lib-mode' + (isNative() ? '' : ' hidden'),
    doc: 'packs.openFolder',
    onclick: async () => {
      try {
        await showPacksFolder();
      } catch (err) {
        status(err.message, true);
      }
    },
  }, 'Open folder');
  const list = h('div', { class: 'pk-list' });
  const roots = h('div', { class: 'pk-roots' });
  const el = h('div', { class: 'packs-panel hidden', role: 'dialog', 'aria-label': 'Lens packs' },
    h('div', { class: 'lib-head pk-head' }, h('span', { class: 'pk-title' }, 'Lens packs'), installBtn, folderBtn),
    list,
    roots,
  );
  document.body.append(el);

  let anchor = null;
  // The readmes shown, by the key of their row (id and folder), so a refresh keeps them open.
  const openReadmes = new Set();
  let loading = null;

  const isOpen = () => !el.classList.contains('hidden');

  // Below the anchor, kept inside the window.
  function place() {
    if (!anchor) return;
    const r = anchor.getBoundingClientRect();
    const left = Math.min(r.right - el.offsetWidth, window.innerWidth - el.offsetWidth - 4);
    el.style.left = `${Math.round(Math.max(4, left))}px`;
    el.style.top = `${Math.round(r.bottom + 2)}px`;
    el.style.maxHeight = `${Math.max(200, window.innerHeight - r.bottom - 12)}px`;
  }

  function open(from) {
    anchor = from || null;
    anchor?.classList.add('on');
    el.classList.remove('hidden');
    place();
    return refresh();
  }

  function close() {
    el.classList.add('hidden');
    anchor?.classList.remove('on');
  }

  // Lists the packs again, keeping the readmes that are open.
  async function refresh() {
    loading = (async () => {
      try {
        render(await sidecar.packs());
      } catch (err) {
        list.textContent = '';
        roots.textContent = '';
        list.append(h('div', { class: 'lib-empty' }, `Lens packs: the listing failed (${err.message}).`));
      }
    })();
    await loading;
    loading = null;
    if (isOpen()) place();
  }

  function render({ packs = [], roots: folders = [] }) {
    list.textContent = '';
    if (!packs.length) list.append(h('div', { class: 'lib-empty' }, 'No lens packs are installed.'));
    for (const p of packs) list.append(row(p));
    roots.textContent = '';
    roots.append(h('div', { class: 'pk-rhead dim' }, 'Folders'));
    for (const r of folders) {
      roots.append(h('div', { class: 'pk-root' }, h('span', { class: 'dim' }, ROOT_LABELS[r.kind] || r.kind), h('span', { class: 'pk-path', title: r.path }, r.path)));
    }
  }

  function row(p) {
    const key = `${p.id}\n${p.rootPath}`;
    const tags = [h('span', { class: 'lib-tag', title: p.rootPath }, ROOT_LABELS[p.root] || p.root)];
    if (p.shadowed) tags.push(h('span', { class: 'lib-tag warn', doc: 'packs.shadowed' }, 'shadowed'));
    if (p.error) tags.push(h('span', { class: 'lib-tag warn', title: p.error }, 'unusable'));
    const readme = h('pre', { class: 'pk-readme hidden' });
    const readmeBtn = h('button', { type: 'button', class: 'lib-mode', doc: 'packs.readme', onclick: () => toggleReadme() }, 'Readme');
    const actions = [readmeBtn];
    if (p.root === 'user' && !p.shadowed) {
      actions.push(h('button', { type: 'button', class: 'lib-mode lib-remove', doc: 'packs.remove', onclick: () => remove(p) }, 'Remove'));
    } else if (p.root === 'studio') {
      actions.push(h('span', { class: 'pk-note dim', doc: 'packs.readOnly' }, 'read only'));
    }
    const lenses = typeof p.lenses === 'number' ? `${p.lenses} ${p.lenses === 1 ? 'lens' : 'lenses'}` : '';
    const item = h('div', { class: 'pk-row' + (p.shadowed || p.error ? ' off' : '') },
      h('div', { class: 'pk-line' },
        h('span', { class: 'pk-name' }, p.name || p.id),
        h('span', { class: 'num' }, p.version || ''),
        h('span', { class: 'dim pk-author' }, p.author || ''),
        h('span', { class: 'num dim' }, lenses),
        tags,
        h('span', { class: 'pk-actions' }, actions),
      ),
      p.licenseLine ? h('div', { class: 'pk-license dim' }, p.licenseLine) : '',
      readme,
    );
    item.dataset.pack = p.id;
    item.dataset.root = p.root;

    async function toggleReadme(show = !openReadmes.has(key)) {
      if (!show) {
        openReadmes.delete(key);
        readme.classList.add('hidden');
        readmeBtn.classList.remove('on');
        return;
      }
      openReadmes.add(key);
      readmeBtn.classList.add('on');
      readme.classList.remove('hidden');
      readme.textContent = 'Reading the readme';
      try {
        readme.textContent = (await sidecar.packReadme(p.id, p.rootPath)).text;
      } catch (err) {
        readme.textContent = err.message;
      }
    }
    if (openReadmes.has(key)) toggleReadme(true);
    return item;
  }

  // Clicks outside the panel and its anchor close it, and Escape closes it before anything under it.
  document.addEventListener('pointerdown', (e) => {
    if (isOpen() && !el.contains(e.target) && !anchor?.contains(e.target)) close();
  });
  window.addEventListener('keydown', (e) => {
    if (e.key !== 'Escape' || !isOpen()) return;
    e.stopPropagation();
    e.preventDefault();
    close();
  }, true);
  window.addEventListener('resize', () => { if (isOpen()) place(); });

  return { el, open, close, isOpen, refresh, loading: () => loading };
}
