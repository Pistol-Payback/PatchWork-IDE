import { Editor, type EditorOptions } from '@tiptap/core';

export type { Editor, EditorOptions } from '@tiptap/core';

/**
 * Generic Tiptap mount. Adds no extensions, content, or product hooks: the caller supplies
 * `element`, `extensions`, and `content`, and owns `editor.destroy()`.
 */
export function mountRichTextEditor(options: Partial<EditorOptions>): Editor {
  return new Editor(options);
}
