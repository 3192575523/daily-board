import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

export const INJECTED_SCRIPT_VERSION = '0.3.1';

export function getDevToolsPortFile() {
  if (process.env.ANTIGRAVITY_CDP_PORT_FILE) return process.env.ANTIGRAVITY_CDP_PORT_FILE;
  if (process.env.AGY_BROWSER_ACTIVE_PORT_FILE) return process.env.AGY_BROWSER_ACTIVE_PORT_FILE;
  const home = os.homedir();
  if (process.platform === 'win32') {
    return path.win32.join(
      process.env.APPDATA || path.win32.join(home, 'AppData', 'Roaming'),
      'Antigravity',
      'DevToolsActivePort'
    );
  }
  if (process.platform === 'darwin') {
    return path.posix.join(home, 'Library', 'Application Support', 'Antigravity', 'DevToolsActivePort');
  }
  return path.posix.join(
    process.env.XDG_CONFIG_HOME || path.posix.join(home, '.config'),
    'Antigravity',
    'DevToolsActivePort'
  );
}

export function parseDevToolsPort(raw) {
  const firstLine = String(raw || '').split(/\r?\n/)[0]?.trim() || '';
  if (!/^\d{1,5}$/.test(firstLine)) return null;
  const port = Number(firstLine);
  return Number.isInteger(port) && port >= 1 && port <= 65535 ? port : null;
}

const HUB_TITLE_RE =
  /(?:(?:^| - |\(\d+\) )Antigravity(?:\s*(?:\([^)]+\)|\[[^\]]+\]))?|\bAntigravity\b|(?:\s|^)(?:\((?:SSH|WSL):\s*[^)]+\)|\[(?:SSH|WSL):\s*[^\]]+\]))$/i;
const HUB_TITLE_CONTAINS_RE = /\bAntigravity\b/i;
const HUB_PATH_RE =
  /^\/(?:c\/[a-zA-Z0-9][a-zA-Z0-9_-]{0,127}|chat(?:\/|$)|workspace(?:\/|$)|powertools|customizations|automations|plugins|skills|settings)(?:\/|$)/i;

export function isLoopbackPage(target) {
  try {
    const url = new URL(target.url);
    return (
      target.type === 'page' &&
      (url.protocol === 'https:' || url.protocol === 'http:') &&
      ['127.0.0.1', 'localhost', '[::1]'].includes(url.hostname)
    );
  } catch {
    return false;
  }
}

export function isHubTarget(target) {
  if (!isLoopbackPage(target)) return false;
  try {
    const title = target.title || '';
    const pathname = new URL(target.url).pathname;
    return HUB_TITLE_RE.test(title) || HUB_TITLE_CONTAINS_RE.test(title) || HUB_PATH_RE.test(pathname);
  } catch {
    return false;
  }
}

function connectCdp(url) {
  return new Promise((resolve, reject) => {
    const socket = new WebSocket(url);
    const pending = new Map();
    let sequence = 0;
    const listeners = new Set();
    const timeout = setTimeout(() => {
      try {
        socket.close();
      } catch {}
      reject(new Error('CDP connect timeout'));
    }, 4000);

    const close = () => {
      for (const p of pending.values()) {
        clearTimeout(p.timer);
        p.reject(new Error('CDP closed'));
      }
      pending.clear();
    };

    socket.addEventListener('error', () => {
      clearTimeout(timeout);
      reject(new Error('CDP error'));
    });
    socket.addEventListener('close', close);
    socket.addEventListener('message', (event) => {
      let message;
      try {
        message = JSON.parse(event.data);
      } catch {
        return;
      }
      const p = pending.get(message.id);
      if (p) {
        clearTimeout(p.timer);
        pending.delete(message.id);
        if (message.error) p.reject(new Error(message.error.message));
        else p.resolve(message.result);
      } else {
        for (const listener of listeners) listener(message);
      }
    });
    socket.addEventListener('open', () => {
      clearTimeout(timeout);
      resolve({
        socket,
        onEvent: (listener) => listeners.add(listener),
        send(method, params = {}) {
          if (socket.readyState !== WebSocket.OPEN) return Promise.reject(new Error('CDP not open'));
          return new Promise((res, rej) => {
            const id = ++sequence;
            const timer = setTimeout(() => {
              pending.delete(id);
              rej(new Error(`${method} timeout`));
            }, 8000);
            pending.set(id, { resolve: res, reject: rej, timer });
            socket.send(JSON.stringify({ id, method, params }));
          });
        },
      });
    });
  });
}

export function buildInjectedScript(origin) {
  const version = INJECTED_SCRIPT_VERSION;
  return `(() => {
  if (location.origin !== ${JSON.stringify(origin)} || window !== window.top) return;
  if (globalThis.__dailyBoardOverviewPanel?.version === ${JSON.stringify(version)} && globalThis.__dailyBoardOverviewPanel?.active) return;
  globalThis.__dailyBoardOverviewPanel?.dispose?.();

  let seq = 0;
  const pending = new Map();
  globalThis.__dailyBoardReceive = (id, reply) => {
    const p = pending.get(id);
    if (!p) return;
    pending.delete(id);
    clearTimeout(p.timer);
    if (reply && reply.error) p.reject(new Error(reply.error));
    else p.resolve(reply);
  };

  function callHost(method, params = {}) {
    return new Promise((resolve, reject) => {
      if (typeof globalThis.__dailyBoardHost !== 'function') {
        reject(new Error('DailyBoard Host 未连接'));
        return;
      }
      const id = ++seq;
      const timer = setTimeout(() => {
        pending.delete(id);
        reject(new Error('请求超时'));
      }, 20000);
      pending.set(id, { resolve, reject, timer });
      try {
        globalThis.__dailyBoardHost(JSON.stringify({ id, method, params }));
      } catch (e) {
        clearTimeout(timer);
        pending.delete(id);
        reject(e);
      }
    });
  }

  const STYLE_ID = 'daily-board-overview-style';
  let style = document.getElementById(STYLE_ID);
  if (!style) {
    style = document.createElement('style');
    style.id = STYLE_ID;
    document.head.appendChild(style);
  }
  style.textContent = \`
    @keyframes db-spin { to { transform: rotate(360deg); } }
    .db-ov-sec {
      --db-border: var(--border, rgba(128, 128, 128, 0.26));
      --db-fg: var(--foreground, inherit);
      --db-muted: var(--muted-foreground, rgba(161, 161, 170, 0.9));
      --db-bg: var(--background, #121216);
      --db-primary: var(--primary, #3b82f6);
      --db-ring: var(--ring, var(--db-primary));
      width: 100%; min-width: 0; max-width: 100%; box-sizing: border-box; overflow-x: hidden;
      padding: 4px; border-top: 1px solid var(--db-border); display: flex; flex-direction: column;
      font-size: 12px; color: var(--db-fg);
    }
    .db-ov-toggle {
      display: flex; align-items: center; gap: 6px; width: 100%; min-width: 0; box-sizing: border-box;
      overflow: hidden; padding: 4px 6px 4px 8px; border: 0; border-radius: 8px; background: transparent;
      color: var(--db-fg); font: inherit; text-align: left; cursor: pointer; outline: none;
    }
    .db-ov-toggle:focus-visible { box-shadow: 0 0 0 1px var(--db-ring); }
    .db-ov-title { font-size: 12px; line-height: 16px; font-weight: 500; opacity: .58; flex-shrink: 0; user-select: none; transition: opacity 150ms ease; }
    .db-ov-badge {
      font-size: 10px; line-height: 1; font-weight: 500; padding: 2px 6px; border-radius: 9999px;
      background: var(--db-border); color: var(--db-fg); opacity: .75;
      font-variant-numeric: tabular-nums; white-space: nowrap; overflow: hidden; text-overflow: ellipsis;
    }
    .db-ov-badge[data-tone=success] { background: rgba(34, 197, 94, 0.16); color: #4ade80; opacity: .95; }
    .db-ov-badge[data-tone=active] { background: color-mix(in srgb, var(--db-primary) 18%, transparent); color: #60a5fa; opacity: .95; }
    .db-ov-badge[data-tone=warning] { background: rgba(245, 158, 11, 0.18); color: #fbbf24; opacity: .95; }
    .db-ov-chev {
      margin-left: auto; color: var(--db-muted); opacity: .4; transform: rotate(0deg);
      transition: opacity 150ms ease, transform 150ms ease; flex-shrink: 0;
      display: inline-flex; width: 16px; height: 16px; align-items: center; justify-content: center;
    }
    .db-ov-toggle[aria-expanded=true] .db-ov-chev { transform: rotate(90deg); }
    .db-ov-toggle:hover .db-ov-title, .db-ov-toggle:hover .db-ov-badge, .db-ov-toggle:hover .db-ov-chev { opacity: 1; }

    .db-ov-body { padding: 4px 8px 8px; display: flex; flex-direction: column; gap: 7px; min-width: 0; max-width: 100%; box-sizing: border-box; }
    .db-ov-body[hidden] { display: none; }

    .db-head-row { display: flex; align-items: center; justify-content: space-between; gap: 6px; min-width: 0; }
    .db-progress-num { display: inline-flex; align-items: baseline; gap: 4px; font-variant-numeric: tabular-nums; }
    .db-big { font-size: 16px; font-weight: 600; line-height: 1.1; letter-spacing: -0.02em; }
    .db-sub { font-size: 10.5px; color: var(--db-muted); }
    .db-bar { width: 100%; height: 4px; border-radius: 999px; background: color-mix(in srgb, var(--db-fg) 10%, transparent); overflow: hidden; }
    .db-bar-fill { height: 100%; border-radius: 999px; background: linear-gradient(90deg, #3b82f6, #34d399); transition: width 220ms ease; }

    .db-icon-btn {
      appearance: none; width: 22px; height: 22px; border-radius: 5px; border: 1px solid transparent;
      background: transparent; color: var(--db-muted); cursor: pointer;
      display: inline-flex; align-items: center; justify-content: center; padding: 0;
      transition: background 120ms ease, color 120ms ease;
    }
    .db-icon-btn:hover:not(:disabled) { background: color-mix(in srgb, var(--db-fg) 8%, transparent); color: var(--db-fg); }
    .db-icon-btn:disabled { opacity: .45; cursor: default; }
    .db-icon-btn svg { width: 12.5px; height: 12.5px; stroke: currentColor; fill: none; stroke-width: 1.9; stroke-linecap: round; stroke-linejoin: round; }
    .db-icon-btn.spinning svg { animation: db-spin 0.85s linear infinite; }

    .db-add-row { display: flex; align-items: center; gap: 4px; min-width: 0; }
    .db-prio-btn {
      appearance: none; height: 24px; padding: 0 6px; border-radius: 5px;
      border: 1px solid color-mix(in srgb, var(--db-border) 85%, transparent);
      background: color-mix(in srgb, var(--db-fg) 5%, transparent); color: var(--db-muted);
      font: inherit; font-size: 10px; font-weight: 600; cursor: pointer; flex-shrink: 0;
    }
    .db-prio-btn[data-prio=P0] { background: rgba(239, 68, 68, 0.14); border-color: rgba(239, 68, 68, 0.35); color: #f87171; }
    .db-input {
      flex: 1 1 auto; min-width: 0; height: 24px; padding: 0 7px; border-radius: 5px;
      border: 1px solid color-mix(in srgb, var(--db-border) 85%, transparent);
      background: color-mix(in srgb, var(--db-fg) 3%, transparent); color: var(--db-fg);
      font: inherit; font-size: 11px; outline: none; box-sizing: border-box;
    }
    .db-input:focus { border-color: var(--db-primary); background: color-mix(in srgb, var(--db-fg) 5%, transparent); }
    .db-add-btn {
      appearance: none; height: 24px; padding: 0 8px; border-radius: 5px;
      border: 1px solid color-mix(in srgb, var(--db-border) 90%, transparent);
      background: color-mix(in srgb, var(--db-fg) 7%, transparent); color: var(--db-fg);
      font: inherit; font-size: 11px; font-weight: 500; cursor: pointer; flex-shrink: 0;
    }
    .db-add-btn:hover { background: color-mix(in srgb, var(--db-primary) 22%, transparent); border-color: color-mix(in srgb, var(--db-primary) 45%, transparent); }

    .db-list { display: flex; flex-direction: column; gap: 3px; max-height: 210px; overflow-y: auto; padding-right: 1px; }
    .db-task {
      display: flex; align-items: flex-start; gap: 6px; padding: 4px 5px; border-radius: 6px;
      background: color-mix(in srgb, var(--db-fg) 2.5%, transparent);
      border: 1px solid color-mix(in srgb, var(--db-border) 55%, transparent);
      cursor: pointer; transition: background 110ms ease, border-color 110ms ease;
    }
    .db-task:hover { background: color-mix(in srgb, var(--db-fg) 6%, transparent); border-color: color-mix(in srgb, var(--db-border) 90%, transparent); }
    .db-task.done { opacity: .55; }
    .db-chk {
      width: 13px; height: 13px; margin-top: 1px; border-radius: 3.5px; flex-shrink: 0;
      border: 1.4px solid var(--db-muted); display: inline-flex; align-items: center; justify-content: center;
      font-size: 9px; line-height: 1; color: #fff; background: transparent;
    }
    .db-task.done .db-chk { background: #22c55e; border-color: #22c55e; }
    .db-task-main { flex: 1 1 auto; min-width: 0; display: flex; align-items: baseline; gap: 4px; line-height: 1.35; }
    .db-tag {
      font-size: 9px; font-weight: 600; padding: 0 4px; border-radius: 3px; flex-shrink: 0;
      background: color-mix(in srgb, var(--db-fg) 8%, transparent); color: var(--db-muted);
    }
    .db-tag[data-prio=P0] { background: rgba(239, 68, 68, 0.16); color: #f87171; }
    .db-task-text { font-size: 11.5px; word-break: break-word; }
    .db-task.done .db-task-text { text-decoration: line-through; }
    .db-task-time { font-size: 9.5px; color: var(--db-muted); flex-shrink: 0; margin-left: auto; font-variant-numeric: tabular-nums; }

    .db-done-toggle {
      appearance: none; align-self: flex-start; border: 0; background: transparent;
      color: var(--db-muted); font: inherit; font-size: 10.5px; padding: 2px 4px; cursor: pointer;
    }
    .db-done-toggle:hover { color: var(--db-fg); }

    .db-cal-box {
      border-radius: 6px; padding: 6px 7px;
      background: color-mix(in srgb, var(--db-fg) 2.2%, transparent);
      border: 1px solid color-mix(in srgb, var(--db-border) 62%, transparent);
      display: flex; flex-direction: column; gap: 4px;
    }
    .db-cal-head { display: flex; align-items: center; justify-content: space-between; gap: 6px; font-size: 10.5px; color: var(--db-muted); }
    .db-cal-item { display: flex; align-items: baseline; gap: 6px; font-size: 11px; line-height: 1.35; }
    .db-cal-time { font-size: 10px; color: #60a5fa; font-variant-numeric: tabular-nums; flex-shrink: 0; }
    .db-cal-title { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; min-width: 0; }
    .db-mini-btn {
      appearance: none; height: 20px; padding: 0 7px; border-radius: 4px;
      border: 1px solid color-mix(in srgb, var(--db-border) 85%, transparent);
      background: color-mix(in srgb, var(--db-fg) 5%, transparent); color: var(--db-fg);
      font: inherit; font-size: 10px; cursor: pointer; white-space: nowrap;
    }
    .db-mini-btn:hover { background: color-mix(in srgb, var(--db-primary) 20%, transparent); border-color: color-mix(in srgb, var(--db-primary) 45%, transparent); }
    .db-mini-btn.primary { background: rgba(59, 130, 246, 0.16); border-color: rgba(59, 130, 246, 0.35); color: #60a5fa; }
    .db-empty { font-size: 11px; color: var(--db-muted); padding: 4px 2px; }
    .db-toast { font-size: 10.5px; color: #4ade80; padding: 2px 4px; }
    .db-err { font-size: 10.5px; color: #f87171; padding: 2px 4px; }
  \`;

  const STORAGE_OPEN_KEY = 'daily_board_overview_open';
  const state = {
    open: (() => {
      try {
        return localStorage.getItem(STORAGE_OPEN_KEY) !== 'false';
      } catch {
        return true;
      }
    })(),
    showDone: false,
    priority: 'P1',
    loading: false,
    day: null,
    error: '',
    toast: '',
  };

  let mountEl = null;
  let toastTimer = null;
  let mountScheduled = false;
  let mountTimer = null;
  let shellBuilt = false;

  function esc(str) {
    return String(str ?? '')
      .replace(/&/g, '&amp;')
      .replace(/</g, '&lt;')
      .replace(/>/g, '&gt;')
      .replace(/"/g, '&quot;');
  }

  function showToast(msg) {
    state.toast = msg;
    state.error = '';
    updateDynamic();
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => {
      state.toast = '';
      updateDynamic();
    }, 2400);
  }

  function buildShell() {
    if (!mountEl) return;
    mountEl.innerHTML = \`
      <section class="db-ov-sec" data-testid="daily-board-overview-section">
        <button type="button" class="db-ov-toggle" data-action="toggle-open" aria-expanded="\${state.open ? 'true' : 'false'}">
          <span class="db-ov-title">今日任务</span>
          <span class="db-ov-badge" data-role="header-badge">加载中…</span>
          <span class="db-ov-chev" aria-hidden="true">
            <svg viewBox="0 0 16 16" width="12" height="12" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M6 4l4 4-4 4"/></svg>
          </span>
        </button>
        <div class="db-ov-body" data-role="body" \${state.open ? '' : 'hidden'}>
          <div data-role="progress-area"></div>
          <div class="db-add-row">
            <button type="button" class="db-prio-btn" data-action="toggle-prio" data-prio="\${state.priority}" title="切换优先级 P0/P1">\${state.priority}</button>
            <input type="text" class="db-input" data-field="quick-title" placeholder="添加今日任务，回车保存…" autocomplete="off" />
            <button type="button" class="db-add-btn" data-action="add-task">+</button>
          </div>
          <div data-role="dynamic-area"></div>
        </div>
      </section>
    \`;
    shellBuilt = true;
    const input = mountEl.querySelector('[data-field="quick-title"]');
    if (input) {
      input.addEventListener('keydown', (e) => {
        e.stopPropagation();
        if (e.key === 'Enter' && !e.isComposing) {
          e.preventDefault();
          void submitQuickTask();
        }
      });
    }
    updateDynamic();
  }

  function updateDynamic() {
    if (!mountEl || !shellBuilt) return;
    const toggleBtn = mountEl.querySelector('[data-action="toggle-open"]');
    const bodyEl = mountEl.querySelector('[data-role="body"]');
    const badgeEl = mountEl.querySelector('[data-role="header-badge"]');
    const prioBtn = mountEl.querySelector('[data-action="toggle-prio"]');
    const progressArea = mountEl.querySelector('[data-role="progress-area"]');
    const dynamicArea = mountEl.querySelector('[data-role="dynamic-area"]');

    if (toggleBtn) toggleBtn.setAttribute('aria-expanded', state.open ? 'true' : 'false');
    if (bodyEl) bodyEl.hidden = !state.open;
    if (prioBtn) {
      prioBtn.setAttribute('data-prio', state.priority);
      prioBtn.textContent = state.priority;
    }

    const day = state.day;
    const stats = day?.stats || { total: 0, done: 0, todo: 0, percent: 0 };
    const tasks = Array.isArray(day?.tasks) ? day.tasks : [];
    const events = Array.isArray(day?.events) ? day.events : [];
    const calAuth = day?.calendarAuth || { authorized: false, pending: false, hasClientSecret: false, message: '' };

    if (badgeEl) {
      if (!day) {
        badgeEl.textContent = state.loading ? '同步中' : '未就绪';
        badgeEl.removeAttribute('data-tone');
      } else if (stats.total === 0) {
        badgeEl.textContent = '0 项';
        badgeEl.removeAttribute('data-tone');
      } else if (stats.todo === 0) {
        badgeEl.textContent = \`全部核销 \${stats.done}/\${stats.total}\`;
        badgeEl.setAttribute('data-tone', 'success');
      } else {
        badgeEl.textContent = \`剩 \${stats.todo} · \${stats.done}/\${stats.total}\`;
        badgeEl.setAttribute('data-tone', stats.todo >= 5 ? 'warning' : 'active');
      }
    }

    if (progressArea) {
      progressArea.innerHTML = \`
        <div class="db-head-row">
          <div class="db-progress-num">
            <span class="db-big">\${stats.done} / \${stats.total}</span>
            <span class="db-sub">\${stats.todo === 0 && stats.total > 0 ? '已全部完成' : \`还剩 \${stats.todo} 项 · \${stats.percent}%\`}</span>
          </div>
          <button type="button" class="db-icon-btn \${state.loading ? 'spinning' : ''}" data-action="refresh" title="刷新任务与日程" \${state.loading ? 'disabled' : ''}>
            <svg viewBox="0 0 24 24"><path d="M21 12a9 9 0 1 1-2.64-6.36"/><polyline points="21 3 21 9 15 9"/></svg>
          </button>
        </div>
        <div class="db-bar"><div class="db-bar-fill" style="width:\${Math.max(0, Math.min(100, stats.percent || 0))}%"></div></div>
      \`;
    }

    if (!dynamicArea) return;
    const pendingTasks = tasks.filter((t) => !t.done);
    const doneTasks = tasks.filter((t) => t.done);

    let tasksHtml = '';
    if (pendingTasks.length === 0 && doneTasks.length === 0) {
      tasksHtml = '<div class="db-empty">今日暂无待办，可在上方直接录入或对话添加</div>';
    } else if (pendingTasks.length === 0) {
      tasksHtml = '<div class="db-empty" style="color:#4ade80;">今日待办已全部核销完成</div>';
    } else {
      tasksHtml = '<div class="db-list">' + pendingTasks.map((t) => \`
        <div class="db-task" data-action="toggle-task" data-id="\${esc(t.id)}" title="点击核销">
          <span class="db-chk"></span>
          <span class="db-task-main">
            <span class="db-tag" data-prio="\${esc(t.priority)}">\${esc(t.priority)}</span>
            <span class="db-task-text">\${esc(t.title)}</span>
          </span>
        </div>
      \`).join('') + '</div>';
    }

    let doneHtml = '';
    if (doneTasks.length > 0) {
      doneHtml = \`
        <button type="button" class="db-done-toggle" data-action="toggle-show-done">
          \${state.showDone ? '▾' : '▸'} 已核销 \${doneTasks.length} 项
        </button>
      \`;
      if (state.showDone) {
        doneHtml += '<div class="db-list">' + doneTasks.map((t) => \`
          <div class="db-task done" data-action="toggle-task" data-id="\${esc(t.id)}" title="点击撤销核销">
            <span class="db-chk">✓</span>
            <span class="db-task-main">
              <span class="db-tag" data-prio="\${esc(t.priority)}">\${esc(t.priority)}</span>
              <span class="db-task-text">\${esc(t.title)}</span>
              \${t.completedAt ? \`<span class="db-task-time">\${esc(t.completedAt)}</span>\` : ''}
            </span>
          </div>
        \`).join('') + '</div>';
      }
    }

    let calHtml = '';
    if (!calAuth.authorized) {
      const btnText = !calAuth.hasClientSecret
        ? '需先导入凭证'
        : calAuth.pending
        ? '等待授权…'
        : '授权连接';
      calHtml = \`
        <div class="db-cal-box">
          <div class="db-cal-head">
            <span>Google 日历</span>
            <button type="button" class="db-mini-btn primary" data-action="cal-auth" \${calAuth.pending || !calAuth.hasClientSecret ? 'disabled' : ''}>
              \${btnText}
            </button>
          </div>
          \${!calAuth.hasClientSecret ? '<div class="db-empty" style="padding:0;">请在 Plugins &gt; Daily Board 设置页导入 client_secret.json</div>' : ''}
        </div>
      \`;
    } else {
      const evRows = events.length
        ? events.slice(0, 6).map((ev) => \`
            <div class="db-cal-item">
              <span class="db-cal-time">\${esc(ev.timeRange)}</span>
              <span class="db-cal-title" title="\${esc(ev.summary)}">\${esc(ev.summary)}</span>
            </div>
          \`).join('')
        : '<div class="db-empty" style="padding:1px 0;">今日暂无谷歌日程</div>';
      calHtml = \`
        <div class="db-cal-box">
          <div class="db-cal-head">
            <span>Google 日历 (\${events.length})</span>
            <button type="button" class="db-mini-btn" data-action="cal-sync">同步</button>
          </div>
          \${evRows}
        </div>
      \`;
    }

    const feedbackHtml = state.error
      ? \`<div class="db-err">\${esc(state.error)}</div>\`
      : state.toast
      ? \`<div class="db-toast">\${esc(state.toast)}</div>\`
      : '';

    dynamicArea.innerHTML = tasksHtml + doneHtml + calHtml + feedbackHtml;
  }

  async function refreshDay(syncCalendar = false) {
    state.loading = true;
    state.error = '';
    updateDynamic();
    try {
      const res = await callHost(syncCalendar ? 'calendar.sync' : 'day.get', {});
      if (res && res.ok && res.day) {
        state.day = res.day;
      } else if (res && res.error) {
        state.error = res.error;
      }
    } catch (e) {
      state.error = e.message || String(e);
    } finally {
      state.loading = false;
      updateDynamic();
    }
  }

  async function submitQuickTask() {
    const input = mountEl?.querySelector('[data-field="quick-title"]');
    if (!input) return;
    const title = String(input.value || '').trim();
    if (!title) return;
    input.value = '';
    try {
      const res = await callHost('task.add', { title, priority: state.priority });
      if (res && res.ok && res.day) {
        state.day = res.day;
        showToast('已添加任务');
      } else if (res && res.error) {
        state.error = res.error;
        updateDynamic();
      }
    } catch (e) {
      state.error = e.message || String(e);
      updateDynamic();
    }
  }

  function handleMountClick(e) {
    const target = e.target?.closest?.('[data-action]');
    if (!target || !mountEl?.contains(target)) return;
    const action = target.getAttribute('data-action');
    if (action === 'toggle-open') {
      state.open = !state.open;
      try {
        localStorage.setItem(STORAGE_OPEN_KEY, state.open ? 'true' : 'false');
      } catch {}
      updateDynamic();
    } else if (action === 'toggle-prio') {
      state.priority = state.priority === 'P0' ? 'P1' : 'P0';
      updateDynamic();
    } else if (action === 'add-task') {
      void submitQuickTask();
    } else if (action === 'refresh') {
      const hasAuth = Boolean(state.day?.calendarAuth?.authorized);
      void refreshDay(hasAuth);
    } else if (action === 'toggle-show-done') {
      state.showDone = !state.showDone;
      updateDynamic();
    } else if (action === 'toggle-task') {
      const id = target.getAttribute('data-id');
      if (!id) return;
      callHost('task.toggle', { id })
        .then((res) => {
          if (res && res.ok && res.day) {
            state.day = res.day;
            updateDynamic();
          } else if (res && res.error) {
            state.error = res.error;
            updateDynamic();
          }
        })
        .catch((err) => {
          state.error = err.message || String(err);
          updateDynamic();
        });
    } else if (action === 'cal-sync') {
      void refreshDay(true);
    } else if (action === 'cal-auth') {
      callHost('calendar.auth.start', {})
        .then((res) => {
          if (res && res.day) state.day = res.day;
          showToast('已在浏览器打开 Google 授权页');
        })
        .catch((err) => {
          state.error = err.message || String(err);
          updateDynamic();
        });
    }
  }

  function applySync(dayPayload) {
    if (!dayPayload || typeof dayPayload !== 'object') return;
    state.day = dayPayload;
    updateDynamic();
  }

  function isInteractiveOrToolbar(node) {
    if (!node || node.nodeType !== 1) return true;
    const tag = String(node.tagName || '').toUpperCase();
    if (['BUTTON', 'A', 'INPUT', 'SELECT', 'TEXTAREA', 'SVG', 'PATH', 'SPAN', 'LABEL', 'HEADER', 'NAV'].includes(tag)) {
      return true;
    }
    const role = String(node.getAttribute?.('role') || '').toLowerCase();
    if (['button', 'menuitem', 'tab', 'toolbar', 'menubar', 'banner', 'navigation'].includes(role)) {
      return true;
    }
    if (node.closest?.('button, header, [role="toolbar"], [role="menubar"], [role="banner"]')) {
      return true;
    }
    return false;
  }

  function findMountTarget() {
    const colabMount = document.querySelector('[data-colab-overview-mount="true"]');
    if (colabMount && colabMount.parentElement && !isInteractiveOrToolbar(colabMount.parentElement)) {
      return { container: colabMount.parentElement, afterEl: colabMount };
    }
    const primary = document.querySelector('[data-testid="overview-panel"]');
    if (primary && !isInteractiveOrToolbar(primary)) {
      const container = primary.parentElement || primary;
      if (container && container !== document.body && !isInteractiveOrToolbar(container)) {
        return { container, afterEl: null };
      }
      return { container: primary, afterEl: null };
    }
    const fallback = document.querySelector('aside[aria-label*="Overview" i], aside[aria-label*="概览"]');
    if (fallback && !isInteractiveOrToolbar(fallback)) {
      return { container: fallback, afterEl: null };
    }
    return { container: null, afterEl: null };
  }

  function ensureMounted() {
    mountScheduled = false;
    mountTimer = null;
    const { container, afterEl } = findMountTarget();
    if (!container) {
      if (mountEl && mountEl.isConnected) mountEl.remove();
      return;
    }
    if (!mountEl) {
      mountEl = document.createElement('div');
      mountEl.setAttribute('data-daily-board-overview-mount', 'true');
      mountEl.className = 'block w-full min-w-0 max-w-full shrink-0 overflow-x-hidden';
      mountEl.style.minWidth = '0';
      mountEl.style.maxWidth = '100%';
      mountEl.addEventListener('click', handleMountClick);
      buildShell();
    }
    if (afterEl) {
      if (afterEl.nextElementSibling !== mountEl) {
        afterEl.insertAdjacentElement('afterend', mountEl);
      }
    } else if (!mountEl.isConnected || mountEl.parentElement !== container) {
      container.appendChild(mountEl);
    }
  }

  function scheduleEnsureMounted() {
    if (mountScheduled) return;
    mountScheduled = true;
    mountTimer = setTimeout(ensureMounted, 180);
  }

  const observer = new MutationObserver((mutations) => {
    let shouldCheck = false;
    for (let i = 0; i < mutations.length; i++) {
      const m = mutations[i];
      if (mountEl && mountEl.contains(m.target)) continue;
      if (!mountEl || !mountEl.isConnected) {
        if (m.addedNodes && m.addedNodes.length > 0) {
          shouldCheck = true;
          break;
        }
      } else if ((m.removedNodes && m.removedNodes.length > 0) || (m.addedNodes && m.addedNodes.length > 0)) {
        const colabMount = document.querySelector('[data-colab-overview-mount="true"]');
        if (!mountEl.isConnected || (colabMount && colabMount.nextElementSibling !== mountEl)) {
          shouldCheck = true;
          break;
        }
      }
    }
    if (shouldCheck) scheduleEnsureMounted();
  });
  observer.observe(document.body, { childList: true, subtree: true });
  ensureMounted();
  void refreshDay(false);

  const periodicTimer = setInterval(() => {
    if (document.visibilityState === 'hidden') return;
    ensureMounted();
    if (state.open) void refreshDay(false);
  }, 30000);

  globalThis.__dailyBoardOverviewPanel = {
    version: ${JSON.stringify(version)},
    active: true,
    get mounted() {
      return Boolean(mountEl && mountEl.isConnected);
    },
    refresh: () => refreshDay(false),
    applySync,
    dispose() {
      this.active = false;
      observer.disconnect();
      clearTimeout(mountTimer);
      clearTimeout(toastTimer);
      clearInterval(periodicTimer);
      if (mountEl) {
        mountEl.remove();
        mountEl = null;
      }
      shellBuilt = false;
    },
  };
})();`;
}

export function startNativeOverviewIntegration(handlers) {
  const portFile = getDevToolsPortFile();
  const clients = new Map();
  let polling = false;
  let stopped = false;

  async function attach(target) {
    const origin = new URL(target.url).origin;
    const client = await connectCdp(target.webSocketDebuggerUrl);
    clients.set(target.id, client);
    client.socket.addEventListener('close', () => {
      if (clients.get(target.id) === client) clients.delete(target.id);
    });

    client.onEvent(async (event) => {
      if (event.method !== 'Runtime.bindingCalled' || event.params.name !== '__dailyBoardHost') return;
      let req;
      try {
        req = JSON.parse(event.params.payload);
      } catch {
        return;
      }
      if (!Number.isInteger(req.id)) return;

      let reply;
      try {
        reply = await handlers.dispatch(req.method, req.params || {});
      } catch (err) {
        reply = { error: err?.message || String(err) };
      }

      try {
        await client.send('Runtime.evaluate', {
          expression: `globalThis.__dailyBoardReceive?.(${JSON.stringify(req.id)}, ${JSON.stringify(reply)})`,
          contextId: event.params.executionContextId,
        });
      } catch {}
    });

    await client.send('Runtime.enable');
    await client.send('Runtime.addBinding', { name: '__dailyBoardHost' });

    const probeRes = await client.send('Runtime.evaluate', {
      expression: `Boolean(/Antigravity\\//i.test(navigator.userAgent||'')||globalThis.electronNative||document.querySelector('[data-testid="overview-panel"],[data-colab-overview-mount="true"]'))`,
      returnByValue: true,
    });
    if (probeRes.result?.value === false) {
      client.socket.close();
      clients.delete(target.id);
      return;
    }

    const source = buildInjectedScript(origin);
    client.origin = origin;
    client.endpoint = target.webSocketDebuggerUrl;
    await client.send('Page.enable');
    const installed = await client.send('Page.addScriptToEvaluateOnNewDocument', { source });
    client.scriptId = installed.identifier;
    await client.send('Runtime.evaluate', { expression: source });
  }

  async function poll() {
    if (stopped || polling) return;
    polling = true;
    try {
      let port = parseDevToolsPort(process.env.ANTIGRAVITY_CDP_PORT || '');
      if (!port) {
        if (!fs.existsSync(portFile)) return;
        port = parseDevToolsPort(fs.readFileSync(portFile, 'utf8'));
      }
      if (!port) return;

      const res = await fetch(`http://127.0.0.1:${port}/json/list`, { signal: AbortSignal.timeout(4000) });
      if (!res.ok) return;
      const targets = await res.json();
      if (!Array.isArray(targets)) return;

      const hubs = targets.filter(
        (t) => isHubTarget(t) || (isLoopbackPage(t) && clients.get(t.id)?.origin === new URL(t.url).origin)
      );
      for (const target of hubs) {
        let client = clients.get(target.id);
        try {
          if (
            client &&
            (client.origin !== new URL(target.url).origin || client.endpoint !== target.webSocketDebuggerUrl)
          ) {
            client.socket.close();
            clients.delete(target.id);
            client = null;
          }
          if (!client) {
            await attach(target);
          } else {
            const check = await client.send('Runtime.evaluate', {
              expression: `Boolean(globalThis.__dailyBoardOverviewPanel?.active && globalThis.__dailyBoardOverviewPanel?.version === ${JSON.stringify(INJECTED_SCRIPT_VERSION)})`,
              returnByValue: true,
            });
            if (check.result?.value !== true) {
              await client.send('Runtime.evaluate', { expression: buildInjectedScript(client.origin) });
            }
          }
        } catch {
          clients.get(target.id)?.socket.close();
          clients.delete(target.id);
        }
      }

      const activeIds = new Set(hubs.map((t) => t.id));
      for (const [id, client] of clients) {
        if (!activeIds.has(id)) {
          client.socket.close();
          clients.delete(id);
        }
      }
    } catch {
      // Wait for next poll
    } finally {
      polling = false;
    }
  }

  const timer = setInterval(poll, 8000);
  void poll();

  async function stop() {
    stopped = true;
    clearInterval(timer);
    for (const client of clients.values()) {
      try {
        if (client.scriptId) {
          await client.send('Page.removeScriptToEvaluateOnNewDocument', { identifier: client.scriptId });
        }
        await client.send('Runtime.evaluate', { expression: 'globalThis.__dailyBoardOverviewPanel?.dispose?.()' });
      } catch {}
      try {
        client.socket.close();
      } catch {}
    }
    clients.clear();
  }

  stop.getHealth = () => ({
    portFound: Boolean(parseDevToolsPort(process.env.ANTIGRAVITY_CDP_PORT || '') || fs.existsSync(portFile)),
    attachedCount: clients.size,
  });

  stop.broadcastSync = (dayPayload) => {
    if (stopped || clients.size === 0 || !dayPayload) return;
    const expr = `globalThis.__dailyBoardOverviewPanel?.applySync?.(${JSON.stringify(dayPayload)})`;
    for (const client of clients.values()) {
      client.send('Runtime.evaluate', { expression: expr }).catch(() => {});
    }
  };

  return stop;
}
