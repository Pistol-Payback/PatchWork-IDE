import { readFileSync, readdirSync, lstatSync, existsSync } from 'node:fs';
import { resolve, dirname, join, relative } from 'node:path';
import { fileURLToPath } from 'node:url';
import { createHash } from 'node:crypto';
const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const receipt = JSON.parse(readFileSync(join(root, 'snapshot.json'), 'utf8'));
if (receipt.protocolVersion !== 1 || !/^[0-9a-f]{40}$/.test(receipt.commit)) throw new Error('Invalid editor snapshot receipt');
const found = [];
function walk(dir) {
  for (const entry of readdirSync(dir, {withFileTypes:true})) {
    if (entry.name === 'node_modules') continue;
    const path=join(dir,entry.name),name=relative(root,path).replaceAll('\\','/');
    if(lstatSync(path).isSymbolicLink()) throw new Error(`Snapshot link forbidden: ${name}`);
    if(entry.isDirectory()) walk(path);
    else if(name !== 'snapshot.json') found.push(name);
  }
}
walk(root);
if(JSON.stringify(found.sort()) !== JSON.stringify(Object.keys(receipt.files).sort())) throw new Error('Editor snapshot file inventory differs');
for (const name of found) {
  const hash=createHash('sha256').update(readFileSync(join(root,name))).digest('hex');
  if(hash!==receipt.files[name]) throw new Error(`Editor snapshot modified: ${name}`);
}
console.log(`Verified shared editor ${receipt.version} at ${receipt.commit}`);

// npm file dependencies are packed copies. Detect a stale installed copy as well.
const installed=join(root,'..','..','node_modules','@mods-in-exile','text-editor');
if(existsSync(installed)) {
  for(const name of found) {
    const file=join(installed,name);
    if(!existsSync(file) || createHash('sha256').update(readFileSync(file)).digest('hex')!==receipt.files[name]) {
      throw new Error(`Installed editor differs: ${name}. Run npm install @mods-in-exile/text-editor@file:vendor/shared-text-editor`);
    }
  }
}
