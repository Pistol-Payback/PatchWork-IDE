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
    if (id === '@tab') { setTab(html); continue; }
    // The Scripts tab's right lane: Batch Configuration (`form`) or the source (`source`).
    if (id === '@script-pane') { document.body.dataset.scriptPane = html; continue; }
    if (id === '@center') { document.body.dataset.center = html; continue; }
    // The active render plugin's rail (ADR 0017): the ACF rail, or its own.
    if (id === '@rail') { document.body.dataset.rail = html; continue; }
    if (id === '@editor' || id === '@reveal') continue;
    // The bottom panel's pane, and new console rows (Rust keeps the rows; this only appends).
    if (id === '@bottom') { document.body.dataset.bottom = html; continue; }
    if (id === '@console') { consolePatch(JSON.parse(html)); continue; }
    // General settings Rust applies at once: density, the Warnings summary, autosave.
    if (id === '@prefs') { applyPrefs(JSON.parse(html)); continue; }
    // Autosave: the dirty code tabs; send each draft back to be backed up.
    if (id === '@backup') { backUp(JSON.parse(html)); continue; }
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

// Context menu (Nif Kit contextMenu.ts): Rust decides what it offers; this places it at the
// pointer, moves focus with the arrow keys, and closes it on a choice, Escape, Tab, a press
// elsewhere, scrolling, resizing or blur.
let menu = null;
function closeMenu() {
  if (!menu) return;
  menu.remove();
  menu = null;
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
  }
});

// The Warnings dropdown (Nif Kit notifications.ts) closes on a press outside it or Escape.
function closeWarnings() {
  const panel = document.getElementById('problems');
  if (!panel || panel.classList.contains('hidden')) return false;
  panel.classList.add('hidden');
  document.querySelector('[data-toggle="problems"]')?.setAttribute('aria-expanded', 'false');
  return true;
}
document.addEventListener('pointerdown', (e) => {
  if (!e.target.closest('.nt')) closeWarnings();
}, true);
document.addEventListener('keydown', (e) => {
  if (e.key === 'Escape' && closeWarnings()) {
    e.preventDefault();
    document.querySelector('[data-toggle="problems"]')?.focus({ preventScroll: true });
  }
});

// Console: append what Rust sent, drop what fell off the front, follow the end when there.
function consolePatch(c) {
  const log = document.getElementById('console-log');
  if (!log) return;
  const follow = log.scrollTop + log.clientHeight >= log.scrollHeight - 8;
  if (c.reset) log.replaceChildren();
  for (let i = 0; i < c.drop && log.firstElementChild; i++) log.firstElementChild.remove();
  if (c.append) log.insertAdjacentHTML('beforeend', c.append);
  const st = document.getElementById('console-status');
  if (st) st.textContent = c.status || '';
  if (follow || c.reset) log.scrollTop = log.scrollHeight;
}
// The console's input: Enter runs the line, Up/Down walk this window's history.
const consoleHistory = [];
let consoleAt = 0;
document.addEventListener('keydown', (e) => {
  if (e.target.id !== 'console-input') return;
  const input = e.target;
  if (e.key === 'Enter' && input.value.trim()) {
    consoleHistory.push(input.value);
    consoleAt = consoleHistory.length;
    run('console_run', { line: input.value });
    input.value = '';
  } else if (e.key === 'ArrowUp' && consoleAt > 0) {
    input.value = consoleHistory[--consoleAt]; e.preventDefault();
  } else if (e.key === 'ArrowDown' && consoleAt < consoleHistory.length) {
    consoleAt += 1; input.value = consoleHistory[consoleAt] || ''; e.preventDefault();
  }
});
// Ctrl+` brings the console forward and focuses its input (as in VS Code).
document.addEventListener('keydown', (e) => {
  if (e.key === '`' && (e.ctrlKey || e.metaKey)) {
    e.preventDefault();
    run('bottom_tab', { tab: 'console' }).then(() => document.getElementById('console-input')?.focus());
  }
});
// The bottom panel's height: drag its top edge; remembered per viewer (presentation only).
(() => {
  const lane = document.querySelector('.center-lane');
  const grip = document.getElementById('bottom-resize');
  if (!lane || !grip) return;
  const set = (px) => {
    const max = Math.max(80, lane.clientHeight - 140);
    const h = Math.round(Math.min(Math.max(px, 60), max));
    lane.style.setProperty('--bottom-height', h + 'px');
    return h;
  };
  try { const saved = Number(localStorage.getItem('pw.bottomHeight')); if (saved) set(saved); } catch (_) {}
  grip.addEventListener('pointerdown', (e) => {
    e.preventDefault();
    grip.setPointerCapture(e.pointerId);
    document.body.classList.add('resizing-bottom');
    const startY = e.clientY;
    const startH = lane.querySelector('.bottom-panel').getBoundingClientRect().height;
    let h = startH;
    const move = (m) => { h = set(startH + (startY - m.clientY)); };
    const up = () => {
      grip.removeEventListener('pointermove', move);
      document.body.classList.remove('resizing-bottom');
      try { localStorage.setItem('pw.bottomHeight', String(h)); } catch (_) {}
    };
    grip.addEventListener('pointermove', move);
    grip.addEventListener('pointerup', up, { once: true });
    grip.addEventListener('pointercancel', up, { once: true });
  });
})();

let inputTimer;
document.addEventListener('input', (e) => {
  const t = e.target.closest('[data-input-cmd]');
  if (!t) return;
  clearTimeout(inputTimer);
  const args = JSON.parse(t.dataset.args || '{}');
  inputTimer = setTimeout(() => run(t.dataset.inputCmd, { ...args, query: t.value }), 80);
});

// The Scripts tab (Nif Kit's Batch workspace) shows the one shared editor and the console in
// its own lanes: they move there while it is shown and back after, never rebuilt, so open
// editors, their undo history and the console's rows survive. Rust decides what they show.
const homes = new Map();
function borrow(el, into) {
  if (!el || !into) return;
  if (!homes.has(el)) homes.set(el, { parent: el.parentNode, next: el.nextSibling });
  into.append(el);
}
function giveBack(el) {
  const h = el && homes.get(el);
  if (!h) return;
  if (h.next && h.next.parentNode === h.parent) h.parent.insertBefore(el, h.next);
  else h.parent.append(el);
  homes.delete(el);
}
function setTab(tab) {
  document.body.dataset.tab = tab;
  const bar = document.getElementById('editor-bar');
  const root = document.getElementById('editor-root');
  const consolePane = document.querySelector('.console-pane');
  if (tab === 'scripts') {
    const source = document.getElementById('script-source');
    borrow(bar, source);
    borrow(root, source);
    borrow(consolePane, document.getElementById('script-console-slot'));
  } else {
    // Back in reverse order, so each finds the sibling it sat before.
    [consolePane, root, bar].forEach(giveBack);
  }
}

// General settings (Settings → General): Rust decides, this only sets them on the page and
// keeps the autosave timer at the interval Rust sent.
let autosaveTimer = null;
let autosaveMinutes = -1;
function applyPrefs(p) {
  document.body.dataset.density = p.density;
  document.body.dataset.diagnostics = p.diagnostics ? 'on' : 'off';
  if (p.autosaveMinutes === autosaveMinutes) return;
  autosaveMinutes = p.autosaveMinutes;
  clearInterval(autosaveTimer);
  autosaveTimer = autosaveMinutes > 0 ? setInterval(() => run('autosave_due'), autosaveMinutes * 60000) : null;
}
function backUp(paths) {
  for (const path of paths) {
    const source = window.PatchWorkEditor ? PatchWorkEditor.draftOf(path) : null;
    if (typeof source === 'string') run('autosave_write', { path, source });
  }
}

// Reorderable rows ([data-reorder]: the load order). Past 4 px a pressed row drags; dropping
// on another row runs the row's command with its id and the target's index. Pointer events,
// not HTML drag and drop (the window takes file drops). Escape cancels.
let rowDrag = null;
function endRowDrag() {
  if (!rowDrag) return;
  rowDrag.row.classList.remove('dragging');
  document.querySelectorAll('.drop-target').forEach((r) => r.classList.remove('drop-target'));
  rowDrag = null;
}
document.addEventListener('pointerdown', (e) => {
  const row = e.button === 0 && !e.target.closest('button') && e.target.closest('[data-reorder]');
  if (row) rowDrag = { row, x: e.clientX, y: e.clientY, moved: false, over: null };
});
document.addEventListener('pointermove', (e) => {
  if (!rowDrag) return;
  if (!rowDrag.moved && Math.hypot(e.clientX - rowDrag.x, e.clientY - rowDrag.y) < 4) return;
  rowDrag.moved = true;
  rowDrag.row.classList.add('dragging');
  const el = document.elementFromPoint(e.clientX, e.clientY);
  const over = el && el.closest(`[data-reorder="${rowDrag.row.dataset.reorder}"]`);
  if (over !== rowDrag.over) {
    if (rowDrag.over) rowDrag.over.classList.remove('drop-target');
    if (over && over !== rowDrag.row) over.classList.add('drop-target');
    rowDrag.over = over;
  }
});
document.addEventListener('pointerup', () => {
  if (!rowDrag) return;
  const { row, over, moved } = rowDrag;
  endRowDrag();
  if (moved && over && over !== row) {
    // Swallow the click this release makes, and only that one.
    suppressClick = true;
    setTimeout(() => { suppressClick = false; }, 0);
    run(row.dataset.reorder, { id: row.dataset.id, to: Number(over.dataset.index) });
  }
});
document.addEventListener('pointercancel', endRowDrag);
document.addEventListener('keydown', (e) => { if (e.key === 'Escape') endRowDrag(); });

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
  const key = [r.x, r.y, r.width, r.height, devicePixelRatio].join(',');
  if (key === lastRegion) return;
  lastRegion = key;
  invoke('region', { x: r.x, y: r.y, w: r.width, h: r.height, dpr: devicePixelRatio });
}
new ResizeObserver(reportRegion).observe(host);
window.addEventListener('resize', reportRegion);

// Overlay mode (ADR 0015): the graph is drawn by wgpu under this page, which is transparent
// over the render lane. Input over the lane goes to the render thread in lane pixels (physical);
// moves are coalesced to one per frame. Rust hit-tests and decides everything.
function lanePoint(e) {
  const r = host.getBoundingClientRect();
  return { x: (e.clientX - r.left) * devicePixelRatio, y: (e.clientY - r.top) * devicePixelRatio };
}
function renderInput(input) { invoke('render_input', { input }).catch(() => {}); }
let pendingMove = null;
function flushMove() {
  if (pendingMove) renderInput(pendingMove);
  pendingMove = null;
}
host.addEventListener('pointerdown', (e) => {
  if (e.button !== 0) return;
  host.setPointerCapture(e.pointerId);
  host.focus({ preventScroll: true });
  flushMove();
  renderInput({ kind: 'down', ...lanePoint(e), ctrl: e.ctrlKey || e.metaKey });
});
host.addEventListener('pointermove', (e) => {
  if (!pendingMove) requestAnimationFrame(flushMove);
  pendingMove = { kind: 'move', ...lanePoint(e) };
});
host.addEventListener('pointerup', (e) => {
  if (e.button !== 0) return;
  flushMove();
  renderInput({ kind: 'up', ...lanePoint(e), ctrl: e.ctrlKey || e.metaKey });
});
host.addEventListener('pointerleave', () => { pendingMove = null; renderInput({ kind: 'leave' }); });
// A press that ends without a release (Alt-Tab, a popup taking the pointer) must not leave a
// drag running; after a normal release the capture is already gone and this does nothing.
let pressed = false;
host.addEventListener('pointerdown', (e) => { if (e.button === 0) pressed = true; });
host.addEventListener('pointerup', (e) => { if (e.button === 0) pressed = false; });
for (const ev of ['pointercancel', 'lostpointercapture']) {
  host.addEventListener(ev, () => {
    if (!pressed) return;
    pressed = false;
    pendingMove = null;
    renderInput({ kind: 'cancel' });
  });
}
host.addEventListener('dblclick', (e) => renderInput({ kind: 'doubleClick', ...lanePoint(e) }));
host.addEventListener('contextmenu', (e) => {
  e.preventDefault();
  renderInput({ kind: 'context', ...lanePoint(e) });
});
host.addEventListener('wheel', (e) => {
  e.preventDefault();
  // Notches: one per 100 px (or 3 lines) of scroll, positive away from the user.
  const notches = -e.deltaY / (e.deltaMode === 1 ? 3 : 100);
  renderInput({ kind: 'wheel', ...lanePoint(e), notches });
}, { passive: false });
// Keys the graph answers while the lane has focus, as Windows virtual-key codes.
const LANE_KEYS = { Backspace: 0x08, Escape: 0x1b, Home: 0x24, f: 0x46, F: 0x46, r: 0x52, R: 0x52 };
host.addEventListener('keydown', (e) => {
  const code = LANE_KEYS[e.key];
  if (code === undefined || e.ctrlKey || e.altKey || e.metaKey) return;
  e.preventDefault();
  renderInput({ kind: 'key', code });
});

PatchWorkEditor.init(document.getElementById('editor-root'), document.getElementById('editor-bar'), { run });

listen('patch', (e) => apply(e.payload));
run('ui_init');

// Script rows drag between categories: the membership moves, and any others stay (Rust owns it).
document.addEventListener('dragstart', (e) => {
  const row = e.target.closest && e.target.closest('[data-script-ref]');
  if (!row) return;
  e.dataTransfer.setData('application/x-patchwork-script', JSON.stringify({
    reference: row.dataset.scriptRef, from: row.dataset.scriptFrom || null,
  }));
  e.dataTransfer.effectAllowed = 'move';
});
document.addEventListener('dragover', (e) => {
  if (e.target.closest && e.target.closest('[data-script-drop]')) e.preventDefault();
});
document.addEventListener('drop', (e) => {
  const target = e.target.closest && e.target.closest('[data-script-drop]');
  const data = e.dataTransfer.getData('application/x-patchwork-script');
  if (!target || !data) return;
  e.preventDefault();
  const { reference, from } = JSON.parse(data);
  run('script_transfer', { reference, from, category: target.dataset.scriptDrop });
});
