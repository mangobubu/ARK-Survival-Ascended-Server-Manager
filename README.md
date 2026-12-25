# ARK: Survival Ascended Server Manager

**English** · [简体中文](./README.zh-CN.md)

Manage ARK: Survival Ascended (ASA) dedicated servers on **Windows x64**. Install and update servers with SteamCMD, configure multiple instances, manage mods and plugins, monitor logs, and back up your worlds.

This desktop app uses Tauri 2 with a React 19 and Ant Design 6.5 interface. The Rust backend handles server operations, file management, and data storage.

## Platform support

The manager uses Windows directory layouts, process controls, and SteamCMD to manage ASA servers. Only Windows x64 builds are available on GitHub Releases. The project does not provide Linux, macOS, or ARM packages.

## Getting started

### Set up SteamCMD

On startup, the manager checks the SteamCMD directory in Global Settings. Select an existing `steamcmd.exe` or choose a parent directory to download the official installer from Valve.

The Rust backend downloads, extracts, and initializes SteamCMD in the background without opening a console window. The progress dialog shows the percentage complete, transfer speed, bytes downloaded, and total size. If the download fails, the manager leaves existing nonempty directories intact.

### Set up storage

When the main window opens, the manager checks the server and backup directories in Global Settings. It creates missing directories, including parent folders, and reports invalid paths or creation errors in the UI.

The Rust backend stores global settings and syncs changes to the main window when you save. Settings no longer depend on WebView `localStorage`.

### Install or update a server

For a new server, choose **Add Instance** (添加实例), enter a name, select a map, and review the game and RCON ports. Once the instance appears in the list, open its **More** menu (⋯) and choose **Install/Update** (安装/更新).

The manager signs in to SteamCMD anonymously to check the `public` branch of ASA Dedicated Server (Steam app ID `2430930`). After installation, choose **Start** (启动) to launch the server.

The instance list shows the local and official server versions. Hover over the version to compare the local BuildID with Steam's public BuildID. All instances share a five-minute cache. Choose **Refresh List** (刷新列表) to check again immediately.

On startup, the manager checks for updates only if the instance has automatic updates enabled and is stopped or in an error state.

- If the server executable is missing, the manager installs it.
- If the BuildIDs match, the manager skips validation. If they differ or the local installation manifest cannot confirm the build, the manager queues an update.
- If the Steam query fails, the manager skips installed instances.

Manual and batch updates run `app_update 2430930 validate`. Use either option to repair damaged files.

## Configure an instance

| Settings tab | What you can change |
| --- | --- |
| **Basic** (基础设置) | Instance name, map, installation directory, notes, ports, RCON, cluster settings, common multipliers, PvE/PvP, and automatic maintenance |
| **Advanced** (高级设置) | World time, ecology, breeding, building, tribes, allowlists, and cross-server transfers |
| **Performance** (性能设置) | Process scheduling, network tick rate, RCON buffering, and save policy. You can also preview launch arguments. |
| **Mods** (MOD 设置) | CurseForge mod IDs, load order, enabled status, and update policy. You can also preview `ActiveMods`. |
| **Logging** (日志参数) | `-servergamelog`, tribe log output over RCON, admin command auditing, log rotation, retention, and filters |

Field hints show whether a setting belongs in `GameUserSettings.ini`, `Game.ini`, or the ASA launch arguments. They also identify resource monitoring and log rotation options that the manager handles itself.

If you change the installation directory under **Basic → Instance Details** (实例资料), the manager writes configuration files to the new location. **You must move the server files and saved worlds manually.**

### Saving and restarting

The editor saves automatically about half a second after you stop typing. If you type a directory path, press Enter or leave the field to confirm it. Check the status at the bottom of the editor, correct invalid input, or retry a failed save. The manager finishes saving before you switch instances or restart a server.

If you change the map, installation directory, game port, RCON port, or admin password while the server is running, the manager stages the entire edit and shows **Saved, restart required** (已保存，待重启). It keeps the current connection details until the server shuts down cleanly, then writes the new configuration. Choose **Restart** (重启) and confirm to apply it. If the instance is already stopped, this starts it directly.

## Manage multiple instances

### Edit settings in bulk

Select the target instances and open **Batch Actions → Edit Instance Settings** (批量操作 → 批量修改实例参数). Search for and add one or more settings. You can apply mod changes in the same operation.

Only selected settings change. Each instance keeps its name, ports, map, directory, passwords, and pending restart changes. Restart running instances manually to apply the changes. If some updates fail, you can retry just those instances.

### Manage mods in bulk

Open **Mod Load Order** (MOD 加载列表) in the batch editor or search for `mod` in the settings field. Find an existing mod by name or ID and hover over it to see where it is enabled.

- **Add mods** by entering CurseForge project IDs separated by commas or line breaks. With a CurseForge API key, you can also select multiple mods from the catalog. New mods are enabled and appended to the load order.
- **Add where missing** (补齐) adds the mod only to instances that do not already have it.
- **Enable, disable, or replace mods** across instances. Replacing an ID preserves its position and enabled status. If an instance already has both IDs, the manager reports a conflict and leaves its configuration unchanged.
- **Remove mods** to take them out of the load order. Files stay on disk. Mods required by the map still load with it.

### Manage ASA Server API plugins in bulk

Select instances and open **Batch Actions → Manage API Plugins** (批量操作 → 批量管理 API 插件). Choose free plugins from the official catalog or select **Import and Distribute ZIP** (导入 ZIP 并分发). Each ZIP must contain one ASA plugin. The size limit per archive is **128 MiB** on desktop and **11 MiB** in the web interface.

The manager installs plugins only on stopped instances with ASA Server API ready. Each plugin has its own directory under `ShooterGame/Binaries/Win64/ArkApi/Plugins`. Updating a plugin with the same name preserves each instance's configuration and data.

**Uninstalling a plugin deletes its directory and all data inside it.** Check the target instances and directories before confirming.

## Install and update ASA Server API

The **More** menu (⋯) offers **Deploy ASA Server API** (部署 ASA Server API) or **Update ASA Server API** (更新 ASA Server API) based on the files in `Win64`. The manager recognizes manual installations. You can deploy or update the API when the instance is stopped or when startup failed and the process has exited.

The instance list shows the installed API version below the game version. If API files are present but their version cannot be determined, the list shows **API version unknown** (API 版本未识别).

The manager starts the server with `AsaApiLoader.exe` unless the official `version.dll` loader is installed. In that case, the game process loads the API directly. Updates preserve existing `config.json` files for the API and its plugins. The manager reuses downloads by version from `cache/asa-server-api`.

See the [official ASA Server API resource](https://ark-server-api.com/resources/asa-server-api.31/).

## Logs and RCON history

When a player joins or leaves, the manager displays a notification in Chinese in both **Application Log** (应用日志) and the instance's **Server Console** (服务端窗口日志). The **Game Log File** (游戏日志文件) pane on the right shows the original lines written by ASA.

The server console also reports deaths of players and tamed creatures, creatures placed in cryopods, tribe activity, and admin commands recorded in the game log. Enable game logging and tribe log output in the instance's **Logging** tab. See the [ASA server configuration reference](https://ark.wiki.gg/wiki/Server_configuration).

After ASA finishes starting, a separate process connects to RCON and records events until the instance stops. Recording continues if you close the manager.

Open **More → RCON Management** (更多 → RCON管理) to browse game events, admin commands, and replies while the server is running or stopped. The newest page opens first, with up to 100 entries per page. You can browse older entries, return to the latest page, or copy the entire history.

The manager stores each instance's history in its data directory under `rcon-logs/<SHA-256 of instance ID>/history.jsonl`. Clearing history affects only the selected instance.

## Backups, imports, and exports

The manager compresses `ShooterGame/Saved` for backups. You can export and import individual instances or whole clusters as JSON.

To migrate profiles from an older manager, open **Quick Actions → Batch Import .profile** (快捷操作 → 批量导入 .profile). Select the `Profiles` folder or several `.profile` files. The preview checks INI files, map saves, and startup logs in the ASA installation directory. It prompts you only for missing values or a choice of source.

**Stop the selected servers before confirming the import.** The manager writes configuration files back to the original server directories. Subsequent imports skip directories already registered with the manager.

## Troubleshoot CurseForge mods at startup

Select an instance under **Cluster Logs / Instance Status** (集群日志 / 实例状态). The **Game Log File** pane streams the current startup log and loader messages marked `[ArkApi]`. Look for `LogCFCore` lines to check mod lookups and validation. When the SDK allows shared access to its own log, those lines appear with the `[CFCore]` prefix.

If a mod lookup returns `serverUnreachable` and the instance exits, check **Application Log** for diagnostics from that startup. The manager checks `ShooterGame.log` and CFCore's `ModsUserData/logs` for HTTP, libcurl, or Windows error codes associated with the failed request. It preserves any custom `-LogCmds` settings.

If the game reports only `serverUnreachable`, open PowerShell as Administrator in the repository root. Replace the example path with the instance's installation directory and run the following command.

```powershell
.\scripts\Trace-CurseForgeStartup.ps1 -InstallPath 'D:\ASA\Valguero' -Seconds 120
```

When the script displays `跟踪已就绪` (trace ready), start that instance from the manager. The script uses Windows Performance Recorder to collect DNS, Winsock, WinHTTP, and Schannel events for the ASA process. It stops when the game exits or the time limit expires, saves an ETL file in the local temporary directory, and lists nonzero error codes, timestamps, and available destination addresses for the selected game's process ID.

Game logs use UTC and the script uses local time. Account for the difference when matching requests by time and destination. For HTTP errors returned by an HTTPS service, check the game log first.

[CurseForge SDK errors](https://docs.curseforge.com/docs/game-integration/unreal/error-handling/) · [Unreal Engine logging](https://dev.epicgames.com/documentation/unreal-engine/logging-in-unreal-engine) · [Windows Performance Recorder](https://learn.microsoft.com/en-us/windows-hardware/test/wpt/wpr-command-line-options)

## Development

### Technology versions

- Tauri CLI and Rust crate `2.11.4`, JavaScript API `2.11.1`
- React and React DOM `19.2.7`
- Ant Design `6.5.0`
- Vite `8.x`
- TypeScript `6.x`

### Rust backend

- **Persistence** stores global settings, instances, configurations, mods, and logs in the application data directory.
- **Instance management** creates instances, validates ports, and tracks status, installation paths, RCON ports, and runtime information.
- **Configuration** writes `GameUserSettings.ini` and `Game.ini` to the server directory and builds ASA launch arguments from the editor settings.
- **Process control** starts the ASA server executable, captures stdout and stderr, and tries to save the world over RCON before shutdown.
- **Live updates** use the `asa:log-line` and `asa:instance-status` events to refresh the main window.

### Build and test

Run these commands from the repository root.

```bash
npm install
npm run build
cargo test --manifest-path src-tauri/Cargo.toml
npm run tauri -- build --no-bundle
npm run tauri -- dev
```

### Persistence and memory tests

The following tests use temporary directories and simulated instances. They leave real servers untouched. Run them from the repository root and keep the Chinese test filters as written so Cargo can match the Rust test names.

1. Compare single-threaded and four-threaded writes in batches of 64 log entries.
2. Measure the time it takes to read the instance list while four threads write logs.
3. On Windows, check that old snapshots are released and report the Rust test process's private memory and working set. The default is 100 rounds of four batches each. Set `ASA_SOAK_ROUNDS` to a value from 1 to 2,000 to change the number of rounds.

```powershell
cargo test --release --manifest-path src-tauri/Cargo.toml --lib 满载快照 -- --ignored --nocapture
cargo test --release --manifest-path src-tauri/Cargo.toml --lib 并发日志写入期间的状态读取延迟 -- --ignored --nocapture
cargo test --release --manifest-path src-tauri/Cargo.toml --lib 持续写入并检查内存 -- --ignored --nocapture
```

With the manager running, use the following script to sample memory for eight hours. It appends one row per minute to a CSV file in the local temporary directory. Use `-ManagerProcessId` to select a process or `-DurationSeconds` and `-IntervalSeconds` to adjust the duration and sampling interval. The script does not start or stop servers. Press Ctrl+C to end sampling early.

```powershell
.\scripts\Measure-ManagerMemory.ps1
```

Compare `ManagerPrivateMiB` and `WebViewPrivateMiB` across periods with the same number of open windows, instance count, and workload. Check `ManagerHandles` and `WebViewHandles` for resources that remain allocated after repeatedly opening and closing windows. Initial loading or a single spike is insufficient evidence of a leak.

### Releases

The GitHub Actions workflow in `.github/workflows/release.yml` runs only when a version tag matching `v*.*.*` is pushed, such as `v0.1.0` or `v1.2.3`. It builds Windows x64 artifacts on `windows-latest` using the `x86_64-pc-windows-msvc` target.

To publish a release, maintainers create and push a version tag. The following example uses `v0.1.0`.

```bash
git tag v0.1.0
git push origin v0.1.0
```

## References

- [ARK Official Community Wiki · Server configuration](https://ark.wiki.gg/wiki/Server_configuration)
- [Tauri releases](https://github.com/tauri-apps/tauri/releases)
- [React versions](https://react.dev/versions)
- [Ant Design changelog](https://ant.design/components/changelog/)
