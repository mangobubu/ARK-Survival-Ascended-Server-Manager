# 方舟进化飞升服务器管理器

[English](./README.md) · **简体中文**

基于 Tauri 2、Rust、React 19 与 Ant Design 6.5 的桌面端 ASA 服务器管理器。前端负责交互界面，实例、配置、安装更新、进程控制、日志、备份、导入导出等核心能力统一由 Rust 后端模块承载。

## 平台支持

- 当前项目仅面向 **Windows x64** 架构发布。
- 原因：ARK: Survival Ascended Dedicated Server 当前运行与管理场景以 Windows 服务端环境为核心，本管理器也围绕 Windows 下的 ASA 服务端目录、进程与 SteamCMD 管理能力设计。
- GitHub Releases 只会提供 Windows x64 构建产物，不提供 Linux、macOS 或 ARM 架构包。

## 技术版本

- Tauri CLI / Rust `2.11.4`，JavaScript API `2.11.1`
- React / React DOM `19.2.7`
- Ant Design `6.5.0`
- Vite `8.x`
- TypeScript `6.x`

## 配置分组

- **基础设置**中的「实例资料」可编辑实例名称、地图、实例目录和备注。切换目录后，管理器将配置写入新位置，原有服务端程序与存档需自行迁移。基础设置也包含端口、RCON、集群、常用倍率、PvE/PvP 与自动维护。
- **高级设置**：世界节奏、生态、繁殖、建筑、部落、白名单与跨服传输控制。
- **性能设置**：进程资源调度、网络 Tick、RCON 缓冲、存档策略和启动参数预览。
- **MOD 设置**：CurseForge MOD ID、加载顺序、启用状态、更新策略与 `ActiveMods` 预览。
- **日志参数**：`-servergamelog`、部落日志 RCON 输出、管理员审计、轮转、保留和日志筛选。

字段提示区分了 ARK 的 `GameUserSettings.ini`、`Game.ini`、启动参数，以及管理器自身的资源监控/轮转策略。全局设置、实例、MOD、配置与日志均由 Rust 后端持久化保存，实例配置会写入真实 ARK 配置文件。

实例配置在停止输入约半秒后自动保存。手输目录时，按回车或移开焦点后提交。编辑器底部显示保存状态，遇到错误时可以修正输入或重试。切换实例和重启前会先完成当前修改的保存。

服务器运行时，涉及地图、实例目录、游戏端口、RCON 端口或管理员密码的改动会和本次配置一起暂存，显示「已保存，待重启」。管理器保留旧进程的连接参数，正常停服后再写入新配置。点击「重启」并确认即可使用最新配置启动，已停止的实例会直接启动。

## Rust 后端模块

- **状态持久化**：全局设置、实例列表、配置、MOD 和日志统一写入应用数据目录。
- **实例管理**：创建实例、校验端口、维护状态、安装路径、RCON 端口和运行信息。
- **配置渲染**：根据界面配置生成 `GameUserSettings.ini`、`Game.ini` 和 ASA 启动参数。
- **批量修改实例参数**　在实例列表勾选目标，打开「批量操作 → 批量修改实例参数」。可以搜索并添加多个参数，与 MOD 操作一起应用。只更新选中的项目，保留各实例的名称、端口、地图、目录、密码和待重启修改。运行中的实例需手动重启后生效。部分失败时可以只重试失败的实例。
- **批量管理 MOD**　在批量修改窗口打开「MOD 加载列表」，也可在参数框搜索 `mod`。按名称或 ID 查找已有 MOD，悬停查看各实例的启用状态。可按 CurseForge 项目 ID 添加多个 MOD，使用逗号或换行分隔。配置 API Key 后也可从目录多选。新 MOD 追加到末尾并启用，「补齐」仅添加到缺少该 MOD 的实例。可批量启用、禁用、替换 ID 或删除。替换保留原位置和启用状态，两项 ID 同时存在的实例会提示冲突并保留原配置。删除只移出加载列表，保留磁盘文件。地图必需的 MOD 仍随地图加载。
- **批量管理 API 插件**　勾选实例后打开「批量操作 → 批量管理 API 插件」。可以从官网目录分发免费插件，也可以选择「导入 ZIP 并分发」。每个 ZIP 应包含一个 ASA 插件，桌面端上限为 128 MiB，Web 端为 11 MiB。管理器只向已停服且 ASA Server API 就绪的实例写入 `ShooterGame/Binaries/Win64/ArkApi/Plugins` 下的对应插件目录。更新同名插件会保留各实例的配置和数据。卸载会删除插件目录及其中的数据，确认前请核对实例与目录。
- **服务端安装/更新**通过 SteamCMD 匿名登录查询 ASA Dedicated Server `2430930` 的 `public` 分支。实例列表展示本机和官服版本，悬停可查看本机与 Steam 的 BuildID。各实例共用 5 分钟的公开构建缓存，点击「刷新列表」可立即重新查询。
- **启动时检查更新**仅处理已启用自动更新且已停止或处于错误状态的实例。缺少服务端程序时自动安装。查到 Steam 公开构建后，BuildID 相同的实例跳过校验，构建不同或安装清单无法确认的实例进入更新队列。查询失败时跳过已安装实例。手动「安装/更新」和批量更新仍执行 `app_update 2430930 validate`，可用于修复损坏的文件。
- 实例的 **更多** 菜单会根据 Win64 目录显示 **部署 ASA Server API** 或 **更新 ASA Server API**。已停止、或启动失败且进程已退出的实例均可操作。手动安装的 API 也会被识别。实例列表会在游戏版本下方显示本机已安装的 API 版本，检测到 API 文件但无法确认版本时显示「API 版本未识别」。启动时使用 `AsaApiLoader.exe`，安装了官方 `version.dll` 加载器时则由游戏进程加载。更新保留现有 API 和插件的 `config.json`，按版本复用 `cache/asa-server-api` 中的下载包。[ASA Server API 官方资源](https://ark-server-api.com/resources/asa-server-api.31/)
- **进程控制**：启动 ASA 服务端可执行文件，捕获 stdout/stderr，停止时优先通过 RCON 保存世界。
- **日志与状态事件**：玩家加入或退出时，管理器在「应用日志」和对应实例的「服务端窗口日志」各显示一条中文提示。右侧「游戏日志文件」可查看 ASA 写入文件的原文。Rust 后台推送 `asa:log-line` 和 `asa:instance-status` 事件，主窗口实时刷新。
- 「服务端窗口日志」也显示 ASA 写入游戏日志的玩家死亡、驯服生物死亡、冷冻入仓、部落操作和管理员命令。可在实例的日志配置中启用游戏日志及部落日志输出。[ASA 服务端配置](https://ark.wiki.gg/wiki/Server_configuration)
- **RCON 历史**随实例采集。独立进程在 ASA 启动完成后自动连接，退出管理器仍会继续记录，实例停止后结束。通过「更多 → RCON管理」可在开服或停服时翻阅游戏事件、管理命令及回包。窗口优先显示最近一页，每页最多 100 条，可按需翻阅更早记录或回到最新，复制按钮读取完整历史。历史保存在管理器数据目录的 `rcon-logs/<实例 ID 的 SHA-256>/history.jsonl`，手动清空只影响当前实例。
- **备份与导入导出**：压缩 `ShooterGame/Saved`，支持实例/集群 JSON 导出与导入。
- **迁移旧管理器配置**：在「快捷操作 → 批量导入 .profile」选择 Profiles 文件夹或多份配置。预览会核对 ASA 安装目录中的 INI、地图存档和启动日志，仅列出需要补填或选择来源的项目。确认导入会将配置写回原服务端目录，请先停止所选旧服。重复导入会跳过已登记的目录。

## 持久化与内存复测

在项目根目录运行以下命令。三项测试均使用临时目录和模拟实例，不读写实际服务器。第一项对比单线程和四线程提交，每批 64 条日志。第二项测量四个线程写入日志期间读取实例列表的延迟。第三项在 Windows 上检查旧快照能否释放，并输出 Rust 测试进程的私有内存和工作集。第三项默认运行 100 轮，可通过环境变量 `ASA_SOAK_ROUNDS` 指定 1 至 2,000 轮，每轮写入 4 批。

```powershell
cargo test --release --manifest-path src-tauri/Cargo.toml --lib 满载快照 -- --ignored --nocapture
cargo test --release --manifest-path src-tauri/Cargo.toml --lib 并发日志写入期间的状态读取延迟 -- --ignored --nocapture
cargo test --release --manifest-path src-tauri/Cargo.toml --lib 持续写入并检查内存 -- --ignored --nocapture
```

管理器已运行时，可通过以下脚本进行 8 小时采样，每分钟向本机临时目录的 CSV 文件追加一行。可用 `-ManagerProcessId` 指定进程，或用 `-DurationSeconds` 和 `-IntervalSeconds` 调整时长和间隔。脚本不会启动或停止服务器，按 Ctrl+C 可提前结束。

```powershell
.\scripts\Measure-ManagerMemory.ps1
```

查看 `ManagerPrivateMiB` 与 `WebViewPrivateMiB` 时，请按独立窗口数、实例数及工作负载相同的时间段比较。`ManagerHandles` 和 `WebViewHandles` 可辅助识别反复开关窗口后没有释放的资源。首次加载或单次峰值不能单独证明泄漏。

## CurseForge 模组启动诊断

在 **集群日志 / 实例状态** 选择实例，右侧 **游戏日志文件** 会实时显示本次启动的游戏日志和带 `[ArkApi]` 的加载器日志。模组查询和校验可查看游戏输出的 `LogCFCore` 行。SDK 允许共享读取独立日志时，对应行显示为 `[CFCore]`。模组查询返回 `serverUnreachable` 并导致实例退出时，在 **应用日志** 查看本次启动的诊断。管理器核对 `ShooterGame.log` 和 CFCore 的 `ModsUserData/logs`，从目标请求中提取游戏实际输出的 HTTP、libcurl 或 Windows 错误码。已有自定义 `-LogCmds` 的实例沿用原设置。[CurseForge SDK 错误说明](https://docs.curseforge.com/docs/game-integration/unreal/error-handling/) · [Unreal Engine 日志设置](https://dev.epicgames.com/documentation/unreal-engine/logging-in-unreal-engine)

如果游戏只输出 `serverUnreachable`，请在管理员 PowerShell 中从本项目根目录运行以下命令，把路径换成实例的安装目录。看到“跟踪已就绪”后，从管理器启动该实例。

```powershell
.\scripts\Trace-CurseForgeStartup.ps1 -InstallPath 'D:\ASA\Valguero' -Seconds 120
```

脚本使用 Windows Performance Recorder 采集 ASA 游戏进程的 DNS、Winsock、WinHTTP 和 Schannel 事件。游戏退出或到达时限时会停止跟踪，在本机临时目录保存 ETL，并按所选实例的游戏 PID 显示非零错误码、时间和可用的目标地址。核对目标地址和时间时，注意游戏日志使用 UTC，脚本使用本机时间。HTTPS 服务返回的 HTTP 错误优先查看游戏日志。[Windows Performance Recorder](https://learn.microsoft.com/en-us/windows-hardware/test/wpt/wpr-command-line-options)

## SteamCMD 初始化

- 应用启动时会检查全局设置中的 SteamCMD 目录。
- 可选择已有的 `steamcmd.exe`，或选择上级目录并由管理器下载 Valve 官方安装包。
- 下载、解压和首次初始化均由 Rust 后台执行；Windows 下不会显示 SteamCMD 控制台窗口。
- 下载界面显示百分比、实时速度、已下载大小和总大小，失败时不会覆盖已有非空目录。

## 存储目录初始化

- 主窗口启动后会检查全局设置中的服务器存储目录和备份存储目录。
- 目录不存在时会自动递归创建；路径无效或创建失败时会在界面提示具体错误。
- 全局设置不再依赖 WebView `localStorage`，设置窗口保存后会写入 Rust 后端状态并同步到主窗口。

## 验证命令

```bash
npm install
npm run build
cargo test --manifest-path src-tauri/Cargo.toml
npm run tauri -- build --no-bundle
npm run tauri -- dev
```

## 发布规则

- GitHub Release 工作流位于 `.github/workflows/release.yml`。
- 只有推送形如 `v0.1.0`、`v1.2.3` 的 `v*.*.*` 版本标签时，才会触发 Release 构建。
- Release 工作流固定使用 `windows-latest`，并显式指定 `x86_64-pc-windows-msvc` 目标，只生成 Windows x64 发布产物。
- 示例：

```bash
git tag v0.1.0
git push origin v0.1.0
```

## 许可证

本项目采用 [MIT + No Capture 许可证（MITNC-1.1）](./LICENSE)。这是一份源码可用许可证，允许符合许可条件且未被第 2 条排除的用户商用、修改和再分发。第三方组件沿用各自的许可证。

## 参数参考

- [ARK Official Community Wiki · Server configuration](https://ark.wiki.gg/wiki/Server_configuration)
- [Tauri releases](https://github.com/tauri-apps/tauri/releases)
- [React versions](https://react.dev/versions)
- [Ant Design changelog](https://ant.design/components/changelog/)
