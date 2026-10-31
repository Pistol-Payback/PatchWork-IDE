import { Compartment, EditorState, Prec, type Extension, type Text } from '@codemirror/state';
import { EditorView, drawSelection, highlightSpecialChars, keymap, lineNumbers, type KeyBinding } from '@codemirror/view';
import { defaultKeymap, history, redo as redoCommand, undo as undoCommand } from '@codemirror/commands';
import { StreamLanguage, syntaxHighlighting } from '@codemirror/language';
import { openSearchPanel, search, searchKeymap } from '@codemirror/search';
import { setDiagnostics as setLintDiagnostics, type Diagnostic } from '@codemirror/lint';
import { html } from '@codemirror/lang-html';
import { classHighlighter } from '@lezer/highlight';
import type { EditorDiagnostic, SourceEditor, SourceEditorOptions, SourceLanguage } from './types.js';

export type { EditorDiagnostic, EditorStatus, EditorSelection, SourceEditor, SourceEditorOptions, SourceLanguage } from './types.js';
export { bindTextEditorToolbar, type TextToolbarEditor } from './toolbar.js';

type Eol = '\n' | '\r\n';

/** Detect uniform separators. Mixed files use LF splitting and retain literal CR bytes. */
export function detectEol(source: string): { eol: Eol; mixed: boolean } {
  let crlf = 0;
  let lf = 0;
  let cr = 0;
  for (let i = 0; i < source.length; i++) {
    const code = source.charCodeAt(i);
    if (code === 13) {
      if (source.charCodeAt(i + 1) === 10) {
        crlf++;
        i++;
      } else cr++;
    } else if (code === 10) lf++;
  }
  return { eol: crlf > 0 && lf == 0 && cr == 0 ? '\r\n' : '\n', mixed: cr > 0 || (crlf > 0 && lf > 0) };
}

/** Exact UTF-8 byte length; lone surrogates count as U+FFFD (3 bytes), matching TextEncoder. */
export function utf8Length(text: string): number {
  let bytes = 0;
  for (let i = 0; i < text.length; i++) {
    const code = text.charCodeAt(i);
    if (code < 0x80) bytes += 1;
    else if (code < 0x800) bytes += 2;
    else if (code >= 0xd800 && code < 0xdc00 && (text.charCodeAt(i + 1) & 0xfc00) === 0xdc00) {
      bytes += 4;
      i++;
    } else bytes += 3;
  }
  return bytes;
}

function docBytes(doc: Text, eol: Eol): number {
  let bytes = 0;
  for (const it = doc.iter(); !it.next().done; ) bytes += it.lineBreak ? eol.length : utf8Length(it.value);
  return bytes;
}

/** Presentation-only NKS highlighting; not a parser. Rust remains the syntax authority. */
const NKS_KEYWORDS = new Set(['name', 'input', 'scope', 'for', 'where', 'this', 'if', 'else', 'endif', 'loop', 'end']);
const NKS_TYPES = new Set(['string', 'int', 'float', 'bool', 'block', 'file', 'array']);

const nks = StreamLanguage.define({
  name: 'nks',
  token(stream) {
    if (stream.eatSpace()) return null;
    if (stream.match('#') || stream.match('//')) {
      stream.skipToEnd();
      return 'comment';
    }
    const quote = stream.peek();
    if (quote === '"' || quote === '\'') {
      stream.next();
      let escaped = false;
      for (let ch = stream.next(); ch; ch = stream.next()) {
        if (ch === quote && !escaped) break;
        escaped = !escaped && ch === '\\';
      }
      return 'string';
    }
    if (stream.match(/^\d+(?:\.\d+)?/)) return 'number';
    if (stream.match(/^[\p{L}_][\p{L}\p{N}_]*/u)) {
      const word = stream.current().toLowerCase();
      if (word === 'true' || word === 'false') return 'bool';
      if (NKS_TYPES.has(word)) return 'typeName';
      return NKS_KEYWORDS.has(word) ? 'keyword' : null;
    }
    stream.next();
    return null;
  },
  languageData: { commentTokens: { line: '#' } },
});

/** Presentation-only JSON highlighting: property keys, strings, numbers and literals. */
const json = StreamLanguage.define({
  name: 'json',
  token(stream) {
    if (stream.eatSpace()) return null;
    if (stream.peek() === '"') {
      stream.next();
      let escaped = false;
      for (let ch = stream.next(); ch; ch = stream.next()) {
        if (ch === '"' && !escaped) break;
        escaped = !escaped && ch === '\\';
      }
      // A string followed by a colon is a property name.
      return stream.match(/^\s*:/, false) ? 'propertyName' : 'string';
    }
    if (stream.match(/^-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?/)) return 'number';
    if (stream.match(/^(?:true|false)\b/)) return 'bool';
    if (stream.match(/^null\b/)) return 'atom';
    stream.next();
    return null;
  },
});

const languageExtension = (language: SourceLanguage): Extension =>
  language === 'html' ? html() : language === 'nks' ? nks : language === 'json' ? json : [];

const severityRules: Record<string, Record<string, string>> = Object.fromEntries(
  ['error', 'warning', 'info'].flatMap((s) => [
    [`.cm-lintRange-${s}`, { backgroundImage: 'none', textDecoration: `underline wavy var(--mie-editor-${s})` }],
    [`.cm-lintPoint-${s}:after`, { borderBottomColor: `var(--mie-editor-${s})` }],
    [`.cm-diagnostic-${s}`, { borderLeftColor: `var(--mie-editor-${s})` }],
  ]),
);

/** Semantic variables only; fallbacks live in styles.css. */
const sourceTheme = EditorView.theme({
  '&': { height: '100%', backgroundColor: 'var(--mie-editor-bg)', color: 'var(--mie-editor-fg)' },
  '&.cm-focused': { outline: '2px solid var(--mie-editor-focus)', outlineOffset: '-2px' },
  '.cm-scroller': { fontFamily: 'var(--mie-editor-font)' },
  '.cm-content': { caretColor: 'var(--mie-editor-caret)' },
  '.cm-cursor, .cm-dropCursor': { borderLeftColor: 'var(--mie-editor-caret)' },
  '&.cm-focused > .cm-scroller > .cm-selectionLayer .cm-selectionBackground, .cm-selectionBackground, .cm-content ::selection': {
    backgroundColor: 'var(--mie-editor-selection)',
  },
  '.cm-gutters': { backgroundColor: 'var(--mie-editor-gutter-bg)', color: 'var(--mie-editor-gutter-fg)', border: 'none' },
  '.cm-panels': { backgroundColor: 'var(--mie-editor-panel-bg)', color: 'var(--mie-editor-fg)' },
  '.cm-searchMatch': { backgroundColor: 'var(--mie-editor-match)' },
  '.cm-specialChar': { color: 'var(--mie-editor-invalid)' },
  '.tok-keyword': { color: 'var(--mie-editor-keyword)' },
  '.tok-string': { color: 'var(--mie-editor-string)' },
  '.tok-number, .tok-bool, .tok-atom': { color: 'var(--mie-editor-number)' },
  '.tok-comment': { color: 'var(--mie-editor-comment)', fontStyle: 'italic' },
  '.tok-typeName': { color: 'var(--mie-editor-tag)' },
  '.tok-propertyName': { color: 'var(--mie-editor-attribute)' },
  ...severityRules,
});

/** Consume editor-scoped shortcuts (even when read-only) so document-level handlers never see them. */
const scoped = (command: (view: EditorView) => unknown): Omit<KeyBinding, 'key'> => ({
  run: (view) => {
    command(view);
    return true;
  },
  preventDefault: true,
  stopPropagation: true,
});

function toDiagnostic(doc: Text, item: EditorDiagnostic): Diagnostic {
  const clamp = (value: number | undefined, max: number): number =>
    value !== undefined && Number.isFinite(value) ? Math.min(Math.max(Math.trunc(value), 1), max) : 1;
  const line = doc.line(clamp(item.line, doc.lines));
  const from = item.column === undefined ? line.from : line.from + clamp(item.column, line.length + 1) - 1;
  return { from, to: item.column === undefined ? line.to : from, severity: item.severity, message: item.message };
}

export function mountSourceEditor(options: SourceEditorOptions): SourceEditor {
  const { host, documentId, language, maxBytes, onChange, onSave, onStatus } = options;
  const readOnlyConfig = new Compartment();
  let readOnly = options.readOnly ?? false;
  let eol: Eol = '\n';
  let mixed = false;
  let revision = 0;
  let hostDiagnostics: readonly EditorDiagnostic[] = [];
  let destroyed = false;

  const serialize = (doc: Text): string => doc.sliceString(0, doc.length, eol);
  const readOnlyExtension = (value: boolean): Extension => [
    EditorState.readOnly.of(value),
    EditorView.contentAttributes.of({ 'aria-readonly': String(value) }),
  ];
  const emitStatus = (state: EditorState): void => {
    const head = state.selection.main.head;
    const line = state.doc.lineAt(head);
    onStatus?.({ line: line.number, column: head - line.from + 1, revision });
    options.onSelection?.(selection(state));
  };
  const selection = (state: EditorState) => {
    const offset = (position: number) => position + (eol.length - 1) * (state.doc.lineAt(position).number - 1);
    return { anchor: offset(state.selection.main.anchor), head: offset(state.selection.main.head) };
  };
  // Selection-only and shrinking transactions always pass; growth past maxBytes is dropped whole.
  const sizeLimit = EditorState.transactionFilter.of((tr) => {
    if (maxBytes === undefined || !tr.docChanged) return tr;
    const next = docBytes(tr.newDoc, eol);
    return next <= maxBytes || next <= docBytes(tr.startState.doc, eol) ? tr : [];
  });
  const keys = Prec.highest(
    keymap.of([
      { key: 'Mod-s', ...scoped(() => onSave?.()) },
      { key: 'Mod-z', ...scoped(view => !readOnly && undoCommand(view)) },
      { key: 'Mod-y', ...scoped(view => !readOnly && redoCommand(view)) },
      { key: 'Mod-Shift-z', ...scoped(view => !readOnly && redoCommand(view)) },
      { key: 'Mod-f', ...scoped(openSearchPanel) },
    ]),
  );

  const createState = (source: string): EditorState => {
    ({ eol, mixed } = detectEol(source));
    return EditorState.create({
      doc: source,
      extensions: [
        EditorState.lineSeparator.of(eol),
        lineNumbers(),
        highlightSpecialChars(),
        drawSelection(),
        history(),
        search({ top: true }),
        keys,
        keymap.of([...searchKeymap, ...defaultKeymap]),
        languageExtension(language),
        syntaxHighlighting(classHighlighter),
        readOnlyConfig.of(readOnlyExtension(readOnly)),
        sizeLimit,
        sourceTheme,
        EditorView.editorAttributes.of({ class: 'mie-source-editor', 'data-document-id': documentId }),
        EditorView.contentAttributes.of({ 'aria-label': `Source editor: ${documentId}` }),
        EditorView.scrollMargins.of(() => ({ top: 24, bottom: 24 })),
        EditorView.updateListener.of((update) => {
          if (update.docChanged) {
            revision++;
            onChange?.(serialize(update.state.doc), revision);
          }
          if (update.docChanged || update.selectionSet) emitStatus(update.state);
        }),
      ],
    });
  };

  const container = host.ownerDocument.createElement('div');
  container.className = 'mie-editor-host mie-source-editor';
  host.append(container);
  const shadow = container.attachShadow({ mode: 'open' });
  const view = new EditorView({ state: createState(options.source), parent: shadow, root: shadow });
  const getSource = (): string => serialize(view.state.doc);
  const applyDiagnostics = (): void => {
    const doc = view.state.doc;
    view.dispatch(setLintDiagnostics(view.state, hostDiagnostics.map((item) => toDiagnostic(doc, item))));
  };
  if (mixed) applyDiagnostics();
  emitStatus(view.state);

  return {
    getSource,
    getSelection: () => selection(view.state),
    setSource(source) {
      if (destroyed || source === getSource()) return;
      hostDiagnostics = [];
      view.setState(createState(source));
      revision++;
      if (mixed) applyDiagnostics();
      emitStatus(view.state);
    },
    setReadOnly(value) {
      if (destroyed || value === readOnly) return;
      readOnly = value;
      view.dispatch({ effects: readOnlyConfig.reconfigure(readOnlyExtension(value)) });
    },
    setDiagnostics(items) {
      if (destroyed) return;
      hostDiagnostics = [...items];
      applyDiagnostics();
    },
    focus() {
      if (!destroyed) view.focus();
    },
    find() {
      if (!destroyed) openSearchPanel(view);
    },
    undo: () => !destroyed && !readOnly && undoCommand(view),
    redo: () => !destroyed && !readOnly && redoCommand(view),
    destroy() {
      if (destroyed) return;
      destroyed = true;
      view.destroy();
      container.remove();
    },
  };
}
