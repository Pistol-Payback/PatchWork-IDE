// Thin DOM glue (ADR 0004). Rust owns state and generates every fragment; this file only:
//  - swaps patches ({elementId: html}, or `@fragment`: {id, html}) into the page,
//  - turns clicks on [data-cmd] / input on [data-input-cmd] into Tauri commands,
//  - reports the render lane's rectangle so the native render window can follow it,
//  - hands `@editor` messages to the code-tab editor (editor.js, Nif Kit's shared editor).
'use strict';
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

function apply(patch) {
  for (const [id, html] of Object.entries(patch || {})) {
    if (id === '@tab') { document.body.dataset.tab = html; continue; }
    if (id === '@center') { document.body.dataset.center = html; continue; }
    if (id === '@editor' || id === '@reveal') continue;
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
  const sel = document.querySelector('#tree .tree-row.selected');
  if (sel) sel.scrollIntoView({ block: 'nearest' });
  reportRegion();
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

document.addEventListener('click', (e) => {
  if (suppressClick) { suppressClick = false; e.preventDefault(); e.stopPropagation(); return; }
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
  if (toggle) document.getElementById(toggle.dataset.toggle).classList.toggle('hidden');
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
