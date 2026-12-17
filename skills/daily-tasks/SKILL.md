---
name: daily-tasks
description: Manage daily tasks and Google Calendar events via Daily Board MCP tools. Use when the user asks what tasks remain today, wants to add/check off/undo/delete tasks, carry over yesterday's unfinished tasks, or sync/create Google Calendar events.
---

# Daily Tasks (Daily Board)

Use the bundled `daily-board` MCP tools as the single source of truth for daily tasks and calendar events:

- **Query today's tasks & progress**: Call `daily_get_day` (or `open_daily_board` when the user wants to view the board). Always report done/total/remaining count and list pending P0 items first.
- **Add tasks**: Call `daily_add_task` with `title` (or `titles` for batch) and `priority` (`"P0"` for critical must-do items, `"P1"` for standard tasks).
- **Check off / undo**: Call `daily_toggle_task` with `id` (e.g. `t1`) or `query` keywords and `done: true` (or `false` to undo).
- **Delete**: Call `daily_delete_task` with `id` or `query`.
- **Carry over unfinished tasks**: Call `daily_carry_over` (defaults to copying unfinished tasks from yesterday into today with automatic deduplication).
- **Google Calendar sync & create**: Call `daily_sync_calendar` to pull fresh events from Google Calendar API v3, or `daily_add_calendar_event` to create a timed (`HH:MM`) or all-day event. If not yet authorized, call `daily_calendar_auth({ action: "start" })` or guide the user to import their Desktop OAuth `client_secret.json` in Daily Board settings.
- **Settings**: Call `daily_get_settings` / `daily_update_settings` to inspect or update the custom Markdown/Obsidian task directory or optional proxy URL.
