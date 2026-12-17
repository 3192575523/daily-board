# Changelog

All notable changes to **Daily Board** will be documented in this file.

## [0.3.0] - 2026-12-17

### Added
- **Cross-platform plugin bundle** (`daily-board`): generalized Rust MCP/Sidecar engine with zero personal hardcoded paths or credentials.
- **Built-in Settings Panel** (`Plugins > Daily Board > 设置`): configure custom Obsidian / Markdown daily directory, optional HTTP/SOCKS5 proxy, import/paste Google Desktop `client_secret.json`, disconnect Google Calendar auth, and toggle right-hand Overview embedding.
- **Right-hand Overview Card** (`native-overview.mjs`): compact, collapsible task & calendar card automatically anchored cleanly below `Colab 算力` when present, with live `fs.watch` synchronization.
- **11 MCP Tools**: added `daily_get_settings` and `daily_update_settings`, plus `disconnect` action in `daily_calendar_auth`.
- **Cross-platform MCP Launcher** (`bin/launch-mcp.mjs`) & **GitHub Actions CI/Release** pipelines building prebuilt archives for Windows x64, macOS arm64/x64, and Linux x64.
- Brand artwork (`assets/logo.png` and `assets/banner.png`) and bundled `daily-tasks` skill (`skills/daily-tasks/SKILL.md`).

### Fixed
- Windows OAuth browser launch now uses `rundll32.exe url.dll,FileProtocolHandler` instead of `cmd /c start`, preventing `&` query parameter truncation.
- Aligned camelCase JSON field names (`timeRange`, `completedAt`) across Rust engine, Sidecar panel, and Overview card.
