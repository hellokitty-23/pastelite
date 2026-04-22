# PasteLite

[中文 README](./README.md)

> Copy with fewer interruptions.  
> Paste later, choose freely, and recover older clipboard content from history.

## Why PasteLite

- Fewer switches: copy first, then switch once and choose what to paste.
- Recover old content: newer copies do not erase older clipboard items forever.
- Minimal by design: no bloated features, no extra windows, only the path you actually use.
- Extremely lightweight: fast to open, fast to choose, fast to paste, and gone when you are done.

## How It Changes the Flow

Default shortcut: `Option+V` (customizable in Settings)

Before:

`copy -> switch -> paste -> copy -> switch -> paste`

Now:

`copy -> copy -> switch -> open history -> choose -> paste`

If older content gets overwritten later, you can still find it again from history.

## Current Features

- Open `Quick Paste` with a global shortcut
- Search recent clipboard history
- Click or press Enter to paste text or images directly
- Close automatically after paste
- Keep only the minimum settings:
  - Quick Paste shortcut, default `Option+V`
  - History limit, range `1..300`, default `100`
  - Launch at login
- Clear all history data with confirmation
- Stay in the menu bar and keep the Dock icon hidden

## Project Positioning

PasteLite is a `macOS-only` native menu bar clipboard app, currently implemented as `Rust core + AppKit shell`.

## Out of Scope

The following are intentionally outside the current scope:

- A main window
- Collections / tabs / notes
- Templates, onboarding, and complex settings
- Windows / Linux support

## Repository Layout

```text
.
├── Cargo.toml
├── crates
│   ├── pastelite-core
│   │   └── src
│   └── pastelite-native-macos
│       ├── resources
│       └── src
```

- `crates/pastelite-core`
  Handles the database, settings, clipboard read/write, history capture, history trimming, and auto-start data layer.
- `crates/pastelite-native-macos`
  Handles the AppKit menu bar app, Quick Paste panel, Settings panel, Carbon global hotkey, and native packaging.

## Requirements

- macOS `11.0+`
- Rust stable
- Xcode Command Line Tools

The packaging script relies on built-in macOS tools:

- `sips`
- `iconutil`
- `hdiutil`

## Local Development

Check the workspace:

```bash
cargo check --workspace --all-targets
```

Run core tests:

```bash
cargo test -p pastelite-core
```

Run the native app:

```bash
cargo run -p pastelite-native-macos
```

Build `.app` and `.dmg`:

```bash
bash crates/pastelite-native-macos/package.sh
```

## Runtime Data

PasteLite does not write runtime data into the repository. By default it stores data in the current user's home directory:

- Database: `~/Library/Application Support/app.pastelite/pastelite.db`
- Image cache: `~/Library/Application Support/app.pastelite/clipboard-images/`
- Launch at login: `~/Library/LaunchAgents/PasteLite.plist`

You can also override the data location with environment variables:

- `PASTELITE_APP_SUPPORT_DIR`
- `PASTELITE_DB_PATH`

## Permissions

To write to the clipboard and trigger paste automatically, PasteLite needs `Accessibility` permission on macOS. If that permission is missing, the app shows a native warning instead of failing silently.

## Privacy and Public Source Release

- The repository does not include user clipboard databases, image caches, launch agent files, or any local assistant runtime state.
- `.gitignore` already excludes local runtime state, build artifacts, and editor junk files.
- Before publishing to GitHub, only commit source code, resources, and documentation. Do not commit `dist/`, `target/`, or any user data.

## License

This repository uses a custom license based on `CC BY-NC` with an additional limited commercial reuse exception. See [LICENSE](./LICENSE) for details.

That means the repository is currently more accurately described as `source-available` rather than `OSI-approved open source`.
