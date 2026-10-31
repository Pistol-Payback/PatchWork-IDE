// Thin DOM glue (ADR 0004). Rust owns state and generates every fragment; this file only:
//  - swaps patches ({elementId: html}) into the page,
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

function run(cmd, args) {
  return invoke(cmd, args || {}).then(apply).catch((e) => {
    const s = document.getElementById('status');
    if (s) s.textContent = String(e);
  });
}

document.addEventListener('click', (e) => {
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
  inputTimer = setTimeout(() => run(t.dataset.inputCmd, { query: t.value }), 80);
});

const host = document.getElementById('render');
let lastRegion = '';
function reportRegion() {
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
