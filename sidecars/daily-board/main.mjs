import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import readline from 'node:readline';
import { fileURLToPath } from 'node:url';
import { SidecarApp } from 'sidecar_sdk';
import { resolveDataDir, resolveRustBinary } from '../../bin/paths.mjs';
import { getDevToolsPortFile, startNativeOverviewIntegration } from './native-overview.mjs';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const INDEX_HTML_PATH = path.join(__dirname, 'index.html');
const SHARED_DATA_DIR = resolveDataDir();
const OVERVIEW_PREF_PATH = path.join(SHARED_DATA_DIR, 'overview-embed.json');

fs.mkdirSync(SHARED_DATA_DIR, { recursive: true });

function readJsonSafe(file, fallback = null) {
  try {
    return JSON.parse(fs.readFileSync(file, 'utf8'));
  } catch {
    return fallback;
  }
}

function writeJsonSafe(file, obj) {
  const tmp = `${file}.tmp`;
  fs.writeFileSync(tmp, JSON.stringify(obj, null, 2), 'utf8');
  fs.renameSync(tmp, file);
}

// ==================== Persistent Rust Engine (JSON-RPC stdio) ====================

class RustEngineClient {
  constructor() {
    this.child = null;
    this.rl = null;
    this.seq = 0;
    this.pending = new Map();
    this.queue = Promise.resolve();
  }

  ensureStarted() {
    if (this.child && !this.child.killed && this.child.exitCode === null) {
      return;
    }
    const bin = resolveRustBinary();
    if (!bin) {
      throw new Error(
        '未找到 Rust 核心二进制，请从 GitHub Releases 下载对应平台包，或在 rust/ 目录执行 cargo build --release'
      );
    }
    const child = spawn(bin, [`--data-dir=${SHARED_DATA_DIR}`], {
      stdio: ['pipe', 'pipe', 'pipe'],
      windowsHide: true,
    });
    this.child = child;
    this.rl = readline.createInterface({ input: child.stdout });
    this.rl.on('line', (line) => {
      const trimmed = line.trim();
      if (!trimmed) return;
      let msg;
      try {
        msg = JSON.parse(trimmed);
      } catch {
        return;
      }
      const p = this.pending.get(msg.id);
      if (!p) return;
      this.pending.delete(msg.id);
      clearTimeout(p.timer);
      if (msg.error) p.reject(new Error(msg.error.message || 'Rust engine RPC error'));
      else p.resolve(msg.result);
    });
    child.on('exit', () => {
      for (const p of this.pending.values()) {
        clearTimeout(p.timer);
        p.reject(new Error('Rust 引擎进程已退出'));
      }
      this.pending.clear();
      this.child = null;
      this.rl = null;
    });
    child.on('error', () => {
      this.child = null;
      this.rl = null;
    });
  }

  callTool(name, args = {}) {
    const run = () =>
      new Promise((resolve, reject) => {
        try {
          this.ensureStarted();
        } catch (err) {
          reject(err);
          return;
        }
        const id = ++this.seq;
        const timer = setTimeout(() => {
          this.pending.delete(id);
          reject(new Error(`工具 ${name} 调用超时`));
        }, 25000);
        this.pending.set(id, { resolve, reject, timer });
        const req = {
          jsonrpc: '2.0',
          id,
          method: 'tools/call',
          params: { name, arguments: args || {} },
        };
        try {
          this.child.stdin.write(`${JSON.stringify(req)}\n`);
        } catch (err) {
          clearTimeout(timer);
          this.pending.delete(id);
          reject(err);
        }
      });

    const next = this.queue.then(run, run);
    this.queue = next.catch(() => {});
    return next.then((res) => {
      if (res?.isError) {
        const msg = res?.content?.[0]?.text || '操作失败';
        throw new Error(msg);
      }
      return {
        text: res?.content?.[0]?.text || '',
        data: res?.structuredContent || {},
      };
    });
  }

  dispose() {
    try {
      this.rl?.close();
    } catch {}
    try {
      this.child?.kill();
    } catch {}
    this.child = null;
  }
}

const engine = new RustEngineClient();

// ==================== Dynamic Markdown Directory Watcher ====================

let fsWatcher = null;
let watchedDir = '';
let watchDebounce = null;

function ensureWatchingDir(dirPath) {
  const target = String(dirPath || '').trim();
  if (!target || target === watchedDir) return;
  try {
    fsWatcher?.close();
  } catch {}
  fsWatcher = null;
  watchedDir = '';
  try {
    fs.mkdirSync(target, { recursive: true });
    fsWatcher = fs.watch(target, (_eventType, filename) => {
      if (filename && !String(filename).endsWith('.md')) return;
      clearTimeout(watchDebounce);
      watchDebounce = setTimeout(async () => {
        try {
          const r = await engine.callTool('daily_get_day', {});
          broadcastDay(r.data);
        } catch {}
      }, 300);
    });
    watchedDir = target;
  } catch {}
}

// ==================== Right-Hand Overview Card ====================

let overviewEmbedEnabled = (() => {
  const saved = readJsonSafe(OVERVIEW_PREF_PATH, null);
  return saved && typeof saved.enabled === 'boolean' ? saved.enabled : true;
})();

let stopNativeOverview = null;
let authPollTimer = null;

function broadcastDay(dayPayload) {
  if (dayPayload?.dailyDir) {
    ensureWatchingDir(dayPayload.dailyDir);
  }
  if (stopNativeOverview?.broadcastSync && dayPayload && typeof dayPayload === 'object') {
    stopNativeOverview.broadcastSync(dayPayload);
  }
}

async function handleAction(method, params = {}) {
  switch (method) {
    case 'day.get': {
      const r = await engine.callTool('daily_get_day', { date: params.date });
      if (r.data?.dailyDir) ensureWatchingDir(r.data.dailyDir);
      return { ok: true, day: r.data, text: r.text };
    }
    case 'task.add': {
      const r = await engine.callTool('daily_add_task', {
        date: params.date,
        title: params.title,
        titles: params.titles,
        priority: params.priority || 'P1',
      });
      broadcastDay(r.data);
      return { ok: true, day: r.data, text: r.text };
    }
    case 'task.toggle': {
      const r = await engine.callTool('daily_toggle_task', {
        date: params.date,
        id: params.id,
        query: params.query,
        done: params.done,
      });
      broadcastDay(r.data);
      return { ok: true, day: r.data, text: r.text };
    }
    case 'task.delete': {
      const r = await engine.callTool('daily_delete_task', {
        date: params.date,
        id: params.id,
        query: params.query,
      });
      broadcastDay(r.data);
      return { ok: true, day: r.data, text: r.text };
    }
    case 'task.carry_over': {
      const r = await engine.callTool('daily_carry_over', {
        from_date: params.from_date,
        to_date: params.to_date || params.date,
      });
      broadcastDay(r.data);
      return { ok: true, day: r.data, text: r.text };
    }
    case 'calendar.sync': {
      const r = await engine.callTool('daily_sync_calendar', { date: params.date });
      broadcastDay(r.data);
      return { ok: true, day: r.data, text: r.text };
    }
    case 'calendar.event.add': {
      const r = await engine.callTool('daily_add_calendar_event', {
        date: params.date,
        title: params.title,
        start_time: params.start_time,
        end_time: params.end_time,
      });
      broadcastDay(r.data);
      return { ok: true, day: r.data, text: r.text };
    }
    case 'calendar.auth.start': {
      const authRes = await engine.callTool('daily_calendar_auth', { action: 'start' });
      const dayRes = await engine.callTool('daily_get_day', { date: params.date });
      broadcastDay(dayRes.data);
      startAuthCompletionWatch();
      return { ok: true, calendarAuth: authRes.data?.calendarAuth, day: dayRes.data };
    }
    case 'calendar.auth.status': {
      const authRes = await engine.callTool('daily_calendar_auth', { action: 'status' });
      return { ok: true, calendarAuth: authRes.data?.calendarAuth };
    }
    case 'calendar.auth.disconnect': {
      const authRes = await engine.callTool('daily_calendar_auth', { action: 'disconnect' });
      const dayRes = await engine.callTool('daily_get_day', { date: params.date });
      broadcastDay(dayRes.data);
      return { ok: true, calendarAuth: authRes.data?.calendarAuth, day: dayRes.data };
    }
    case 'settings.get': {
      const r = await engine.callTool('daily_get_settings', {});
      if (r.data?.effectiveDailyDir) ensureWatchingDir(r.data.effectiveDailyDir);
      return { ok: true, settings: r.data };
    }
    case 'settings.save': {
      const r = await engine.callTool('daily_update_settings', {
        dailyDir: params.dailyDir,
        calendarAccount: params.calendarAccount,
        proxyUrl: params.proxyUrl,
        syncTasksToCalendar: params.syncTasksToCalendar,
        oauthClientJson: params.oauthClientJson,
        disconnectCalendar: params.disconnectCalendar,
      });
      if (r.data?.effectiveDailyDir) ensureWatchingDir(r.data.effectiveDailyDir);
      const dayRes = await engine.callTool('daily_get_day', {});
      broadcastDay(dayRes.data);
      return { ok: true, settings: r.data, day: dayRes.data };
    }
    default:
      throw new Error(`未知动作: ${method}`);
  }
}

function startAuthCompletionWatch() {
  clearInterval(authPollTimer);
  let attempts = 0;
  authPollTimer = setInterval(async () => {
    attempts += 1;
    if (attempts > 60) {
      clearInterval(authPollTimer);
      return;
    }
    try {
      const st = await engine.callTool('daily_calendar_auth', { action: 'status' });
      const cal = st.data?.calendarAuth;
      if (cal?.authorized) {
        clearInterval(authPollTimer);
        const synced = await engine.callTool('daily_sync_calendar', {});
        broadcastDay(synced.data);
      } else if (!cal?.pending) {
        clearInterval(authPollTimer);
        const dayRes = await engine.callTool('daily_get_day', {});
        broadcastDay(dayRes.data);
      }
    } catch {}
  }, 2000);
}

function ensureOverviewState() {
  if (overviewEmbedEnabled && !stopNativeOverview) {
    stopNativeOverview = startNativeOverviewIntegration({
      dispatch: handleAction,
    });
  }
}

async function stopOverviewIfRunning() {
  if (stopNativeOverview) {
    const fn = stopNativeOverview;
    stopNativeOverview = null;
    await fn().catch(() => {});
  }
}

function getOverviewEmbedStatus() {
  const health = stopNativeOverview?.getHealth
    ? stopNativeOverview.getHealth()
    : { portFound: fs.existsSync(getDevToolsPortFile()), attachedCount: 0 };
  return {
    ok: true,
    enabled: overviewEmbedEnabled,
    portFound: Boolean(health.portFound),
    attachedCount: Number(health.attachedCount || 0),
  };
}

ensureOverviewState();
engine
  .callTool('daily_get_settings', {})
  .then((r) => {
    if (r.data?.effectiveDailyDir) ensureWatchingDir(r.data.effectiveDailyDir);
  })
  .catch(() => {});

for (const sig of ['SIGINT', 'SIGTERM']) {
  process.on(sig, async () => {
    clearInterval(authPollTimer);
    clearTimeout(watchDebounce);
    try {
      fsWatcher?.close();
    } catch {}
    await stopOverviewIfRunning();
    engine.dispose();
    process.exit(0);
  });
}

// ==================== SidecarApp Web UI & API Routes ====================

const app = new SidecarApp();

app.page('/', () => fs.readFileSync(INDEX_HTML_PATH, 'utf8'));

const wrap = (method) => async (data = {}) => {
  try {
    return await handleAction(method, data || {});
  } catch (err) {
    return { ok: false, error: err?.message || String(err) };
  }
};

app.api('/api/day', wrap('day.get'));
app.api('/api/task/add', wrap('task.add'));
app.api('/api/task/toggle', wrap('task.toggle'));
app.api('/api/task/delete', wrap('task.delete'));
app.api('/api/carry-over', wrap('task.carry_over'));
app.api('/api/calendar/sync', wrap('calendar.sync'));
app.api('/api/calendar/event', wrap('calendar.event.add'));
app.api('/api/calendar/auth/start', wrap('calendar.auth.start'));
app.api('/api/calendar/auth/status', wrap('calendar.auth.status'));
app.api('/api/calendar/auth/disconnect', wrap('calendar.auth.disconnect'));
app.api('/api/settings/get', wrap('settings.get'));
app.api('/api/settings/save', wrap('settings.save'));

app.api('/api/overview-embed/status', async () => getOverviewEmbedStatus());
app.api('/api/overview-embed/toggle', async (data = {}) => {
  overviewEmbedEnabled = Boolean(data?.enabled);
  writeJsonSafe(OVERVIEW_PREF_PATH, { enabled: overviewEmbedEnabled });
  if (overviewEmbedEnabled) {
    ensureOverviewState();
  } else {
    await stopOverviewIfRunning();
  }
  return getOverviewEmbedStatus();
});

app.run();
