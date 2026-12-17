# Changelog

All notable changes to **Daily Board** will be documented in this file.

## [0.4.0] - 2026-12-17

### Added
- **Automatic Task → Google Calendar Sync**: adding, checking off, undoing, deleting, or carrying over daily tasks automatically creates, updates (`✓ [P0/P1] Title` with color coding: Tomato red for P0, Blueberry for P1, Sage green for completed), or deletes corresponding all-day events in Google Calendar so mobile Google Calendar stays in sync.
- **Deduplicated External Events**: events managed by Daily Board (`extendedProperties.private.dailyBoardManaged=1`) are automatically hidden from the board's separate calendar schedule section to avoid duplicate display.
- **Settings Toggle**: added `syncTasksToCalendar` switch in both `Plugins > Daily Board > 设置` and `daily_update_settings` MCP tool (enabled by default when Google Calendar is authorized).

### Fixed
- **Overview Checkbox Click**: isolated RPC `params` from request sequence `id` in `native-overview.mjs`, fixing silent drop when toggling tasks (`{ id: "t1" }`).
- **Windows UTF-8 BOM Tolerance**: stripped leading UTF-8 BOM (`\uFEFF`) when loading `settings.json`, `client_secret.json`, and `calendar_token.json`.
- **Side-effect-free Path Resolver**: extracted `bin/paths.mjs` from `bin/launch-mcp.mjs`.
- **CI Reliability**: added workflow `concurrency` cancellation and moved flaky free-tier macOS runner waits out of push CI (macOS arm64/x64 builds remain covered in `release.yml`).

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
