/** Shared, dependency-free contracts for @mods-in-exile/text-editor. Safe to import from the `./types` subpath. */
export type SourceLanguage = 'html' | 'nks' | 'json' | 'plain';
export type DiagnosticSeverity = 'error' | 'warning' | 'info';

export interface EditorDiagnostic {
  message: string;
  severity: DiagnosticSeverity;
  /** 1-based; defaults to 1 and is clamped to the document. */
  line?: number;
  /** 1-based UTF-16 column; omitted marks the whole line. */
  column?: number;
}

/** `column` is 1-based in UTF-16 code units. */
export interface EditorStatus {
  line: number;
  column: number;
  revision: number;
}

/** Main selection as UTF-16 offsets into getSource(), preserving serialized line endings. */
export interface EditorSelection {
  anchor: number;
  head: number;
}

/** Where, and for which document, an editor is mounted. */
export interface EditorHostIdentity {
  host: HTMLElement;
  documentId: string;
}

/** Lifecycle shared by every editor surface. `destroy` is idempotent and leaves `host` itself untouched. */
export interface EditorLifecycle {
  focus(): void;
  destroy(): void;
}

export interface SourceEditorOptions extends EditorHostIdentity {
  source: string;
  language: SourceLanguage;
  readOnly?: boolean;
  /** UTF-8 limit on the serialized source. Growth past it is rejected; shrinking edits and selection always pass. */
  maxBytes?: number;
  onChange?: (source: string, revision: number) => void;
  onSave?: () => void;
  onStatus?: (status: EditorStatus) => void;
  onSelection?: (selection: EditorSelection) => void;
}

export interface SourceEditor extends EditorLifecycle {
  getSource(): string;
  getSelection(): EditorSelection;
  setSource(source: string): void;
  setReadOnly(value: boolean): void;
  setDiagnostics(items: readonly EditorDiagnostic[]): void;
  find(): void;
  undo(): boolean;
  redo(): boolean;
}

/** One text replacement in pre-change UTF-16 offsets. */
export interface EditorChange {
  from: number;
  to: number;
  insert: string;
}

/** Reserved for future collaboration adapters (CRDT/OT stays in the host). Not wired in this version. */
export interface EditorCollaborationHooks {
  onLocalChanges?: (changes: readonly EditorChange[], revision: number) => void;
}
