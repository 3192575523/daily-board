import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
export const PLUGIN_ROOT = path.resolve(__dirname, '..');

export function resolveDataDir() {
  if (process.env.DAILY_BOARD_DATA_DIR && process.env.DAILY_BOARD_DATA_DIR.trim()) {
    return process.env.DAILY_BOARD_DATA_DIR.trim();
  }
  const base = path.join(os.homedir(), '.gemini', 'antigravity', 'plugin_data');
  const primary = path.join(base, 'daily-board');
  const legacy = path.join(base, 'agy-daily-board');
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
