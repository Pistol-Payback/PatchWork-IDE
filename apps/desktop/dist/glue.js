// Thin DOM glue (ADR 0004). Rust owns state and generates every fragment; this file only:
//  - swaps patches ({elementId: html}, or `@fragment`: {id, html}) into the page,
//  - turns clicks on [data-cmd] / input on [data-input-cmd] into Tauri commands,
//  - reports the render lane's rectangle so the native render window can follow it,
//  - hands `@editor` messages to the code-tab editor (editor.js, Nif Kit's shared editor).
'use strict';
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

// The tree row last brought into view (its block id).
let shownSel = null;
function apply(patch) {
  for (const [id, html] of Object.entries(patch || {})) {
    if (id === '@tab') { document.body.dataset.tab = html; continue; }
    if (id === '@center') { document.body.dataset.center = html; continue; }
    if (id === '@editor' || id === '@reveal') continue;
    // A context menu Rust built for a right-click (empty: close it).
    if (id === '@menu') { const m = JSON.parse(html); if (m.html) showMenu(m); else { closeMenu(); closeWarnings(); } continue; }
    // One element by id (e.g. a Connections group's rows while its filter keeps focus).
    if (id === '@fragment') {
      const f = JSON.parse(html);
      const target = document.getElementById(f.id);
      if (target) target.innerHTML = f.html;
      continue;
    }
    const el = document.getElementById(id);
    if (el && el !== document.activeElement) el.innerHTML = html;
  }
  // After the bar is in place: editor messages may focus an editor and show its position.
  if (patch && patch['@editor']) PatchWorkEditor.apply(JSON.parse(patch['@editor']));
  // View Definition: scroll the revealed file into view in the Explorer.
  if (patch && patch['@reveal']) {
    const row = document.querySelector('#left .ex-row.active');
    if (row) row.scrollIntoView({ block: 'center' });
  }
  // Bring the selected row into view only when the selection changes, so other updates (the
  // activity line, a hover) never pull the tree back while the user scrolls it.
  const sel = document.querySelector('#tree .tree-row.selected');
  const selId = sel ? sel.dataset.id : null;
  if (sel && selId !== shownSel) sel.scrollIntoView({ block: 'nearest' });
  shownSel = selId;
  reportRegion();
  syncWarningsHole();
}

// A command still running after 150 ms shows the header's activity line (Nif Kit: work in
// flight is always visible); presentation only, Rust's own background work reports itself.
let pending = 0;
function run(cmd, args) {
  pending += 1;
  const slow = setTimeout(() => { if (pending > 0) document.body.dataset.busy = '1'; }, 150);
  return invoke(cmd, args || {}).then(apply).catch((e) => {
    const s = document.getElementById('status');
    if (s) s.textContent = String(e);
  }).finally(() => {
    clearTimeout(slow);
    pending -= 1;
    if (pending === 0) delete document.body.dataset.busy;
  });
}

// Document tabs, as in Nif Kit's rail: past 6 px a drag shows a ghost; dropping on another tab
// reorders, dropping outside the window opens the tab in a new PatchWork window at the drop
// point (with its unsaved text). Escape, a cancelled pointer or a drop elsewhere inside cancels.
let tabDrag = null;
let suppressClick = false;
function endTabDrag() {
  if (tabDrag && tabDrag.ghost) tabDrag.ghost.remove();
  tabDrag = null;
}
document.addEventListener('pointerdown', (e) => {
  const tab = e.target.closest('#doc-tabs [data-tab-path]');
  if (!tab || e.button !== 0 || e.ctrlKey || e.shiftKey || e.altKey || e.metaKey) return;
  if (e.target.closest('.doc-close')) return;
  tabDrag = { tab, path: tab.dataset.tabPath || null, x: e.clientX, y: e.clientY, id: e.pointerId, ghost: null };
});
document.addEventListener('pointermove', (e) => {
  if (!tabDrag) return;
  if (!tabDrag.ghost) {
    if (Math.hypot(e.clientX - tabDrag.x, e.clientY - tabDrag.y) < 6) return;
    try { tabDrag.tab.setPointerCapture(tabDrag.id); } catch (_) { /* released already */ }
    const g = document.createElement('div');
    g.className = 'tab-ghost';
    g.textContent = (tabDrag.tab.querySelector('.doc-name') || tabDrag.tab).textContent;
    document.body.append(g);
    tabDrag.ghost = g;
  }
  tabDrag.ghost.style.left = `${e.clientX + 10}px`;
  tabDrag.ghost.style.top = `${e.clientY + 10}px`;
});
document.addEventListener('pointerup', (e) => {
  const d = tabDrag;
  if (!d) return;
  endTabDrag();
  if (!d.ghost) return;
  suppressClick = true;
  const inside = e.clientX >= 0 && e.clientY >= 0 && e.clientX < window.innerWidth && e.clientY < window.innerHeight;
  if (!inside) {
    const draft = d.path && window.PatchWorkEditor ? PatchWorkEditor.draftOf(d.path) : null;
    run('tear_out', {
      path: d.path,
      draft,
      x: Math.round(e.screenX * window.devicePixelRatio),
      y: Math.round(e.screenY * window.devicePixelRatio),
    });
    return;
  }
  const over = document.elementFromPoint(e.clientX, e.clientY);
  const target = over && over.closest('#doc-tabs [data-tab-path]');
  if (d.path && target && target !== d.tab) run('reorder_tab', { from: d.path, to: target.dataset.tabPath || null });
});
document.addEventListener('pointercancel', endTabDrag);
document.addEventListener('keydown', (e) => { if (e.key === 'Escape' && tabDrag) { suppressClick = !!tabDrag.ghost; endTabDrag(); } });

// The native render window sits above the page, so a page overlay that covers it (the context
// menu, the Warnings panel) gets a hole cut in that window where it sits: one per overlay key,
// sent together whenever one changes.
const holes = new Map();
function setHole(key, el) {
  const before = JSON.stringify([...holes.values()]);
  holes.delete(key);
  if (el && document.body.dataset.center === 'render') {
    const r = host.getBoundingClientRect();
    const b = el.getBoundingClientRect();
    const x0 = Math.max(b.left, r.left), y0 = Math.max(b.top, r.top);
    const x1 = Math.min(b.right, r.right), y1 = Math.min(b.bottom, r.bottom);
    if (x1 > x0 && y1 > y0) holes.set(key, [x0 - r.left, y0 - r.top, x1 - x0, y1 - y0]);
  }
  const rects = [...holes.values()];
  if (JSON.stringify(rects) !== before) invoke('render_holes', { rects });
}

// Context menu (Nif Kit contextMenu.ts): Rust decides what it offers; this places it at the
// pointer, moves focus with the arrow keys, and closes it on a choice, Escape, Tab, a press
// elsewhere, scrolling, resizing or blur.
let menu = null;
function closeMenu() {
  if (!menu) return;
  menu.remove();
  menu = null;
  setHole('menu', null);
}
function showMenu(m) {
  closeMenu();
  const wrap = document.createElement('div');
  wrap.className = 'context-menu-host';
  wrap.innerHTML = m.html;
  document.body.append(wrap);
  menu = wrap;
  const r = host.getBoundingClientRect();
  let x = m.x, y = m.y;
  if (m.space === 'render') { x = r.left + m.x / devicePixelRatio; y = r.top + m.y / devicePixelRatio; }
  const b = wrap.getBoundingClientRect();
  x = Math.max(4, Math.min(x, innerWidth - b.width - 4));
  y = Math.max(4, Math.min(y, innerHeight - b.height - 4));
  wrap.style.left = `${x}px`;
  wrap.style.top = `${y}px`;
  setHole('menu', wrap);
  const first = wrap.querySelector('.menu-item');
  if (first) first.focus({ preventScroll: true });
}
document.addEventListener('contextmenu', (e) => {
  const t = e.target.closest('[data-menu]');
  if (!t) return;
  e.preventDefault();
  run('context_menu', { target: JSON.parse(t.dataset.menu), x: e.clientX, y: e.clientY });
});
document.addEventListener('pointerdown', (e) => {
  if (menu && !menu.contains(e.target)) closeMenu();
}, true);
document.addEventListener('keydown', (e) => {
  if (!menu) return;
  const items = [...menu.querySelectorAll('.menu-item')];
  const at = items.indexOf(document.activeElement);
  if (e.key === 'Escape' || e.key === 'Tab') { e.preventDefault(); closeMenu(); return; }
  const next = e.key === 'ArrowDown' ? (at + 1) % items.length
    : e.key === 'ArrowUp' ? (at - 1 + items.length) % items.length
    : e.key === 'Home' ? 0 : e.key === 'End' ? items.length - 1 : -1;
  if (next >= 0 && items.length) { e.preventDefault(); items[next].focus(); }
}, true);
document.addEventListener('scroll', (e) => { if (menu && !menu.contains(e.target)) closeMenu(); }, true);
window.addEventListener('resize', closeMenu);
window.addEventListener('blur', closeMenu);

document.addEventListener('click', (e) => {
  if (suppressClick) { suppressClick = false; e.preventDefault(); e.stopPropagation(); return; }
  // A menu choice runs, then the menu closes.
  const copy = e.target.closest('[data-copy]');
  if (copy) { navigator.clipboard.writeText(copy.dataset.copy); closeMenu(); return; }
  if (menu && menu.contains(e.target)) setTimeout(closeMenu, 0);
  const t = e.target.closest('[data-cmd]');
  if (t && !t.disabled) {
    e.preventDefault();
    const args = JSON.parse(t.dataset.args || '{}');
    // Nif Kit multi-selection: Ctrl/Cmd-click adds or removes a block.
    if (t.dataset.cmd === 'select_block' && (e.ctrlKey || e.metaKey)) args.ctrl = true;
    run(t.dataset.cmd, args);
    return;
  }
  const toggle = e.target.closest('[data-toggle]');
  if (toggle) {
    const open = document.getElementById(toggle.dataset.toggle).classList.toggle('hidden') === false;
    toggle.setAttribute('aria-expanded', String(open));
    syncWarningsHole();
  }
});

// The Warnings dropdown (Nif Kit notifications.ts) closes on a press outside it or Escape. While
// open it keeps its hole in the render window matched to its size.
function warningsPanel() {
  const panel = document.getElementById('problems');
  return panel && !panel.classList.contains('hidden') ? panel : null;
}
function syncWarningsHole() { setHole('warnings', warningsPanel()); }
function closeWarnings() {
  const panel = warningsPanel();
  if (!panel) return false;
  panel.classList.add('hidden');
  document.querySelector('.nt-trigger')?.setAttribute('aria-expanded', 'false');
  syncWarningsHole();
  return true;
}
window.addEventListener('resize', syncWarningsHole);
document.addEventListener('pointerdown', (e) => {
  if (!e.target.closest('.nt')) closeWarnings();
}, true);
document.addEventListener('keydown', (e) => {
  if (e.key === 'Escape' && closeWarnings()) {
    e.preventDefault();
    document.querySelector('.nt-trigger')?.focus({ preventScroll: true });
  }
});

let inputTimer;
document.addEventListener('input', (e) => {
  const t = e.target.closest('[data-input-cmd]');
  if (!t) return;
  clearTimeout(inputTimer);
  const args = JSON.parse(t.dataset.args || '{}');
  inputTimer = setTimeout(() => run(t.dataset.inputCmd, { ...args, query: t.value }), 80);
});

const host = document.getElementById('render');
let lastRegion = '';
let lastRail = '';
function reportRail() {
  const rail = document.getElementById('doc-tabs');
  if (!rail) return;
  const r = rail.getBoundingClientRect();
  const key = [r.x, r.y, r.width, r.height].join(',');
  if (key === lastRail) return;
  lastRail = key;
  invoke('rail_region', { x: r.x, y: r.y, w: r.width, h: r.height });
}
function reportRegion() {
  reportRail();
  const r = host.getBoundingClientRect();
  const key = [r.x, r.y, r.width, r.height].join(',');
  if (key === lastRegion) return;
  lastRegion = key;
  invoke('region', { x: r.x, y: r.y, w: r.width, h: r.height });
}
new ResizeObserver(reportRegion).observe(host);
window.addEventListener('resize', reportRegion);

PatchWorkEditor.init(document.getElementById('editor-root'), document.getElementById('editor-bar'), { run });

listen('patch', (e) => apply(e.payload));
run('ui_init');
