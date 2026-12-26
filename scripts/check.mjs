#!/usr/bin/env node
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const steps = [
  ['Cargo fmt check', 'cargo', ['fmt', '--all', '--', '--check']],
  ['Cargo clippy', 'cargo', ['clippy', '--workspace', '--all-targets', '--offline', '--', '-D', 'warnings']],
  ['Cargo test', 'cargo', ['test', '--workspace', '--offline']],
  ['Web typecheck', 'npm', ['run', 'typecheck']],
  ['Web build (server)', 'npm', ['run', 'build:server']],
  ['Cargo build (embedded UI)', 'cargo', ['build', '--bin', 'dscr', '--offline']],
];

let failed = 0;
for (const [label, cmd, args] of steps) {
  console.log(`\n=== ${label} ===`);
  const res = spawnSync(cmd, args, { cwd: root, stdio: 'inherit' });
  if (res.status !== 0) {
    console.error(`FAILED: ${label} (exit ${res.status})`);
    failed++;
  }
}

if (failed > 0) {
  console.error(`\nQuality gate failed (${failed} step(s)).`);
  process.exit(1);
}
console.log('\nAll Deep Screen quality gates passed.');
