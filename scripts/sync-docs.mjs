#!/usr/bin/env node
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const docsDir = path.join(root, 'docs');
const publicDir = path.join(root, 'public');

fs.mkdirSync(publicDir, { recursive: true });
for (const name of fs.readdirSync(docsDir)) {
  if (!name.endsWith('.md')) continue;
  fs.copyFileSync(path.join(docsDir, name), path.join(publicDir, name));
}
console.log('Synced docs/*.md -> public/*.md');
