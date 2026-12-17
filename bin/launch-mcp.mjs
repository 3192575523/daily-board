import { spawn } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const PLUGIN_ROOT = path.resolve(__dirname, '..');

export function resolveDataDir() {
  if (process.env.DAILY_BOARD_DATA_DIR && process.env.DAILY_BOARD_DATA_DIR.trim()) {
    return process.env.DAILY_BOARD_DATA_DIR.trim();
  }
  const base = path.join(os.homedir(), '.gemini', 'antigravity', 'plugin_data');
  const primary = path.join(base, 'daily-board');
  const legacy = path.join(base, 'agy-daily-board');
  // Preserve existing local user data if installed under legacy folder name
  if (!fs.existsSync(primary) && fs.existsSync(legacy)) {
    return legacy;
  }
  return primary;
}

export function resolveRustBinary() {
  const ext = process.platform === 'win32' ? '.exe' : '';
  const platformTag = `${process.platform}-${process.arch}`;
  const candidates = [
    path.join(PLUGIN_ROOT, 'bin', `daily-board-${platformTag}${ext}`),
    path.join(PLUGIN_ROOT, 'bin', `daily-board${ext}`),
    path.join(PLUGIN_ROOT, 'bin', `agy-daily-board${ext}`),
    path.join(PLUGIN_ROOT, 'rust', 'target', 'release', `daily-board${ext}`),
  ];
  return candidates.find((p) => fs.existsSync(p)) || null;
}

const isDirectRun =
  process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url);
const isImportedByMcp = !process.argv[1] || process.argv.includes('-e');

if (isDirectRun || isImportedByMcp) {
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
}
