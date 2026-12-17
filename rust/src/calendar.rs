use crate::markdown::{CalendarEventItem, TaskItem};
use crate::settings::BoardSettings;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use chrono::{DateTime, Local, NaiveDate, NaiveTime, TimeZone};
use rand::RngCore;
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const GOOGLE_AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const GOOGLE_TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const CALENDAR_EVENTS_API: &str =
    "https://www.googleapis.com/calendar/v3/calendars/primary/events";
const CALENDAR_SCOPE: &str = "https://www.googleapis.com/auth/calendar.events";
const DEFAULT_LOCAL_PROXY: &str = "http://127.0.0.1:7890";
const REFRESH_MARGIN_MS: i64 = 3 * 60 * 1000;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CalendarAuthStatus {
    pub authorized: bool,
    pub pending: bool,
    pub has_client_secret: bool,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredToken {
    access_token: String,
    #[serde(default)]
    refresh_token: String,
    #[serde(default)]
    expiry_ms: i64,
    #[serde(default)]
    scope: String,
}

#[derive(Debug, Deserialize)]
struct ClientSecretWrapper {
    installed: Option<ClientSecretInstalled>,
    web: Option<ClientSecretInstalled>,
}

#[derive(Debug, Deserialize)]
struct ClientSecretInstalled {
    client_id: String,
    client_secret: String,
}

#[derive(Debug, Deserialize)]
struct TokenApiResp {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    expires_in: i64,
    #[serde(default)]
    scope: Option<String>,
}

#[derive(Debug, Deserialize)]
struct EventsListResp {
    #[serde(default)]
    items: Vec<GoogleEvent>,
}

#[derive(Debug, Deserialize)]
struct GoogleEvent {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    summary: Option<String>,
    #[serde(default)]
    start: Option<GoogleEventTime>,
    #[serde(default)]
    end: Option<GoogleEventTime>,
    #[serde(default)]
    status: Option<String>,
    #[serde(default, rename = "extendedProperties")]
    extended_properties: Option<GoogleExtendedProps>,
}

#[derive(Debug, Deserialize)]
struct GoogleExtendedProps {
    #[serde(default)]
    private: BTreeMap<String, String>,
}

#[derive(Debug, Deserialize)]
struct GoogleEventTime {
    #[serde(rename = "dateTime")]
    date_time: Option<String>,
    date: Option<String>,
}

#[derive(Debug, Deserialize)]
struct CreatedEventResp {
    id: String,
}

pub struct CalendarClient {
    data_dir: PathBuf,
    auth_pending: Arc<AtomicBool>,
    last_auth_error: Arc<Mutex<String>>,
}

impl CalendarClient {
    pub fn new(data_dir: PathBuf) -> Self {
        Self {
            data_dir,
            auth_pending: Arc::new(AtomicBool::new(false)),
            last_auth_error: Arc::new(Mutex::new(String::new())),
        }
    }

    fn token_path(&self) -> PathBuf {
        self.data_dir.join("calendar_token.json")
    }

    fn task_map_path(&self) -> PathBuf {
        self.data_dir.join("task_calendar_map.json")
    }

    fn local_client_secret_path(&self) -> PathBuf {
        self.data_dir.join("client_secret.json")
    }

    fn resolve_client_secret_path(&self) -> PathBuf {
        if let Ok(explicit) = env::var("DAILY_BOARD_CLIENT_SECRET") {
            let t = explicit.trim();
            if !t.is_empty() {
                return PathBuf::from(t);
            }
        }
        self.local_client_secret_path()
    }

    fn load_task_map(&self) -> BTreeMap<String, String> {
        fs::read_to_string(self.task_map_path())
            .ok()
            .and_then(|raw| serde_json::from_str(raw.trim_start_matches('\u{feff}')).ok())
            .unwrap_or_default()
    }

    fn save_task_map(&self, map: &BTreeMap<String, String>) -> Result<(), String> {
        fs::create_dir_all(&self.data_dir).map_err(|e| format!("创建数据目录失败: {e}"))?;
        let body =
            serde_json::to_string_pretty(map).map_err(|e| format!("序列化任务映射失败: {e}"))?;
        atomic_write_file(&self.task_map_path(), &body, false)
    }

    fn load_stored_token(&self) -> Option<StoredToken> {
        let raw = fs::read_to_string(self.token_path()).ok()?;
        let tok: StoredToken = serde_json::from_str(raw.trim_start_matches('\u{feff}')).ok()?;
        if tok.access_token.is_empty() && tok.refresh_token.is_empty() {
            return None;
        }
        Some(tok)
    }

    fn save_stored_token(&self, tok: &StoredToken) -> Result<(), String> {
        fs::create_dir_all(&self.data_dir).map_err(|e| format!("创建数据目录失败: {e}"))?;
        let path = self.token_path();
        let body =
            serde_json::to_string_pretty(tok).map_err(|e| format!("序列化令牌失败: {e}"))?;
        atomic_write_file(&path, &body, true)
    }

    pub fn save_oauth_client_json(&self, raw_json: &str) -> Result<CalendarAuthStatus, String> {
        let _ = parse_oauth_client(raw_json)?;
        fs::create_dir_all(&self.data_dir).map_err(|e| format!("创建数据目录失败: {e}"))?;
        atomic_write_file(&self.local_client_secret_path(), raw_json.trim(), true)?;
        if let Ok(mut g) = self.last_auth_error.lock() {
            g.clear();
        }
        Ok(self.auth_status())
    }

    pub fn disconnect(&self) -> Result<CalendarAuthStatus, String> {
        let p = self.token_path();
        if p.exists() {
            fs::remove_file(&p).map_err(|e| format!("清除授权令牌失败: {e}"))?;
        }
        self.auth_pending.store(false, Ordering::SeqCst);
        if let Ok(mut g) = self.last_auth_error.lock() {
            g.clear();
        }
        Ok(self.auth_status())
    }

    fn load_oauth_client(&self) -> Result<(String, String), String> {
        let secret_path = self.resolve_client_secret_path();
        let raw = fs::read_to_string(&secret_path).map_err(|_| {
            "尚未导入 Google OAuth 桌面端凭证，请在「设置」中导入或粘贴 client_secret.json"
                .to_string()
        })?;
        parse_oauth_client(&raw)
    }

    pub fn has_client_secret(&self) -> bool {
        self.load_oauth_client().is_ok()
    }

    pub fn auth_status(&self) -> CalendarAuthStatus {
        let authorized = self.load_stored_token().is_some();
        let pending = self.auth_pending.load(Ordering::SeqCst);
        let has_client_secret = self.has_client_secret();
        let err_msg = self
            .last_auth_error
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();
        let message = if authorized {
            "已授权直连 Google Calendar".to_string()
        } else if pending {
            "等待浏览器完成 Google 日历授权…".to_string()
        } else if !err_msg.is_empty() {
            err_msg
        } else if !has_client_secret {
            "请先在设置页导入 Google OAuth client_secret.json".to_string()
        } else {
            "尚未授权 Google Calendar".to_string()
        };
        CalendarAuthStatus {
            authorized,
            pending,
            has_client_secret,
            message,
        }
    }

    pub fn start_oauth_pkce(&self) -> Result<CalendarAuthStatus, String> {
        let (client_id, client_secret) = self.load_oauth_client()?;
        if self.auth_pending.swap(true, Ordering::SeqCst) {
            return Ok(self.auth_status());
        }
        if let Ok(mut g) = self.last_auth_error.lock() {
            g.clear();
        }

        let server = tiny_http::Server::http("127.0.0.1:0").map_err(|e| {
            self.auth_pending.store(false, Ordering::SeqCst);
            format!("无法启动本机 OAuth 回调端口: {e}")
        })?;
        let port = server
            .server_addr()
            .to_ip()
            .map(|a| a.port())
            .ok_or_else(|| {
                self.auth_pending.store(false, Ordering::SeqCst);
                "无法解析回环监听端口".to_string()
            })?;
        let redirect_uri = format!("http://127.0.0.1:{port}/callback");

        let code_verifier = random_urlsafe(48);
        let challenge_hash = Sha256::digest(code_verifier.as_bytes());
        let code_challenge = URL_SAFE_NO_PAD.encode(challenge_hash);
        let state = random_urlsafe(24);

        let auth_url = format!(
            "{GOOGLE_AUTH_URL}?client_id={}&redirect_uri={}&response_type=code&scope={}&access_type=offline&prompt=consent&code_challenge={}&code_challenge_method=S256&state={}",
            url_encode(&client_id),
            url_encode(&redirect_uri),
            url_encode(CALENDAR_SCOPE),
            url_encode(&code_challenge),
            url_encode(&state),
        );

        if let Err(err) = open_browser(&auth_url) {
            self.auth_pending.store(false, Ordering::SeqCst);
            return Err(err);
        }

        let data_dir = self.data_dir.clone();
        let pending_flag = Arc::clone(&self.auth_pending);
        let err_slot = Arc::clone(&self.last_auth_error);

        thread::spawn(move || {
            let helper = CalendarClient {
                data_dir,
                auth_pending: Arc::clone(&pending_flag),
                last_auth_error: Arc::clone(&err_slot),
            };
            let outcome = run_oauth_callback(
                server,
                &state,
                &client_id,
                &client_secret,
                &redirect_uri,
                &code_verifier,
                &helper,
            );
            if let Err(msg) = outcome {
                if let Ok(mut g) = err_slot.lock() {
                    *g = msg;
                }
            }
            pending_flag.store(false, Ordering::SeqCst);
        });

        Ok(self.auth_status())
    }

    fn build_http_client(&self) -> Result<Client, String> {
        let settings = BoardSettings::load(&self.data_dir);
        let mut builder = Client::builder()
            .connect_timeout(Duration::from_secs(12))
            .timeout(Duration::from_secs(20));
        if let Some(proxy_url) = resolve_proxy_url(settings.proxy_url.as_deref()) {
            let proxy =
                reqwest::Proxy::all(&proxy_url).map_err(|e| format!("代理配置无效: {e}"))?;
            builder = builder.proxy(proxy);
        }
        builder
            .build()
            .map_err(|e| format!("初始化 HTTP 客户端失败: {e}"))
    }

    fn valid_access_token(&self, client: &Client, force_refresh: bool) -> Result<String, String> {
        let mut tok = self
            .load_stored_token()
            .ok_or_else(|| "Google Calendar 尚未授权，请先点击「授权连接」".to_string())?;
        let now = now_ms();
        if !force_refresh
            && !tok.access_token.is_empty()
            && tok.expiry_ms > now + REFRESH_MARGIN_MS
        {
            return Ok(tok.access_token);
        }
        if tok.refresh_token.is_empty() {
            return Err("访问令牌已过期且无 refresh_token，请重新授权 Google Calendar".to_string());
        }
        let (client_id, client_secret) = self.load_oauth_client()?;
        let resp = client
            .post(GOOGLE_TOKEN_URL)
            .form(&[
                ("client_id", client_id.as_str()),
                ("client_secret", client_secret.as_str()),
                ("refresh_token", tok.refresh_token.as_str()),
                ("grant_type", "refresh_token"),
            ])
            .send()
            .map_err(|e| format!("刷新 Google Calendar 令牌失败: {e}"))?;

        if !resp.status().is_success() {
            let status = resp.status();
            let body = resp.text().unwrap_or_default();
            return Err(format!(
                "Google 令牌刷新返回 HTTP {status}: {}",
                body.chars().take(240).collect::<String>()
            ));
        }
        let parsed: TokenApiResp = resp
            .json()
            .map_err(|e| format!("解析 Google 令牌响应失败: {e}"))?;
        tok.access_token = parsed.access_token;
        if let Some(rt) = parsed.refresh_token.filter(|s| !s.is_empty()) {
            tok.refresh_token = rt;
        }
        let ttl_ms = if parsed.expires_in > 0 {
            parsed.expires_in * 1000
        } else {
            3600 * 1000
        };
        tok.expiry_ms = now_ms() + ttl_ms;
        if let Some(sc) = parsed.scope.filter(|s| !s.is_empty()) {
            tok.scope = sc;
        }
        self.save_stored_token(&tok)?;
        Ok(tok.access_token)
    }

    fn list_raw_events_for_date(&self, client: &Client, iso_date: &str) -> Result<Vec<GoogleEvent>, String> {
        let (time_min, time_max) = day_bounds_rfc3339(iso_date)?;
        for attempt in 0..2 {
            let token = self.valid_access_token(client, attempt == 1)?;
            let resp = client
                .get(CALENDAR_EVENTS_API)
                .bearer_auth(&token)
                .query(&[
                    ("timeMin", time_min.as_str()),
                    ("timeMax", time_max.as_str()),
                    ("singleEvents", "true"),
                    ("orderBy", "startTime"),
                    ("maxResults", "100"),
                ])
                .send()
                .map_err(|e| format!("拉取 Google Calendar 日程失败: {e}"))?;

            if resp.status().as_u16() == 401 && attempt == 0 {
                continue;
            }
            if !resp.status().is_success() {
                let status = resp.status();
                let body = resp.text().unwrap_or_default();
                return Err(format!(
                    "Google Calendar API 返回 HTTP {status}: {}",
                    body.chars().take(240).collect::<String>()
                ));
            }
            let data: EventsListResp = resp
                .json()
                .map_err(|e| format!("解析 Google Calendar 日程列表失败: {e}"))?;
            return Ok(data.items);
        }
        Err("Google Calendar 鉴权失败，请重新授权".to_string())
    }

    pub fn sync_tasks_and_fetch_events(
        &self,
        iso_date: &str,
        tasks: &[TaskItem],
        sync_tasks: bool,
    ) -> Result<(Vec<CalendarEventItem>, usize), String> {
        let client = self.build_http_client()?;
        let raw_events = self.list_raw_events_for_date(&client, iso_date)?;
        let external_events = extract_external_events(&raw_events);

        if !sync_tasks || tasks.is_empty() {
            return Ok((external_events, 0));
        }

        // Index existing Daily Board managed events on Google Calendar for this date
        let mut remote_by_key: BTreeMap<String, (String, String)> = BTreeMap::new();
        for ev in &raw_events {
            if ev.status.as_deref() == Some("cancelled") {
                continue;
            }
            if let Some(props) = ev.extended_properties.as_ref() {
                if props.private.get("dailyBoardManaged").map(String::as_str) == Some("1") {
                    if let (Some(k), Some(ev_id)) = (props.private.get("dailyBoardKey"), ev.id.as_ref()) {
                        let summary = ev.summary.clone().unwrap_or_default();
                        remote_by_key.insert(k.clone(), (ev_id.clone(), summary));
                    }
                }
            }
        }

        let mut map = self.load_task_map();
        let mut pushed = 0usize;
        for task in tasks {
            let map_key = task_map_key(iso_date, &task.title);
            let desired_summary = format_managed_task_summary(task);
            if let Some((ev_id, cur_summary)) = remote_by_key.get(&map_key) {
                map.insert(map_key.clone(), ev_id.clone());
                if cur_summary != &desired_summary {
                    let payload = build_managed_task_payload(iso_date, task, &map_key)?;
                    if self.patch_event_raw(&client, ev_id, &payload).is_ok() {
                        pushed += 1;
                    }
                }
            } else {
                let payload = build_managed_task_payload(iso_date, task, &map_key)?;
                let created_id = self.post_event_raw(&client, &payload)?;
                map.insert(map_key, created_id);
                pushed += 1;
            }
        }
        let _ = self.save_task_map(&map);
        Ok((external_events, pushed))
    }

    pub fn upsert_task_event(&self, iso_date: &str, task: &TaskItem) -> Result<String, String> {
        let client = self.build_http_client()?;
        let map_key = task_map_key(iso_date, &task.title);
        let payload = build_managed_task_payload(iso_date, task, &map_key)?;
        let mut map = self.load_task_map();

        if let Some(existing_id) = map.get(&map_key).cloned() {
            match self.patch_event_raw(&client, &existing_id, &payload) {
                Ok(()) => return Ok(existing_id),
                Err(err) if err.contains("HTTP 404") || err.contains("HTTP 410") => {
                    // Deleted remotely; recreate cleanly below
                }
                Err(err) => return Err(err),
            }
        }

        let new_id = self.post_event_raw(&client, &payload)?;
        map.insert(map_key, new_id.clone());
        let _ = self.save_task_map(&map);
        Ok(new_id)
    }

    pub fn delete_task_event(&self, iso_date: &str, title: &str) -> Result<(), String> {
        let map_key = task_map_key(iso_date, title);
        let mut map = self.load_task_map();
        let Some(existing_id) = map.remove(&map_key) else {
            return Ok(());
        };
        let client = self.build_http_client()?;
        let url = format!("{CALENDAR_EVENTS_API}/{}", url_encode(&existing_id));
        for attempt in 0..2 {
            let token = self.valid_access_token(&client, attempt == 1)?;
            let resp = client
                .delete(&url)
                .bearer_auth(&token)
                .send()
                .map_err(|e| format!("删除 Google Calendar 任务日程失败: {e}"))?;
            let code = resp.status().as_u16();
            if code == 401 && attempt == 0 {
                continue;
            }
            if resp.status().is_success() || code == 404 || code == 410 {
                let _ = self.save_task_map(&map);
                return Ok(());
            }
            let body = resp.text().unwrap_or_default();
            return Err(format!(
                "删除 Google Calendar 任务日程返回 HTTP {code}: {}",
                body.chars().take(200).collect::<String>()
            ));
        }
        Err("删除 Google Calendar 任务日程鉴权失败".to_string())
    }

    fn post_event_raw(&self, client: &Client, payload: &serde_json::Value) -> Result<String, String> {
        for attempt in 0..2 {
            let token = self.valid_access_token(client, attempt == 1)?;
            let resp = client
                .post(CALENDAR_EVENTS_API)
                .bearer_auth(&token)
                .json(payload)
                .send()
                .map_err(|e| format!("写入 Google Calendar 日程失败: {e}"))?;
            if resp.status().as_u16() == 401 && attempt == 0 {
                continue;
            }
            if !resp.status().is_success() {
                let status = resp.status();
                let body = resp.text().unwrap_or_default();
                return Err(format!(
                    "创建 Google Calendar 日程返回 HTTP {status}: {}",
                    body.chars().take(240).collect::<String>()
                ));
            }
            let created: CreatedEventResp = resp
                .json()
                .map_err(|e| format!("解析创建日程响应失败: {e}"))?;
            return Ok(created.id);
        }
        Err("创建 Google Calendar 日程鉴权失败".to_string())
    }

    fn patch_event_raw(
        &self,
        client: &Client,
        event_id: &str,
        payload: &serde_json::Value,
    ) -> Result<(), String> {
        let url = format!("{CALENDAR_EVENTS_API}/{}", url_encode(event_id));
        for attempt in 0..2 {
            let token = self.valid_access_token(client, attempt == 1)?;
            let resp = client
                .patch(&url)
                .bearer_auth(&token)
                .json(payload)
                .send()
                .map_err(|e| format!("更新 Google Calendar 任务日程失败: {e}"))?;
            if resp.status().as_u16() == 401 && attempt == 0 {
                continue;
            }
            if !resp.status().is_success() {
                let status = resp.status();
                let body = resp.text().unwrap_or_default();
                return Err(format!(
                    "更新 Google Calendar 任务日程返回 HTTP {status}: {}",
                    body.chars().take(240).collect::<String>()
                ));
            }
            return Ok(());
        }
        Err("更新 Google Calendar 任务日程鉴权失败".to_string())
    }

    pub fn create_event(
        &self,
        iso_date: &str,
        title: &str,
        start_hhmm: Option<&str>,
        end_hhmm: Option<&str>,
    ) -> Result<(), String> {
        let client = self.build_http_client()?;
        let payload = build_create_event_payload(iso_date, title, start_hhmm, end_hhmm)?;
        let _ = self.post_event_raw(&client, &payload)?;
        Ok(())
    }
}

fn extract_external_events(items: &[GoogleEvent]) -> Vec<CalendarEventItem> {
    let mut out = Vec::new();
    for ev in items {
        if ev.status.as_deref() == Some("cancelled") {
            continue;
        }
        if ev
            .extended_properties
            .as_ref()
            .and_then(|p| p.private.get("dailyBoardManaged"))
            .map(String::as_str)
            == Some("1")
        {
            continue;
        }
        let summary = ev
            .summary
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("（无标题日程）")
            .to_string();
        let time_range = format_event_time_range(ev.start.as_ref(), ev.end.as_ref());
        out.push(CalendarEventItem {
            time_range,
            summary,
        });
    }
    out
}

pub fn task_map_key(iso_date: &str, title: &str) -> String {
    format!("{}|{}", iso_date.trim(), title.trim().to_lowercase())
}

pub fn format_managed_task_summary(task: &TaskItem) -> String {
    if task.done {
        format!("✓ [{}] {}", task.priority, task.title.trim())
    } else {
        format!("[{}] {}", task.priority, task.title.trim())
    }
}

fn build_managed_task_payload(
    iso_date: &str,
    task: &TaskItem,
    map_key: &str,
) -> Result<serde_json::Value, String> {
    let date = NaiveDate::parse_from_str(iso_date, "%Y-%m-%d")
        .map_err(|_| format!("日期格式无效: {iso_date}"))?;
    let next_day = date + chrono::Duration::days(1);
    let summary = format_managed_task_summary(task);
    let color_id = if task.done {
        "2" // Sage green = completed
    } else if task.priority.eq_ignore_ascii_case("P0") {
        "11" // Tomato red = P0 critical
    } else {
        "9" // Blueberry = P1 standard
    };
    let status_line = match (&task.done, &task.completed_at) {
        (true, Some(ts)) if !ts.is_empty() => format!("状态：已核销 ({ts})"),
        (true, _) => "状态：已核销".to_string(),
        _ => "状态：待完成".to_string(),
    };
    Ok(serde_json::json!({
        "summary": summary,
        "description": format!("{status_line}\n优先级：{}\n由 Antigravity Daily Board 自动同步", task.priority),
        "colorId": color_id,
        "transparency": "transparent",
        "start": { "date": date.format("%Y-%m-%d").to_string() },
        "end": { "date": next_day.format("%Y-%m-%d").to_string() },
        "extendedProperties": {
            "private": {
                "dailyBoardManaged": "1",
                "dailyBoardDate": iso_date,
                "dailyBoardKey": map_key
            }
        }
    }))
}

fn parse_oauth_client(raw: &str) -> Result<(String, String), String> {
    let clean = raw.trim_start_matches('\u{feff}').trim();
    let parsed: ClientSecretWrapper = serde_json::from_str(clean)
        .map_err(|_| "client_secret.json 格式无效，请粘贴完整的 Google Desktop OAuth JSON".to_string())?;
    let inner = parsed
        .installed
        .or(parsed.web)
        .ok_or_else(|| "client_secret.json 缺少 installed 或 web 节点".to_string())?;
    if inner.client_id.trim().is_empty() || inner.client_secret.trim().is_empty() {
        return Err("client_secret.json 中 client_id 或 client_secret 为空".to_string());
    }
    Ok((
        inner.client_id.trim().to_string(),
        inner.client_secret.trim().to_string(),
    ))
}

fn atomic_write_file(path: &Path, body: &str, restrict_mode: bool) -> Result<(), String> {
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, body).map_err(|e| format!("写入文件失败: {e}"))?;
    #[cfg(unix)]
    if restrict_mode {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    let _ = restrict_mode;
    if fs::rename(&tmp, path).is_err() {
        fs::write(path, body).map_err(|e| format!("覆盖文件失败: {e}"))?;
        let _ = fs::remove_file(&tmp);
    }
    Ok(())
}

fn run_oauth_callback(
    server: tiny_http::Server,
    expected_state: &str,
    client_id: &str,
    client_secret: &str,
    redirect_uri: &str,
    code_verifier: &str,
    helper: &CalendarClient,
) -> Result<(), String> {
    let deadline = SystemTime::now() + Duration::from_secs(180);
    while SystemTime::now() < deadline {
        let req = match server.recv_timeout(Duration::from_secs(2)) {
            Ok(Some(r)) => r,
            Ok(None) => continue,
            Err(e) => return Err(format!("等待 OAuth 回调出错: {e}")),
        };
        let url_str = req.url().to_string();
        if !url_str.starts_with("/callback") {
            let _ = req.respond(html_response("Not Found", 404));
            continue;
        }
        let query = url_str.split_once('?').map(|(_, q)| q).unwrap_or("");
        let mut code = None;
        let mut state = None;
        let mut oauth_err = None;
        for pair in query.split('&') {
            if let Some((k, v)) = pair.split_once('=') {
                let dv = url_decode(v);
                match k {
                    "code" => code = Some(dv),
                    "state" => state = Some(dv),
                    "error" => oauth_err = Some(dv),
                    _ => {}
                }
            }
        }
        if let Some(err) = oauth_err {
            let _ = req.respond(html_response(
                "<!doctype html><meta charset=utf-8><body style='font-family:system-ui;padding:36px;text-align:center'><h2>授权已取消或失败</h2><p>可以关闭此页面并回到 Daily Board。</p></body>",
                400,
            ));
            return Err(format!("Google OAuth 返回错误: {err}"));
        }
        if state.as_deref() != Some(expected_state) {
            let _ = req.respond(html_response("Invalid OAuth state", 400));
            return Err("OAuth state 校验不匹配".to_string());
        }
        let auth_code = match code {
            Some(c) if !c.is_empty() => c,
            _ => {
                let _ = req.respond(html_response("Missing authorization code", 400));
                return Err("回调缺少授权码".to_string());
            }
        };

        let client = helper.build_http_client()?;
        let resp = client
            .post(GOOGLE_TOKEN_URL)
            .form(&[
                ("code", auth_code.as_str()),
                ("client_id", client_id),
                ("client_secret", client_secret),
                ("redirect_uri", redirect_uri),
                ("code_verifier", code_verifier),
                ("grant_type", "authorization_code"),
            ])
            .send()
            .map_err(|e| format!("换取 Google Calendar 令牌失败: {e}"))?;

        if !resp.status().is_success() {
            let status = resp.status();
            let body = resp.text().unwrap_or_default();
            let _ = req.respond(html_response(
                "<!doctype html><meta charset=utf-8><body style='font-family:system-ui;padding:36px;text-align:center'><h2>换取令牌失败</h2><p>请返回看板查看错误信息。</p></body>",
                500,
            ));
            return Err(format!(
                "换取令牌返回 HTTP {status}: {}",
                body.chars().take(240).collect::<String>()
            ));
        }

        let parsed: TokenApiResp = resp
            .json()
            .map_err(|e| format!("解析令牌 JSON 失败: {e}"))?;
        let ttl_ms = if parsed.expires_in > 0 {
            parsed.expires_in * 1000
        } else {
            3600 * 1000
        };
        let stored = StoredToken {
            access_token: parsed.access_token,
            refresh_token: parsed.refresh_token.unwrap_or_default(),
            expiry_ms: now_ms() + ttl_ms,
            scope: parsed.scope.unwrap_or_else(|| CALENDAR_SCOPE.to_string()),
        };
        helper.save_stored_token(&stored)?;
        let html = "<!doctype html><meta charset=utf-8><body style='font-family:system-ui;padding:36px;text-align:center'><h2>Google Calendar 授权成功</h2><p>可以关闭此窗口，切回 Antigravity「Daily Board」查看实时日程。</p></body>";
        let _ = req.respond(html_response(html, 200));
        return Ok(());
    }
    Err("授权超时（3 分钟内未完成），请重新点击授权".to_string())
}

fn html_response(body: &str, code: u16) -> tiny_http::Response<std::io::Cursor<Vec<u8>>> {
    let mut r = tiny_http::Response::from_string(body.to_string()).with_status_code(code);
    if let Ok(h) = tiny_http::Header::from_bytes("Content-Type", "text/html; charset=utf-8") {
        r.add_header(h);
    }
    r
}

fn resolve_proxy_url(configured: Option<&str>) -> Option<String> {
    if let Some(cfg) = configured.map(str::trim).filter(|s| !s.is_empty()) {
        if cfg.eq_ignore_ascii_case("direct") || cfg.eq_ignore_ascii_case("none") {
            return None;
        }
        return Some(cfg.to_string());
    }
    for key in [
        "DAILY_BOARD_PROXY",
        "HTTPS_PROXY",
        "https_proxy",
        "HTTP_PROXY",
        "http_proxy",
        "ALL_PROXY",
    ] {
        if let Ok(val) = env::var(key) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    let addr: SocketAddr = "127.0.0.1:7890".parse().ok()?;
    if TcpStream::connect_timeout(&addr, Duration::from_millis(80)).is_ok() {
        return Some(DEFAULT_LOCAL_PROXY.to_string());
    }
    None
}

fn open_browser(url: &str) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        let system_root = env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
        let rundll = PathBuf::from(system_root)
            .join("System32")
            .join("rundll32.exe");
        // Avoid cmd.exe which truncates OAuth URLs at '&'
        Command::new(rundll)
            .args(["url.dll,FileProtocolHandler", url])
            .spawn()
            .map_err(|e| format!("打开系统浏览器失败: {e}"))?;
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("open")
            .arg(url)
            .spawn()
            .map_err(|e| format!("打开系统浏览器失败: {e}"))?;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        Command::new("xdg-open")
            .arg(url)
            .spawn()
            .map_err(|e| format!("打开系统浏览器失败: {e}"))?;
    }
    Ok(())
}

fn day_bounds_rfc3339(iso_date: &str) -> Result<(String, String), String> {
    let date = NaiveDate::parse_from_str(iso_date, "%Y-%m-%d")
        .map_err(|_| format!("日期格式无效: {iso_date}"))?;
    let start_naive = date
        .and_hms_opt(0, 0, 0)
        .ok_or_else(|| "构造开始时间失败".to_string())?;
    let end_naive = date
        .and_hms_opt(23, 59, 59)
        .ok_or_else(|| "构造结束时间失败".to_string())?;
    let start_dt = Local
        .from_local_datetime(&start_naive)
        .single()
        .ok_or_else(|| "本地时区转换失败".to_string())?;
    let end_dt = Local
        .from_local_datetime(&end_naive)
        .single()
        .ok_or_else(|| "本地时区转换失败".to_string())?;
    Ok((start_dt.to_rfc3339(), end_dt.to_rfc3339()))
}

fn build_create_event_payload(
    iso_date: &str,
    title: &str,
    start_hhmm: Option<&str>,
    end_hhmm: Option<&str>,
) -> Result<serde_json::Value, String> {
    let date = NaiveDate::parse_from_str(iso_date, "%Y-%m-%d")
        .map_err(|_| format!("日期格式无效: {iso_date}"))?;
    match start_hhmm.map(str::trim).filter(|s| !s.is_empty()) {
        Some(start_str) => {
            let st = NaiveTime::parse_from_str(start_str, "%H:%M")
                .map_err(|_| format!("开始时间格式无效 '{start_str}'，应为 HH:MM"))?;
            let et = match end_hhmm.map(str::trim).filter(|s| !s.is_empty()) {
                Some(end_str) => NaiveTime::parse_from_str(end_str, "%H:%M")
                    .map_err(|_| format!("结束时间格式无效 '{end_str}'，应为 HH:MM"))?,
                None => st + chrono::Duration::hours(1),
            };
            let start_dt = Local
                .from_local_datetime(&date.and_time(st))
                .single()
                .ok_or_else(|| "开始时间本地时区转换失败".to_string())?;
            let end_dt = Local
                .from_local_datetime(&date.and_time(et))
                .single()
                .ok_or_else(|| "结束时间本地时区转换失败".to_string())?;
            Ok(serde_json::json!({
                "summary": title.trim(),
                "start": { "dateTime": start_dt.to_rfc3339() },
                "end": { "dateTime": end_dt.to_rfc3339() }
            }))
        }
        None => {
            let next_day = date + chrono::Duration::days(1);
            Ok(serde_json::json!({
                "summary": title.trim(),
                "start": { "date": date.format("%Y-%m-%d").to_string() },
                "end": { "date": next_day.format("%Y-%m-%d").to_string() }
            }))
        }
    }
}

fn format_event_time_range(
    start: Option<&GoogleEventTime>,
    end: Option<&GoogleEventTime>,
) -> String {
    let s_dt = start.and_then(|t| t.date_time.as_deref());
    let e_dt = end.and_then(|t| t.date_time.as_deref());
    match (s_dt, e_dt) {
        (Some(s), Some(e)) => {
            let s_hm = extract_local_hhmm(s);
            let e_hm = extract_local_hhmm(e);
            format!("{s_hm}-{e_hm}")
        }
        (Some(s), None) => extract_local_hhmm(s),
        _ => {
            if start.and_then(|t| t.date.as_deref()).is_some() {
                "全天".to_string()
            } else {
                "待定".to_string()
            }
        }
    }
}

fn extract_local_hhmm(rfc3339: &str) -> String {
    DateTime::parse_from_rfc3339(rfc3339)
        .map(|dt| dt.with_timezone(&Local).format("%H:%M").to_string())
        .unwrap_or_else(|_| rfc3339.chars().take(16).collect())
}

fn random_urlsafe(bytes_len: usize) -> String {
    let mut buf = vec![0u8; bytes_len];
    rand::thread_rng().fill_bytes(&mut buf);
    URL_SAFE_NO_PAD.encode(&buf)
}

fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => {
                out.push_str(&format!("%{b:02X}"));
            }
        }
    }
    out
}

fn url_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_and_decodes_url_roundtrip() {
        let orig = "https://www.googleapis.com/auth/calendar.events";
        assert_eq!(url_decode(&url_encode(orig)), orig);
    }

    #[test]
    fn builds_timed_and_allday_event_payloads() {
        let timed =
            build_create_event_payload("2026-12-17", "评审", Some("14:00"), Some("15:30")).unwrap();
        assert_eq!(timed["summary"], "评审");
        assert!(timed["start"]["dateTime"]
            .as_str()
            .unwrap()
            .contains("2026-12-17T14:00:00"));
        assert!(timed["end"]["dateTime"]
            .as_str()
            .unwrap()
            .contains("2026-12-17T15:30:00"));

        let allday = build_create_event_payload("2026-12-17", "休假", None, None).unwrap();
        assert_eq!(allday["start"]["date"], "2026-12-17");
        assert_eq!(allday["end"]["date"], "2026-12-18");
    }

    #[test]
    fn builds_managed_task_payload_and_filters_managed_events() {
        let todo_task = TaskItem {
            id: "t1".to_string(),
            title: "核心压测".to_string(),
            priority: "P0".to_string(),
            done: false,
            completed_at: None,
        };
        let p = build_managed_task_payload("2026-12-17", &todo_task, "2026-12-17|核心压测").unwrap();
        assert_eq!(p["summary"], "[P0] 核心压测");
        assert_eq!(p["colorId"], "11");
        assert_eq!(p["extendedProperties"]["private"]["dailyBoardManaged"], "1");

        let done_task = TaskItem {
            done: true,
            completed_at: Some("18:30".to_string()),
            ..todo_task
        };
        let p2 = build_managed_task_payload("2026-12-17", &done_task, "2026-12-17|核心压测").unwrap();
        assert_eq!(p2["summary"], "✓ [P0] 核心压测");
        assert_eq!(p2["colorId"], "2");

        let mut priv_map = BTreeMap::new();
        priv_map.insert("dailyBoardManaged".to_string(), "1".to_string());
        let events = vec![
            GoogleEvent {
                id: Some("e1".to_string()),
                summary: Some("[P0] 核心压测".to_string()),
                start: Some(GoogleEventTime { date_time: None, date: Some("2026-12-17".to_string()) }),
                end: Some(GoogleEventTime { date_time: None, date: Some("2026-12-18".to_string()) }),
                status: Some("confirmed".to_string()),
                extended_properties: Some(GoogleExtendedProps { private: priv_map }),
            },
            GoogleEvent {
                id: Some("e2".to_string()),
                summary: Some("周会".to_string()),
                start: Some(GoogleEventTime { date_time: None, date: Some("2026-12-17".to_string()) }),
                end: Some(GoogleEventTime { date_time: None, date: Some("2026-12-18".to_string()) }),
                status: Some("confirmed".to_string()),
                extended_properties: None,
            },
        ];
        let ext = extract_external_events(&events);
        assert_eq!(ext.len(), 1);
        assert_eq!(ext[0].summary, "周会");
    }

    #[test]
    fn validates_and_saves_oauth_client_json() {
        let base = env::temp_dir().join(format!("daily_board_cal_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let client = CalendarClient::new(base.clone());
        assert!(!client.has_client_secret());
        assert!(client.save_oauth_client_json("{}").is_err());

        let valid = "\u{feff}{\"installed\":{\"client_id\":\"demo-id\",\"client_secret\":\"demo-sec\"}}";
        let st = client.save_oauth_client_json(valid).unwrap();
        assert!(st.has_client_secret);
        assert!(!st.authorized);
        let _ = fs::remove_dir_all(&base);
    }
}
