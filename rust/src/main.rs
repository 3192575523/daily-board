mod calendar;
mod markdown;
mod settings;

use calendar::CalendarClient;
use markdown::{
    find_task_index, load_or_create_day, normalize_date, now_hhmm, now_ymd_hm, previous_date,
    save_day, today_iso, DailyDocument, TaskItem,
};
use serde_json::{json, Value};
use settings::BoardSettings;
use std::env;
use std::fs;
use std::io::{self, BufRead, Write};
use std::path::PathBuf;

const APP_URI: &str = "ui://daily-board/app.html";
const APP_MIME: &str = "text/html;profile=mcp-app";
const EMBEDDED_HTML: &str = include_str!("../assets/mcp-app.html");

struct ServerState {
    data_dir: PathBuf,
    cli_or_env_daily_dir: Option<PathBuf>,
    calendar: CalendarClient,
}

impl ServerState {
    fn from_args() -> Self {
        let mut data_dir: Option<PathBuf> = None;
        let mut daily_dir: Option<PathBuf> = None;
        let mut args = env::args().skip(1);
        while let Some(arg) = args.next() {
            if let Some(val) = arg
                .strip_prefix("--data-dir=")
                .or_else(|| arg.strip_prefix("--data_dir="))
            {
                data_dir = Some(PathBuf::from(val));
            } else if arg == "--data-dir" || arg == "--data_dir" {
                if let Some(val) = args.next() {
                    data_dir = Some(PathBuf::from(val));
                }
            } else if let Some(val) = arg.strip_prefix("--daily-dir=") {
                daily_dir = Some(PathBuf::from(val));
            } else if arg == "--daily-dir" {
                if let Some(val) = args.next() {
                    daily_dir = Some(PathBuf::from(val));
                }
            }
        }

        let resolved_daily = daily_dir.or_else(|| {
            env::var("DAILY_BOARD_DIR")
                .ok()
                .filter(|s| !s.trim().is_empty())
                .map(PathBuf::from)
        });

        let resolved_data = data_dir
            .or_else(|| {
                env::var("DAILY_BOARD_DATA_DIR")
                    .ok()
                    .filter(|s| !s.trim().is_empty())
                    .map(PathBuf::from)
            })
            .unwrap_or_else(|| {
                let home = env::var("USERPROFILE")
                    .or_else(|_| env::var("HOME"))
                    .unwrap_or_else(|_| ".".to_string());
                PathBuf::from(home)
                    .join(".gemini")
                    .join("antigravity")
                    .join("plugin_data")
                    .join("daily-board")
            });

        Self {
            calendar: CalendarClient::new(resolved_data.clone()),
            data_dir: resolved_data,
            cli_or_env_daily_dir: resolved_daily,
        }
    }

    fn current_settings(&self) -> BoardSettings {
        BoardSettings::load(&self.data_dir)
    }

    fn effective_daily_dir(&self) -> PathBuf {
        self.current_settings()
            .effective_daily_dir(&self.data_dir, self.cli_or_env_daily_dir.as_deref())
    }

    fn settings_payload(&self) -> Value {
        let s = self.current_settings();
        let effective_dir = s.effective_daily_dir(&self.data_dir, self.cli_or_env_daily_dir.as_deref());
        json!({
            "dailyDir": s.daily_dir.unwrap_or_default(),
            "effectiveDailyDir": effective_dir.to_string_lossy(),
            "defaultDailyDir": self.data_dir.join("daily").to_string_lossy(),
            "calendarAccount": s.calendar_account.unwrap_or_default(),
            "proxyUrl": s.proxy_url.unwrap_or_default(),
            "syncTasksToCalendar": s.sync_tasks_to_calendar,
            "dataDir": self.data_dir.to_string_lossy(),
            "calendarAuth": self.calendar.auth_status(),
        })
    }

    fn build_day_payload(&self, doc: &DailyDocument, file_path: &PathBuf, extra: Option<Value>) -> Value {
        let stats = doc.stats();
        let mut obj = json!({
            "date": doc.date,
            "today": today_iso(),
            "filePath": file_path.to_string_lossy(),
            "dailyDir": self.effective_daily_dir().to_string_lossy(),
            "version": doc.content_version(),
            "tasks": doc.tasks,
            "events": doc.events,
            "stats": stats,
            "calendarAuth": self.calendar.auth_status(),
        });
        if let (Some(map), Some(extra_map)) =
            (obj.as_object_mut(), extra.and_then(|v| v.as_object().cloned()))
        {
            for (k, v) in extra_map {
                map.insert(k, v);
            }
        }
        obj
    }

    fn summarize_day(&self, doc: &DailyDocument, headline: Option<&str>) -> String {
        let stats = doc.stats();
        let mut lines = Vec::new();
        if let Some(h) = headline {
            lines.push(h.to_string());
        }
        lines.push(format!(
            "日期：{} | 今日进度：已完成 {} / {}（还剩 {} 项，{}%）",
            doc.date, stats.done, stats.total, stats.todo, stats.percent
        ));
        if !doc.events.is_empty() {
            lines.push("今日日程：".to_string());
            for ev in &doc.events {
                lines.push(format!("  - [{}] {}", ev.time_range, ev.summary));
            }
        }
        let pending: Vec<&TaskItem> = doc.tasks.iter().filter(|t| !t.done).collect();
        if pending.is_empty() {
            lines.push(if stats.total == 0 {
                "待办：暂无录入任务".to_string()
            } else {
                "待办：当日全部任务已核销完成".to_string()
            });
        } else {
            lines.push("待核销任务：".to_string());
            for t in pending {
                lines.push(format!("  - [{}] [{}] {}", t.id, t.priority, t.title));
            }
        }
        lines.join("\n")
    }

    fn should_sync_tasks_to_calendar(&self) -> bool {
        self.current_settings().sync_tasks_to_calendar && self.calendar.auth_status().authorized
    }

    fn load_with_optional_auto_cal_sync(
        &self,
        date: &str,
        force_cal_sync: bool,
    ) -> Result<(DailyDocument, PathBuf, usize), String> {
        let daily_dir = self.effective_daily_dir();
        let settings = self.current_settings();
        let account = settings.effective_calendar_account();
        let (mut doc, mut path) = load_or_create_day(&daily_dir, date, &account)
            .map_err(|e| format!("读取任务清单失败: {e}"))?;
        let should_sync =
            force_cal_sync || (self.calendar.auth_status().authorized && doc.synced_at.is_none());
        let mut pushed_tasks = 0usize;
        if should_sync {
            match self.calendar.sync_tasks_and_fetch_events(
                date,
                &doc.tasks,
                settings.sync_tasks_to_calendar,
            ) {
                Ok((events, pushed)) => {
                    doc.events = events;
                    doc.synced_at = Some(now_ymd_hm());
                    pushed_tasks = pushed;
                    path = save_day(&daily_dir, &mut doc)
                        .map_err(|e| format!("保存同步日程失败: {e}"))?;
                }
                Err(err) if force_cal_sync => return Err(err),
                Err(_) => {}
            }
        }
        Ok((doc, path, pushed_tasks))
    }

    fn handle_tool_call(&self, name: &str, args: &Value) -> Value {
        let result = match name {
            "open_daily_board" | "daily_get_day" => self.tool_get_day(args, false),
            "daily_sync_calendar" => self.tool_get_day(args, true),
            "daily_add_task" => self.tool_add_task(args),
            "daily_toggle_task" => self.tool_toggle_task(args),
            "daily_delete_task" => self.tool_delete_task(args),
            "daily_carry_over" => self.tool_carry_over(args),
            "daily_add_calendar_event" => self.tool_add_calendar_event(args),
            "daily_calendar_auth" => self.tool_calendar_auth(args),
            "daily_get_settings" => self.tool_get_settings(),
            "daily_update_settings" => self.tool_update_settings(args),
            _ => Err(format!("未知工具: {name}")),
        };

        match result {
            Ok((text, structured)) => json!({
                "content": [{ "type": "text", "text": text }],
                "structuredContent": structured,
                "isError": false
            }),
            Err(err) => json!({
                "content": [{ "type": "text", "text": err }],
                "isError": true
            }),
        }
    }

    fn tool_get_day(&self, args: &Value, force_cal_sync: bool) -> Result<(String, Value), String> {
        let date = normalize_date(args.get("date").and_then(Value::as_str))?;
        let (doc, path, pushed_tasks) = self.load_with_optional_auto_cal_sync(&date, force_cal_sync)?;
        let headline = if force_cal_sync {
            if pushed_tasks > 0 {
                Some(format!(
                    "已直连同步 Google Calendar 最新日程，并将 {pushed_tasks} 项任务同步为手机日历全天日程。"
                ))
            } else {
                Some("已从 Google Calendar 直连同步最新日程。".to_string())
            }
        } else {
            None
        };
        let text = self.summarize_day(&doc, headline.as_deref());
        let sc = self.build_day_payload(&doc, &path, Some(json!({ "pushedTasks": pushed_tasks })));
        Ok((text, sc))
    }

    fn tool_add_task(&self, args: &Value) -> Result<(String, Value), String> {
        let date = normalize_date(args.get("date").and_then(Value::as_str))?;
        let prio_raw = args.get("priority").and_then(Value::as_str).unwrap_or("P1");
        let priority = if prio_raw.eq_ignore_ascii_case("P0") {
            "P0".to_string()
        } else {
            "P1".to_string()
        };

        let mut titles: Vec<String> = Vec::new();
        if let Some(t) = args.get("title").and_then(Value::as_str) {
            let trimmed = t.trim();
            if !trimmed.is_empty() {
                titles.push(trimmed.to_string());
            }
        }
        if let Some(arr) = args.get("titles").and_then(Value::as_array) {
            for item in arr {
                if let Some(s) = item.as_str() {
                    let trimmed = s.trim();
                    if !trimmed.is_empty() {
                        titles.push(trimmed.to_string());
                    }
                }
            }
        }
        if titles.is_empty() {
            return Err("请提供要添加的任务标题 (title 或 titles)".to_string());
        }

        let daily_dir = self.effective_daily_dir();
        let account = self.current_settings().effective_calendar_account();
        let (mut doc, _) = load_or_create_day(&daily_dir, &date, &account)
            .map_err(|e| format!("读取任务清单失败: {e}"))?;
        let added_count = titles.len();
        let start_idx = doc.tasks.len();
        for title in titles {
            doc.tasks.push(TaskItem {
                id: String::new(),
                title,
                priority: priority.clone(),
                done: false,
                completed_at: None,
            });
        }
        let path = save_day(&daily_dir, &mut doc).map_err(|e| format!("保存任务失败: {e}"))?;

        let mut synced_cal = 0usize;
        let mut cal_warn: Option<String> = None;
        if self.should_sync_tasks_to_calendar() {
            for task in &doc.tasks[start_idx..] {
                match self.calendar.upsert_task_event(&date, task) {
                    Ok(_) => synced_cal += 1,
                    Err(e) => cal_warn = Some(e),
                }
            }
        }

        let headline = if synced_cal > 0 {
            format!("已添加 {added_count} 项 [{priority}] 任务，并同步写入 Google 日历（{synced_cal} 项）。")
        } else {
            format!("已添加 {added_count} 项 [{priority}] 任务。")
        };
        let text = self.summarize_day(&doc, Some(&headline));
        let sc = self.build_day_payload(
            &doc,
            &path,
            Some(json!({ "calendarSyncedCount": synced_cal, "calendarSyncWarning": cal_warn })),
        );
        Ok((text, sc))
    }

    fn tool_toggle_task(&self, args: &Value) -> Result<(String, Value), String> {
        let date = normalize_date(args.get("date").and_then(Value::as_str))?;
        let id = args.get("id").and_then(Value::as_str);
        let query = args.get("query").and_then(Value::as_str);
        let explicit_done = args.get("done").and_then(Value::as_bool);

        let daily_dir = self.effective_daily_dir();
        let account = self.current_settings().effective_calendar_account();
        let (mut doc, _) = load_or_create_day(&daily_dir, &date, &account)
            .map_err(|e| format!("读取任务清单失败: {e}"))?;
        let idx = find_task_index(&doc, id, query)
            .ok_or_else(|| "未找到匹配的任务（请检查任务 id 或关键词）".to_string())?;

        let new_done = explicit_done.unwrap_or(!doc.tasks[idx].done);
        doc.tasks[idx].done = new_done;
        doc.tasks[idx].completed_at = if new_done { Some(now_hhmm()) } else { None };
        let updated_task = doc.tasks[idx].clone();
        let path =
            save_day(&daily_dir, &mut doc).map_err(|e| format!("保存核销状态失败: {e}"))?;

        let mut cal_synced = false;
        let mut cal_warn: Option<String> = None;
        if self.should_sync_tasks_to_calendar() {
            match self.calendar.upsert_task_event(&date, &updated_task) {
                Ok(_) => cal_synced = true,
                Err(e) => cal_warn = Some(e),
            }
        }

        let headline = if new_done {
            format!(
                "已核销任务：{}{}。",
                updated_task.title,
                if cal_synced { "（已同步更新 Google 日历）" } else { "" }
            )
        } else {
            format!(
                "已撤销核销：{}{}。",
                updated_task.title,
                if cal_synced { "（已同步还原 Google 日历）" } else { "" }
            )
        };
        let text = self.summarize_day(&doc, Some(&headline));
        let sc = self.build_day_payload(
            &doc,
            &path,
            Some(json!({ "calendarSynced": cal_synced, "calendarSyncWarning": cal_warn })),
        );
        Ok((text, sc))
    }

    fn tool_delete_task(&self, args: &Value) -> Result<(String, Value), String> {
        let date = normalize_date(args.get("date").and_then(Value::as_str))?;
        let id = args.get("id").and_then(Value::as_str);
        let query = args.get("query").and_then(Value::as_str);

        let daily_dir = self.effective_daily_dir();
        let account = self.current_settings().effective_calendar_account();
        let (mut doc, _) = load_or_create_day(&daily_dir, &date, &account)
            .map_err(|e| format!("读取任务清单失败: {e}"))?;
        let idx = find_task_index(&doc, id, query)
            .ok_or_else(|| "未找到要删除的任务".to_string())?;
        let removed = doc.tasks.remove(idx);
        let path =
            save_day(&daily_dir, &mut doc).map_err(|e| format!("保存删除结果失败: {e}"))?;

        let mut cal_warn: Option<String> = None;
        if self.should_sync_tasks_to_calendar() {
            if let Err(e) = self.calendar.delete_task_event(&date, &removed.title) {
                cal_warn = Some(e);
            }
        }

        let headline = format!("已删除任务：{}", removed.title);
        let text = self.summarize_day(&doc, Some(&headline));
        let sc = self.build_day_payload(&doc, &path, Some(json!({ "calendarSyncWarning": cal_warn })));
        Ok((text, sc))
    }

    fn tool_carry_over(&self, args: &Value) -> Result<(String, Value), String> {
        let to_date = normalize_date(
            args.get("to_date")
                .or_else(|| args.get("date"))
                .and_then(Value::as_str),
        )?;
        let from_date = match args.get("from_date").and_then(Value::as_str) {
            Some(s) if !s.trim().is_empty() => normalize_date(Some(s))?,
            _ => previous_date(&to_date)?,
        };

        let daily_dir = self.effective_daily_dir();
        let account = self.current_settings().effective_calendar_account();
        let (prev_doc, _) = load_or_create_day(&daily_dir, &from_date, &account)
            .map_err(|e| format!("读取前一天清单失败: {e}"))?;
        let (mut target_doc, _) = load_or_create_day(&daily_dir, &to_date, &account)
            .map_err(|e| format!("读取目标清单失败: {e}"))?;

        let start_idx = target_doc.tasks.len();
        let mut carried = 0usize;
        for t in prev_doc.tasks.into_iter().filter(|t| !t.done) {
            let exists = target_doc
                .tasks
                .iter()
                .any(|existing| existing.title.eq_ignore_ascii_case(&t.title));
            if !exists {
                target_doc.tasks.push(TaskItem {
                    id: String::new(),
                    title: t.title,
                    priority: t.priority,
                    done: false,
                    completed_at: None,
                });
                carried += 1;
            }
        }
        let path =
            save_day(&daily_dir, &mut target_doc).map_err(|e| format!("保存结转结果失败: {e}"))?;

        if carried > 0 && self.should_sync_tasks_to_calendar() {
            for task in &target_doc.tasks[start_idx..] {
                let _ = self.calendar.upsert_task_event(&to_date, task);
            }
        }

        let headline = format!("从 {from_date} 结转了 {carried} 项未完成任务到 {to_date}。");
        let text = self.summarize_day(&target_doc, Some(&headline));
        let sc = self.build_day_payload(&target_doc, &path, Some(json!({ "carriedCount": carried })));
        Ok((text, sc))
    }

    fn tool_add_calendar_event(&self, args: &Value) -> Result<(String, Value), String> {
        let date = normalize_date(args.get("date").and_then(Value::as_str))?;
        let title = args
            .get("title")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "请提供日程标题 (title)".to_string())?;
        let start_time = args.get("start_time").and_then(Value::as_str);
        let end_time = args.get("end_time").and_then(Value::as_str);

        self.calendar
            .create_event(&date, title, start_time, end_time)?;
        let (doc, path, _) = self.load_with_optional_auto_cal_sync(&date, true)?;
        let headline = format!("已写入 Google Calendar 日程「{title}」并刷新看板。");
        let text = self.summarize_day(&doc, Some(&headline));
        let sc = self.build_day_payload(&doc, &path, None);
        Ok((text, sc))
    }

    fn tool_calendar_auth(&self, args: &Value) -> Result<(String, Value), String> {
        let action = args
            .get("action")
            .and_then(Value::as_str)
            .unwrap_or("status");
        let status = match action {
            "start" => self.calendar.start_oauth_pkce()?,
            "disconnect" => self.calendar.disconnect()?,
            _ => self.calendar.auth_status(),
        };
        let text = format!(
            "Google Calendar 授权状态：authorized={}, pending={}, hasClientSecret={} ({})",
            status.authorized, status.pending, status.has_client_secret, status.message
        );
        Ok((text, json!({ "calendarAuth": status })))
    }

    fn tool_get_settings(&self) -> Result<(String, Value), String> {
        let sc = self.settings_payload();
        let text = format!(
            "当前任务目录：{} | Google Calendar 凭证就绪：{} | 已授权：{}",
            sc["effectiveDailyDir"].as_str().unwrap_or(""),
            sc["calendarAuth"]["hasClientSecret"].as_bool().unwrap_or(false),
            sc["calendarAuth"]["authorized"].as_bool().unwrap_or(false),
        );
        Ok((text, sc))
    }

    fn tool_update_settings(&self, args: &Value) -> Result<(String, Value), String> {
        let mut settings = self.current_settings();
        if let Some(v) = args.get("dailyDir").or_else(|| args.get("daily_dir")) {
            let trimmed = v.as_str().unwrap_or("").trim().to_string();
            settings.daily_dir = if trimmed.is_empty() { None } else { Some(trimmed) };
        }
        if let Some(v) = args
            .get("calendarAccount")
            .or_else(|| args.get("calendar_account"))
        {
            let trimmed = v.as_str().unwrap_or("").trim().to_string();
            settings.calendar_account = if trimmed.is_empty() {
                None
            } else {
                Some(trimmed)
            };
        }
        if let Some(v) = args.get("proxyUrl").or_else(|| args.get("proxy_url")) {
            let trimmed = v.as_str().unwrap_or("").trim().to_string();
            settings.proxy_url = if trimmed.is_empty() { None } else { Some(trimmed) };
        }
        if let Some(sync_flag) = args
            .get("syncTasksToCalendar")
            .or_else(|| args.get("sync_tasks_to_calendar"))
            .and_then(Value::as_bool)
        {
            settings.sync_tasks_to_calendar = sync_flag;
        }
        settings.save(&self.data_dir)?;

        if let Some(raw_oauth) = args
            .get("oauthClientJson")
            .or_else(|| args.get("oauth_client_json"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            self.calendar.save_oauth_client_json(raw_oauth)?;
        }
        if args
            .get("disconnectCalendar")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            self.calendar.disconnect()?;
        }

        let sc = self.settings_payload();
        let text = format!(
            "设置已更新。当前任务目录：{}",
            sc["effectiveDailyDir"].as_str().unwrap_or("")
        );
        Ok((text, sc))
    }
}

fn tool_definitions() -> Value {
    json!([
        {
            "name": "open_daily_board",
            "title": "打开今日任务看板",
            "description": "打开或刷新 Daily Board 今日任务看板并读取指定日期（默认今天）的任务进度与 Google Calendar 日程。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "date": { "type": "string", "description": "可选日期 YYYY-MM-DD，留空默认为今天" }
                }
            },
            "_meta": {
                "ui": { "resourceUri": APP_URI },
                "com.google.antigravity/ui": {
                    "entrypoints": [
                        { "type": "aux_pane", "title": "Daily Board", "hideFloatingComposer": true }
                    ]
                }
            }
        },
        {
            "name": "daily_get_day",
            "title": "查询当日任务与进度",
            "description": "读取指定日期（默认今天）的任务列表、已完成/待核销进度统计及已同步的 Google Calendar 日程。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "date": { "type": "string", "description": "YYYY-MM-DD，留空默认今天" }
                }
            }
        },
        {
            "name": "daily_add_task",
            "title": "添加当日任务",
            "description": "向指定日期（默认今天）的 Markdown 任务清单添加一个或多个待办任务，看板与右侧概览实时可见。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "date": { "type": "string", "description": "YYYY-MM-DD，留空默认今天" },
                    "title": { "type": "string", "description": "单个任务标题" },
                    "titles": { "type": "array", "items": { "type": "string" }, "description": "批量添加的任务标题列表" },
                    "priority": { "type": "string", "enum": ["P0", "P1"], "description": "优先级：P0(核心必做) 或 P1(普通待办，默认)" }
                }
            }
        },
        {
            "name": "daily_toggle_task",
            "title": "核销或撤销核销任务",
            "description": "按任务 ID（如 t1）或标题关键词将当日任务标记为已完成（核销）或撤销核销。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "date": { "type": "string", "description": "YYYY-MM-DD，留空默认今天" },
                    "id": { "type": "string", "description": "任务 ID（如 t1）" },
                    "query": { "type": "string", "description": "任务标题关键词（未传 id 时用于匹配）" },
                    "done": { "type": "boolean", "description": "可选：true=核销完成，false=撤销核销；省略则取反" }
                }
            }
        },
        {
            "name": "daily_delete_task",
            "title": "删除当日任务",
            "description": "按任务 ID 或关键词删除指定日期的任务。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "date": { "type": "string", "description": "YYYY-MM-DD，留空默认今天" },
                    "id": { "type": "string", "description": "任务 ID" },
                    "query": { "type": "string", "description": "任务关键词" }
                }
            }
        },
        {
            "name": "daily_carry_over",
            "title": "结转昨日未完成任务",
            "description": "将前一天（或指定 from_date）中所有未完成任务自动结转到今天（或 to_date），自动去重。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "from_date": { "type": "string", "description": "来源日期 YYYY-MM-DD，默认 to_date 前一天" },
                    "to_date": { "type": "string", "description": "目标日期 YYYY-MM-DD，默认今天" }
                }
            }
        },
        {
            "name": "daily_sync_calendar",
            "title": "直连同步 Google Calendar 日程",
            "description": "直连 Google Calendar API v3 拉取指定日期（默认今天）的最新日程并写入当日清单与看板。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "date": { "type": "string", "description": "YYYY-MM-DD，留空默认今天" }
                }
            }
        },
        {
            "name": "daily_add_calendar_event",
            "title": "写入 Google Calendar 日程",
            "description": "直接向 Google Calendar 主日历创建一条新日程（支持时间段或全天）并刷新今日看板。",
            "inputSchema": {
                "type": "object",
                "required": ["title"],
                "properties": {
                    "date": { "type": "string", "description": "YYYY-MM-DD，留空默认今天" },
                    "title": { "type": "string", "description": "日程标题" },
                    "start_time": { "type": "string", "description": "可选开始时间 HH:MM（省略则为全天日程）" },
                    "end_time": { "type": "string", "description": "可选结束时间 HH:MM（默认开始时间+1小时）" }
                }
            }
        },
        {
            "name": "daily_calendar_auth",
            "title": "管理 Google Calendar 直连授权",
            "description": "查询 Google Calendar 授权状态、启动本地浏览器 PKCE OAuth 授权或断开当前授权。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["status", "start", "disconnect"], "description": "status=查状态，start=拉起浏览器授权，disconnect=清除令牌" }
                }
            }
        },
        {
            "name": "daily_get_settings",
            "title": "查看 Daily Board 配置",
            "description": "读取当前 Markdown 任务目录、代理配置与 Google Calendar 凭证就绪状态（不含任何明文密钥）。",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "daily_update_settings",
            "title": "更新 Daily Board 配置",
            "description": "更新自定义 Markdown/Obsidian 任务目录、可选代理地址或导入用户自己的 Google Desktop OAuth JSON。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "dailyDir": { "type": "string", "description": "自定义 Markdown 任务目录路径（留空恢复插件默认目录）" },
                    "calendarAccount": { "type": "string", "description": "可选日历标签（默认 primary）" },
                    "proxyUrl": { "type": "string", "description": "可选代理地址（如 http://127.0.0.1:7890；填 direct 禁用代理；留空自动探测）" },
                    "syncTasksToCalendar": { "type": "boolean", "description": "是否自动把每日任务增/核销/删同步为 Google Calendar 全天日程（默认 true）" },
                    "disconnectCalendar": { "type": "boolean", "description": "设为 true 可清除本地 Google Calendar 授权令牌" }
                }
            }
        }
    ])
}

fn load_app_html() -> String {
    if let Ok(path) = env::var("DAILY_BOARD_HTML") {
        if let Ok(custom) = fs::read_to_string(path.trim()) {
            if !custom.is_empty() {
                return custom;
            }
        }
    }
    EMBEDDED_HTML.to_string()
}

fn handle_jsonrpc(state: &ServerState, msg: &Value) -> Option<Value> {
    let id = msg.get("id").cloned();
    let method = msg.get("method").and_then(Value::as_str).unwrap_or("");

    if id.is_none() || id.as_ref().is_some_and(Value::is_null) {
        return None;
    }
    let req_id = id.unwrap_or(Value::Null);

    let reply = match method {
        "initialize" => json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {
                "protocolVersion": "2025-03-26",
                "capabilities": {
                    "tools": {},
                    "resources": {}
                },
                "serverInfo": {
                    "name": "daily-board",
                    "version": env!("CARGO_PKG_VERSION")
                }
            }
        }),
        "ping" => json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {}
        }),
        "tools/list" => json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {
                "tools": tool_definitions()
            }
        }),
        "resources/list" => json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {
                "resources": [
                    {
                        "uri": APP_URI,
                        "name": "Daily Board",
                        "description": "Markdown 每日待办核销与 Google Calendar 日程看板 UI",
                        "mimeType": APP_MIME,
                        "_meta": {
                            "ui": { "prefersBorder": false }
                        }
                    }
                ]
            }
        }),
        "resources/read" => {
            let uri = msg
                .pointer("/params/uri")
                .and_then(Value::as_str)
                .unwrap_or("");
            if uri == APP_URI {
                json!({
                    "jsonrpc": "2.0",
                    "id": req_id,
                    "result": {
                        "contents": [
                            {
                                "uri": APP_URI,
                                "mimeType": APP_MIME,
                                "text": load_app_html(),
                                "_meta": {
                                    "ui": { "prefersBorder": false }
                                }
                            }
                        ]
                    }
                })
            } else {
                json!({
                    "jsonrpc": "2.0",
                    "id": req_id,
                    "error": { "code": -32602, "message": format!("Unknown resource URI: {uri}") }
                })
            }
        }
        "tools/call" => {
            let tool_name = msg
                .pointer("/params/name")
                .and_then(Value::as_str)
                .unwrap_or("");
            let args = msg
                .pointer("/params/arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            let res = state.handle_tool_call(tool_name, &args);
            json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "result": res
            })
        }
        _ => json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "error": { "code": -32601, "message": format!("Method not found: {method}") }
        }),
    };

    Some(reply)
}

fn main() {
    let state = ServerState::from_args();
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = stdout.lock();

    for line_res in stdin.lock().lines() {
        let line = match line_res {
            Ok(l) => l,
            Err(_) => break,
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let parsed: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(err) => {
                let err_resp = json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": { "code": -32700, "message": format!("Parse error: {err}") }
                });
                let _ = serde_json::to_writer(&mut out, &err_resp);
                let _ = out.write_all(b"\n");
                let _ = out.flush();
                continue;
            }
        };

        if let Some(reply) = handle_jsonrpc(&state, &parsed) {
            if serde_json::to_writer(&mut out, &reply).is_err()
                || out.write_all(b"\n").is_err()
                || out.flush().is_err()
            {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_state() -> (ServerState, PathBuf) {
        let base = env::temp_dir().join(format!("daily_board_mcp_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let data_dir = base.join("data");
        (
            ServerState {
                calendar: CalendarClient::new(data_dir.clone()),
                data_dir,
                cli_or_env_daily_dir: None,
            },
            base,
        )
    }

    #[test]
    fn mcp_lifecycle_settings_and_tasks() {
        let (state, base) = temp_state();

        let init = handle_jsonrpc(
            &state,
            &json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}),
        )
        .unwrap();
        assert_eq!(init["result"]["serverInfo"]["name"], "daily-board");

        let custom_dir = base.join("custom-obsidian");
        let upd = handle_jsonrpc(
            &state,
            &json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"daily_update_settings","arguments":{"dailyDir": custom_dir.to_string_lossy()}}}),
        )
        .unwrap();
        assert_eq!(upd["result"]["isError"], false);

        let add = handle_jsonrpc(
            &state,
            &json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"daily_add_task","arguments":{"date":"2026-12-17","title":"测试核销任务","priority":"P0"}}}),
        )
        .unwrap();
        assert_eq!(add["result"]["structuredContent"]["stats"]["total"], 1);
        assert!(custom_dir.join("2026-12-17.md").exists());

        let tog = handle_jsonrpc(
            &state,
            &json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"daily_toggle_task","arguments":{"date":"2026-12-17","query":"测试核销"}}}),
        )
        .unwrap();
        assert_eq!(tog["result"]["structuredContent"]["stats"]["done"], 1);

        let del = handle_jsonrpc(
            &state,
            &json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"daily_delete_task","arguments":{"date":"2026-12-17","id":"t1"}}}),
        )
        .unwrap();
        assert_eq!(del["result"]["structuredContent"]["stats"]["total"], 0);

        let _ = fs::remove_dir_all(&base);
    }
}
