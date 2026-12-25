<div align="center">

<img src="assets/tracewipe.png" alt="TraceWipe icon" width="112">

# TraceWipe

**Uninstall for real.** A Windows uninstaller that also looks for what was left behind.

![Windows 10 and 11](https://img.shields.io/badge/Windows-10%20%7C%2011-0078D4)
![Rust](https://img.shields.io/badge/Rust-2024-000000?logo=rust)
![MIT license](https://img.shields.io/badge/license-MIT-green)
![Version 0.2.1](https://img.shields.io/badge/version-0.2.1-blue)

[Download](#download) · [Features](#features) · [Safety](#safety) · [AI agents](#ai-agents-mcp) · [Limitations](#limitations)

</div>

---

Uninstallers often leave behind folders, registry keys, services, scheduled tasks, shortcuts and
environment variables. TraceWipe runs the official uninstaller, looks for those leftovers, shows **why**
each item was found and how **risky** it is to remove. Nothing is deleted without your approval.

> The app's interface is currently in **Portuguese only**.

## Features

| | |
|---|---|
| 📦 **All programs** | Classic, MSI and Microsoft Store apps, with version, publisher, size and date; plus optional Windows features |
| 🔎 **Leftovers** | Folders, registry, services, tasks, shortcuts, protocols, context menus, COM components, variables and `PATH` entries |
| 👀 **Preview** | See the leftovers before uninstalling, without removing anything |
| 🚦 **Risk levels** | Low, medium and high; only low comes pre-selected, and projects (`.git`) are grouped under "Preservar" (keep) |
| ♻️ **Optional backup** | By default items are deleted for good, freeing the space; choose a restorable quarantine and/or a restore point to be able to undo |
| ⚙️ **Settings** | Quarantine folder, start with Windows, system tray, default backup and theme |
| 🧱 **Blockers** | Finds processes, services and startup entries that block uninstallation and suggests a way out |
| 🎥 **Monitored installation** | Records what an installer creates, straight from the right-click menu |
| 🕰️ **Last used** | Filters programs that have been idle for a long time (an estimate) |
| 🤖 **AI agents** | MCP server, read-only by default |

## Download

Get it from the [releases](https://github.com/jgscode/tracewipe-uninstaller/releases) page:

- `TraceWipe-<version>-setup.exe`: installer.
- `TraceWipe-<version>-portable.zip`: portable version, just extract and run. "Start with Windows" requires
  the installed version.

The app asks for administrator rights. The binaries are not code-signed yet, so SmartScreen may show a
warning.

### Build from source

Requires [Rust](https://rustup.rs) (MSVC toolchain) and, for the installer,
[Inno Setup 6](https://jrsoftware.org/isinfo.php).

```powershell
cargo build --release              # target\release\tracewipe.exe and tracewipe-mcp.exe
.\installer\build.ps1              # target\installer\TraceWipe-<version>-setup.exe
cargo test
```

The debug build (`cargo build`) does not ask for administrator rights.

## Safety

- Every destructive action asks for confirmation: **Yes (Enter)** or **No (Esc)**.
- A central guard refuses Windows folders, profile roots, junctions and other programs' folders.
- **The default in the window is no backup:** what you remove is gone. Choose "Quarentena" (quarantine) to be
  able to restore.
- Quarantine only deletes the original after verifying the copy, and restoring never overwrites anything.
- Microsoft products marked as non-removable are protected.

## AI agents (MCP)

`tracewipe-mcp.exe` exposes the same core over stdio. It ships with the installer:

```powershell
claude mcp add tracewipe -- "C:\Program Files\TraceWipe\tracewipe-mcp.exe"
```

Tools: `list_apps`, `scan_leftovers`, `list_blockers`, `uninstall_app`, `remove_leftovers`,
`resolve_blocker`, `list_backups`, `restore_backup`, `monitor_start`, `monitor_finish`.

Without `--permitir-alteracoes` (allow changes) it is read-only. With it, uninstalling, removing and
resolving blockers open a Windows dialog that only **a person** can approve, with "No" selected. Removal
only accepts items from a scan plan and always uses the quarantine.

## Limitations

- "Every trace" is not guaranteed: leftovers are inferred from folder, name and vendor, or from the
  monitor. Documents, Prefetch, event logs and Amcache are not touched.
- Not handled: firewall rules, default values of file extensions (`.ext`), `TypeLib`, `Interface`,
  `AppID`, `RegisteredApplications` or registry paths written with `%VAR%`.
- A restore point does not recover documents or AppData, and Windows limits it to one per 24 h.
- Without a backup (the default), removal is permanent. With quarantine, space is only freed when the
  backup is deleted.
- "Marcar todos" (select all) does not include the "Preservar" group.
- "Last used" is an estimate based on Windows records. No record does not mean unused, and whatever starts
  with Windows always looks recent.
- The registry backup does not preserve key permissions. A restored service needs a reboot.
- If elevation uses another account's password, HKCU and AppData are that account's.
- Backups live in `%ProgramFiles%\TraceWipe\dados` (elevated) or `%LOCALAPPDATA%\TraceWipe\dados`, or in
  `TraceWipe` inside the folder chosen in Settings. Uninstalling TraceWipe keeps them unless you say
  otherwise; it only offers to delete `dados`, so a quarantine on another disk stays.

## License

[MIT](LICENSE) © 2026 Jeferson G Silva
