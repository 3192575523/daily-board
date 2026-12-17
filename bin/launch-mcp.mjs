import { spawn } from 'node:child_process';
import fs from 'node:fs';
import { resolveDataDir, resolveRustBinary } from './paths.mjs';

const bin = resolveRustBinary();
if (!bin) {
  process.stderr.write(
    [
      '[daily-board] Rust binary not found in bin/.',
      'Download the prebuilt release archive for your OS from:',
      '  https://github.com/3192575523/daily-board/releases',
      'Or build locally with:',
      '  cd rust && cargo build --release',
    ].join('\n') + '\n'
  );
  process.exit(1);
}

const dataDir = resolveDataDir();
fs.mkdirSync(dataDir, { recursive: true });
const child = spawn(bin, [`--data-dir=${dataDir}`], {
  stdio: 'inherit',
  windowsHide: true,
});
child.on('exit', (code, signal) => {
  if (signal) process.kill(process.pid, signal);
  process.exit(code ?? 0);
});
child.on('error', (err) => {
  process.stderr.write(`[daily-board] Failed to spawn ${bin}: ${err.message}\n`);
  process.exit(1);
});
