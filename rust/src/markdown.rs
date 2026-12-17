use chrono::{Duration, Local, NaiveDate};
use serde::{Deserialize, Serialize};
use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskItem {
    pub id: String,
    pub title: String,
    pub priority: String,
    pub done: bool,
    #[serde(rename = "completedAt", skip_serializing_if = "Option::is_none")]
    pub completed_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalendarEventItem {
    #[serde(rename = "timeRange")]
    pub time_range: String,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DayStats {
    pub done: usize,
    pub todo: usize,
    pub total: usize,
    pub percent: usize,
}

#[derive(Debug, Clone)]
pub struct DailyDocument {
    pub date: String,
    pub calendar_account: String,
    pub synced_at: Option<String>,
    pub events: Vec<CalendarEventItem>,
    pub tasks: Vec<TaskItem>,
    pub extra_notes: Vec<String>,
}

impl DailyDocument {
    pub fn empty(date: &str, calendar_account: &str) -> Self {
        Self {
            date: date.to_string(),
            calendar_account: if calendar_account.trim().is_empty() {
                "primary".to_string()
            } else {
                calendar_account.trim().to_string()
            },
            synced_at: None,
            events: Vec::new(),
            tasks: Vec::new(),
            extra_notes: Vec::new(),
        }
    }

    pub fn stats(&self) -> DayStats {
        let total = self.tasks.len();
        let done = self.tasks.iter().filter(|t| t.done).count();
        let todo = total.saturating_sub(done);
        let percent = if total == 0 { 0 } else { (done * 100) / total };
        DayStats {
            done,
            todo,
            total,
            percent,
        }
    }

    pub fn reindex(&mut self) {
        for (i, task) in self.tasks.iter_mut().enumerate() {
            task.id = format!("t{}", i + 1);
        }
    }

    pub fn content_version(&self) -> String {
        let rendered = self.render_markdown();
        let mut hasher = DefaultHasher::new();
        rendered.hash(&mut hasher);
        format!("{:016x}", hasher.finish())
    }

    pub fn render_markdown(&self) -> String {
        let stats = self.stats();
        let mut out = String::new();
        out.push_str("---\n");
        out.push_str(&format!("date: {}\n", self.date));
        out.push_str("type: daily-tasks\n");
        out.push_str(&format!("calendar_account: {}\n", self.calendar_account));
        out.push_str("---\n\n");
        out.push_str(&format!("# {} 今日任务清单\n\n", self.date));

        out.push_str("## 今日日程（Google Calendar 同步）\n");
        if let Some(ts) = &self.synced_at {
            out.push_str(&format!(
                "> 最近同步时间：{}（日历 `{}`）\n",
                ts, self.calendar_account
            ));
        }
        if self.events.is_empty() {
            out.push_str("- （今日暂无日历日程）\n");
        } else {
            for ev in &self.events {
                out.push_str(&format!("- [{}] {}\n", ev.time_range, ev.summary));
            }
        }
        out.push('\n');

        out.push_str("## 核心必做（P0）\n");
        let p0: Vec<&TaskItem> = self.tasks.iter().filter(|t| t.priority == "P0").collect();
        if p0.is_empty() {
            out.push_str("- [ ] （暂无 P0 核心任务）\n");
        } else {
            for t in p0 {
                out.push_str(&format_task_line(t));
            }
        }
        out.push('\n');

        out.push_str("## 普通待办（P1）\n");
        let p1: Vec<&TaskItem> = self.tasks.iter().filter(|t| t.priority != "P0").collect();
        if p1.is_empty() {
            out.push_str("- [ ] （暂无普通待办）\n");
        } else {
            for t in p1 {
                out.push_str(&format_task_line(t));
            }
        }
        out.push('\n');

        out.push_str("## 今日进度\n");
        out.push_str(&format!(
            "- 已完成：{} / {}（还剩 {} 项，完成率 {}%）\n",
            stats.done, stats.total, stats.todo, stats.percent
        ));

        if !self.extra_notes.is_empty() {
            out.push('\n');
            for line in &self.extra_notes {
                out.push_str(line);
                out.push('\n');
            }
        }

        out
    }
}

fn format_task_line(task: &TaskItem) -> String {
    let mark = if task.done { "x" } else { " " };
    match (&task.done, &task.completed_at) {
        (true, Some(ts)) if !ts.is_empty() => format!("- [{mark}] {} ({ts})\n", task.title),
        _ => format!("- [{mark}] {}\n", task.title),
    }
}

fn is_placeholder_line(text: &str) -> bool {
    let t = text.trim();
    t.is_empty()
        || t.starts_with("（随时告诉我")
        || t.starts_with("（可随时新增")
        || t.starts_with("（暂无")
        || t.starts_with("（今日暂无")
}

fn strip_completed_timestamp(raw: &str) -> (String, Option<String>) {
    let trimmed = raw.trim();
    if trimmed.ends_with(')') && trimmed.len() >= 8 {
        if let Some(open) = trimmed.rfind(" (") {
            let inside = &trimmed[open + 2..trimmed.len() - 1];
            if inside.len() == 5
                && inside.as_bytes()[2] == b':'
                && inside[..2].chars().all(|c| c.is_ascii_digit())
                && inside[3..].chars().all(|c| c.is_ascii_digit())
            {
                return (
                    trimmed[..open].trim_end().to_string(),
                    Some(inside.to_string()),
                );
            }
        }
    }
    (trimmed.to_string(), None)
}

pub fn parse_markdown(date: &str, raw: &str, default_account: &str) -> DailyDocument {
    let mut doc = DailyDocument::empty(date, default_account);
    let mut section = "";
    let mut in_frontmatter = false;

    for (idx, line) in raw.lines().enumerate() {
        let trimmed = line.trim();
        if idx == 0 && trimmed == "---" {
            in_frontmatter = true;
            continue;
        }
        if in_frontmatter {
            if trimmed == "---" {
                in_frontmatter = false;
            } else if let Some(rest) = trimmed.strip_prefix("calendar_account:") {
                let acc = rest.trim();
                if !acc.is_empty() {
                    doc.calendar_account = acc.to_string();
                }
            }
            continue;
        }

        if trimmed.starts_with("## ") {
            if trimmed.contains("日程") || trimmed.to_lowercase().contains("calendar") {
                section = "calendar";
            } else if trimmed.contains("P0") || trimmed.contains("核心") {
                section = "p0";
            } else if trimmed.contains("P1")
                || trimmed.contains("普通")
                || trimmed.contains("待办")
                || trimmed.to_lowercase().contains("todo")
            {
                section = "p1";
            } else if trimmed.contains("进度") || trimmed.to_lowercase().contains("progress") {
                section = "progress";
            } else {
                section = "extra";
                doc.extra_notes.push(line.to_string());
            }
            continue;
        }

        match section {
            "calendar" => {
                if let Some(rest) = trimmed.strip_prefix("> 最近同步时间：") {
                    let ts = rest.split('（').next().unwrap_or("").trim();
                    if !ts.is_empty() {
                        doc.synced_at = Some(ts.to_string());
                    }
                } else if let Some(rest) = trimmed.strip_prefix("- ") {
                    if !is_placeholder_line(rest) {
                        if let Some(after_open) = rest.strip_prefix('[') {
                            if let Some(close_idx) = after_open.find("] ") {
                                doc.events.push(CalendarEventItem {
                                    time_range: after_open[..close_idx].trim().to_string(),
                                    summary: after_open[close_idx + 2..].trim().to_string(),
                                });
                                continue;
                            }
                        }
                        doc.events.push(CalendarEventItem {
                            time_range: "全天".to_string(),
                            summary: rest.trim().to_string(),
                        });
                    }
                }
            }
            "p0" | "p1" => {
                if let Some((done, rest)) = parse_checkbox_line(trimmed) {
                    if !is_placeholder_line(rest) {
                        let (title, completed_at) = if done {
                            strip_completed_timestamp(rest)
                        } else {
                            (rest.trim().to_string(), None)
                        };
                        doc.tasks.push(TaskItem {
                            id: String::new(),
                            title,
                            priority: if section == "p0" {
                                "P0".to_string()
                            } else {
                                "P1".to_string()
                            },
                            done,
                            completed_at,
                        });
                    }
                }
            }
            "extra" => {
                doc.extra_notes.push(line.to_string());
            }
            _ => {}
        }
    }

    doc.reindex();
    doc
}

fn parse_checkbox_line(trimmed: &str) -> Option<(bool, &str)> {
    if let Some(rest) = trimmed.strip_prefix("- [ ] ") {
        Some((false, rest))
    } else if let Some(rest) = trimmed.strip_prefix("- [x] ") {
        Some((true, rest))
    } else if let Some(rest) = trimmed.strip_prefix("- [X] ") {
        Some((true, rest))
    } else {
        None
    }
}

pub fn today_iso() -> String {
    Local::now().format("%Y-%m-%d").to_string()
}

pub fn now_hhmm() -> String {
    Local::now().format("%H:%M").to_string()
}

pub fn now_ymd_hm() -> String {
    Local::now().format("%Y-%m-%d %H:%M").to_string()
}

pub fn normalize_date(input: Option<&str>) -> Result<String, String> {
    let raw = input.map(str::trim).unwrap_or("");
    if raw.is_empty() {
        return Ok(today_iso());
    }
    NaiveDate::parse_from_str(raw, "%Y-%m-%d")
        .map(|d| d.format("%Y-%m-%d").to_string())
        .map_err(|_| format!("日期格式无效 '{raw}'，请使用 YYYY-MM-DD"))
}

pub fn previous_date(iso: &str) -> Result<String, String> {
    let d = NaiveDate::parse_from_str(iso, "%Y-%m-%d")
        .map_err(|_| format!("日期格式无效 '{iso}'"))?;
    Ok((d - Duration::days(1)).format("%Y-%m-%d").to_string())
}

pub fn day_file_path(daily_dir: &Path, date: &str) -> PathBuf {
    daily_dir.join(format!("{date}.md"))
}

pub fn load_or_create_day(
    daily_dir: &Path,
    date: &str,
    default_account: &str,
) -> io::Result<(DailyDocument, PathBuf)> {
    fs::create_dir_all(daily_dir)?;
    let path = day_file_path(daily_dir, date);
    if path.exists() {
        let raw = fs::read_to_string(&path)?;
        Ok((parse_markdown(date, &raw, default_account), path))
    } else {
        let doc = DailyDocument::empty(date, default_account);
        Ok((doc, path))
    }
}

pub fn save_day(daily_dir: &Path, doc: &mut DailyDocument) -> io::Result<PathBuf> {
    fs::create_dir_all(daily_dir)?;
    doc.reindex();
    let path = day_file_path(daily_dir, &doc.date);
    let content = doc.render_markdown();
    let tmp = path.with_extension("md.tmp");
    fs::write(&tmp, &content)?;
    if fs::rename(&tmp, &path).is_err() {
        fs::write(&path, &content)?;
        let _ = fs::remove_file(&tmp);
    }
    Ok(path)
}

pub fn find_task_index(doc: &DailyDocument, id: Option<&str>, query: Option<&str>) -> Option<usize> {
    if let Some(id_str) = id.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(pos) = doc.tasks.iter().position(|t| t.id.eq_ignore_ascii_case(id_str)) {
            return Some(pos);
        }
    }
    if let Some(q) = query.map(str::trim).filter(|s| !s.is_empty()) {
        let ql = q.to_lowercase();
        if let Some(pos) = doc.tasks.iter().position(|t| t.title.to_lowercase() == ql) {
            return Some(pos);
        }
        if let Some(pos) = doc.tasks.iter().position(|t| t.title.to_lowercase().contains(&ql)) {
            return Some(pos);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrips_tasks_events_and_ignores_placeholders() {
        let sample = r#"---
date: 2026-12-17
type: daily-tasks
calendar_account: demo@example.com
---

# 2026-12-17 今日任务清单

## 今日日程（Google Calendar 同步）
> 最近同步时间：2026-12-17 19:00（日历 `demo@example.com`）
- [14:00-15:00] 团队架构评审

## 核心必做（P0）
- [ ] 完成性能基准测试
- [x] 配置 CI 自动打包 (18:50)

## 普通待办（P1）
- [ ] （可随时新增、勾选或延期到明天）

## 今日进度
- 已完成：1 / 2
"#;
        let mut doc = parse_markdown("2026-12-17", sample, "primary");
        assert_eq!(doc.events.len(), 1);
        assert_eq!(doc.events[0].time_range, "14:00-15:00");
        assert_eq!(doc.events[0].summary, "团队架构评审");
        assert_eq!(doc.tasks.len(), 2);
        assert_eq!(doc.tasks[0].priority, "P0");
        assert!(!doc.tasks[0].done);
        assert!(doc.tasks[1].done);
        assert_eq!(doc.tasks[1].completed_at.as_deref(), Some("18:50"));
        let stats = doc.stats();
        assert_eq!((stats.done, stats.todo, stats.total, stats.percent), (1, 1, 2, 50));

        let rendered = doc.render_markdown();
        let reparsed = parse_markdown("2026-12-17", &rendered, "primary");
        assert_eq!(reparsed.tasks, doc.tasks);
        assert_eq!(reparsed.events, doc.events);
        doc.reindex();
        assert_eq!(find_task_index(&doc, Some("t1"), None), Some(0));
        assert_eq!(find_task_index(&doc, None, Some("基准测试")), Some(0));
    }

    #[test]
    fn computes_previous_date_across_month_boundary() {
        assert_eq!(previous_date("2026-03-01").unwrap(), "2026-02-28");
        assert_eq!(previous_date("2026-12-17").unwrap(), "2026-12-16");
    }
}
