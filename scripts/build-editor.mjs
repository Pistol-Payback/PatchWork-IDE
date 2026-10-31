// Bundle the desktop's code-tab editor (apps/desktop/editor/main.ts + Nif Kit's shared editor
// snapshot in vendor/shared-text-editor) into apps/desktop/dist/editor.{js,css}.
// The output is committed so building and running PatchWork needs no Node.
// Usage: npm install && npm run build:editor
import { build } from 'esbuild';
import { execFileSync } from 'node:child_process';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
execFileSync(process.execPath, [join(root, 'vendor/shared-text-editor/scripts/verify-snapshot.mjs')], { stdio: 'inherit' });

await build({
  entryPoints: [join(root, 'apps/desktop/editor/main.ts')],
  outfile: join(root, 'apps/desktop/dist/editor.js'),
  bundle: true,
  format: 'iife',
  globalName: 'PatchWorkEditor',
  target: 'es2022',
  minify: true,
  // CodeMirror and Lezer license notices travel with the bundle (vendor NOTICE.md).
  legalComments: 'eof',
  logLevel: 'info',
});
