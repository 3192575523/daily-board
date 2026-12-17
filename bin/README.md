# Prebuilt Binaries

This directory holds platform-specific prebuilt Rust engine binaries packaged in [GitHub Releases](https://github.com/3192575523/daily-board/releases):

- `daily-board-win32-x64.exe` (Windows x64)
- `daily-board-darwin-arm64` (macOS Apple Silicon)
- `daily-board-darwin-x64` (macOS Intel)
- `daily-board-linux-x64` (Linux x64)

If you cloned the repository from source instead of downloading a release archive, build the Rust engine locally:

```bash
cd rust
cargo build --release
```

`bin/launch-mcp.mjs` and `sidecars/daily-board/main.mjs` automatically discover `rust/target/release/daily-board(.exe)`.
