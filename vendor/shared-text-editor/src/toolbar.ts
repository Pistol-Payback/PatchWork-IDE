import type { SourceEditor } from './types.js';

export type TextToolbarEditor = Pick<SourceEditor, 'find' | 'undo' | 'redo' | 'focus'>;

/** Host-owned buttons and theme, shared focus and command dispatch. No persistence commands. */
export function bindTextEditorToolbar(
  root: HTMLElement,
  getEditor: () => TextToolbarEditor | null,
): () => void {
  const click = (event: MouseEvent): void => {
    const target = event.target;
    if (!(target instanceof Element)) return;
    const button = target.closest<HTMLButtonElement>('button[data-text-editor-command]');
    if (!button || !root.contains(button) || button.disabled) return;
    const command = button.dataset.textEditorCommand;
    if (command !== 'find' && command !== 'undo' && command !== 'redo') return;
    const editor = getEditor();
    if (!editor) return;
    event.preventDefault();
    event.stopPropagation();
    editor[command]();
    if (command !== 'find') editor.focus();
  };
  root.addEventListener('click', click);
  return () => root.removeEventListener('click', click);
}
