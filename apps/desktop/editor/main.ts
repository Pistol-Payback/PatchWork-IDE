// Code tabs: Nif Kit's shared text editor (vendor/shared-text-editor, CodeMirror) hosted in the
// center lane. DOM-only glue (ADR 0004): Rust owns which tabs exist, which is active, saving
// and conflicts; this module keeps one live editor per open tab (undo history and unsaved text
// survive tab switches) and reports dirty state and saves back through Tauri commands.
// Bundled to apps/desktop/dist/editor.js by `npm run build:editor`.
import '@mods-in-exile/text-editor/styles.css';
import { EditorView } from '@codemirror/view';
import {
  bindTextEditorToolbar,
  mountSourceEditor,
  type SourceEditor,
  type SourceLanguage,
} from '@mods-in-exile/text-editor/source';

/** Messages Rust sends in a patch's `@editor` entry (a JSON array). */
type Message =
  | { action: 'open'; id: string; source: string; language: SourceLanguage; readOnly: boolean; draft?: string }
  | { action: 'show'; id: string }
  | { action: 'hide' }
  | { action: 'close'; id: string }
  | { action: 'saved'; id: string }
  | { action: 'reveal'; id: string; line: number };

interface Host {
  /** Invoke a Tauri command and apply the patch it returns. */
  run(cmd: string, args: Record<string, unknown>): Promise<void>;
}

interface Doc {
  pane: HTMLElement;
  editor: SourceEditor;
  /** Text as last loaded or saved; dirty = differs. */
  saved: string;
  /** Text sent with the save in flight. */
  saving: string | null;
  dirty: boolean;
}

const docs = new Map<string, Doc>();
let active: string | null = null;
let root: HTMLElement;
let bar: HTMLElement;
let host: Host;

function setDirty(id: string, doc: Doc, dirty: boolean): void {
  if (doc.dirty === dirty) return;
  doc.dirty = dirty;
  void host.run('editor_dirty', { path: id, dirty });
}

function save(id: string): void {
  const doc = docs.get(id);
  if (!doc) return;
  doc.saving = doc.editor.getSource();
  void host.run('save_file', { path: id, source: doc.saving });
}

function position(line: number, column: number): void {
  const el = document.getElementById('editor-pos');
  if (el) el.textContent = `Ln ${line}, Col ${column}`;
}

function open(m: Extract<Message, { action: 'open' }>): void {
  if (docs.has(m.id)) return;
  const pane = document.createElement('div');
  pane.className = 'editor-pane';
  pane.hidden = true;
  root.append(pane);
  const doc: Doc = { pane, saved: m.source, saving: null, dirty: false, editor: null as unknown as SourceEditor };
  // A draft carried from another window (tab tear-out) opens unsaved over the file's text.
  const source = m.draft ?? m.source;
  doc.editor = mountSourceEditor({
    host: pane,
    documentId: m.id,
    source,
    language: m.language,
    readOnly: m.readOnly,
    onChange: (source) => setDirty(m.id, doc, source !== doc.saved),
    onSave: () => { if (!m.readOnly) save(m.id); },
    onStatus: (s) => { if (active === m.id) position(s.line, s.column); },
  });
  docs.set(m.id, doc);
  if (source !== m.source) setDirty(m.id, doc, true);
}

function show(id: string | null): void {
  active = id;
  for (const [key, doc] of docs) doc.pane.hidden = key !== id;
  const doc = id ? docs.get(id) : undefined;
  if (doc) {
    doc.editor.focus();
    const sel = doc.editor.getSelection();
    const before = doc.editor.getSource().slice(0, sel.head);
    const lines = before.split('\n');
    position(lines.length, lines[lines.length - 1].length + 1);
  }
}

/** Put the cursor on a 1-based line and scroll it to the middle (View Definition). The shared
 *  editor has no such call yet, so reach its CodeMirror view through the DOM it mounted. */
function reveal(id: string, line: number): void {
  const doc = docs.get(id);
  const dom = doc?.pane.querySelector('.mie-editor-host')?.shadowRoot?.querySelector('.cm-editor');
  const view = dom instanceof HTMLElement ? EditorView.findFromDOM(dom) : null;
  if (!view) return;
  const target = view.state.doc.line(Math.min(Math.max(1, line), view.state.doc.lines));
  view.dispatch({ selection: { anchor: target.from }, effects: EditorView.scrollIntoView(target.from, { y: 'center' }) });
  view.focus();
}

/** Apply the `@editor` messages of one patch, in order. */
export function apply(messages: Message[]): void {
  for (const m of messages) {
    switch (m.action) {
      case 'open': open(m); break;
      case 'show': show(m.id); break;
      case 'hide': show(null); break;
      case 'reveal': reveal(m.id, m.line); break;
      case 'close': {
        const doc = docs.get(m.id);
        doc?.editor.destroy();
        doc?.pane.remove();
        docs.delete(m.id);
        if (active === m.id) active = null;
        break;
      }
      case 'saved': {
        const doc = docs.get(m.id);
        if (!doc) break;
        if (doc.saving !== null) doc.saved = doc.saving;
        doc.saving = null;
        // Edits made while the save was in flight keep the tab dirty.
        doc.dirty = false;
        setDirty(m.id, doc, doc.editor.getSource() !== doc.saved);
        break;
      }
    }
  }
}

/** `editorRoot` holds one pane per tab; `editorBar` holds Rust's Find/Undo/Redo/Save buttons. */
export function init(editorRoot: HTMLElement, editorBar: HTMLElement, h: Host): void {
  root = editorRoot;
  bar = editorBar;
  host = h;
  bindTextEditorToolbar(bar, () => (active ? docs.get(active)?.editor ?? null : null));
  bar.addEventListener('click', (e) => {
    const target = e.target instanceof Element ? e.target.closest('[data-editor-save]') : null;
    if (target && active) {
      e.preventDefault();
      save(active);
    }
  });
}

/** The unsaved text of a tab, or null when it has none (carried by a tab tear-out). */
export function draftOf(id: string): string | null {
  const doc = docs.get(id);
  return doc && doc.dirty ? doc.editor.getSource() : null;
}

/** For tests and the self-test: the active editor's text. */
export function activeSource(): string | null {
  return active ? docs.get(active)?.editor.getSource() ?? null : null;
}
