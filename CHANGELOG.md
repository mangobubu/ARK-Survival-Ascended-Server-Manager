# 更新日志

## 未发布

## v0.4.7

- Windows 上可以在 ASA 服务端运行时覆盖升级管理器。新版启动后核验原进程，恢复日志采集、在线玩家同步、停止与重启控制，以及已启用的崩溃守护。
- 新版启动的实例会把控制台输出写入本地文件，并保存每个日志文件已读取的位置。从 v0.4.6 首次升级可接管现有实例并续读游戏文件日志，旧进程仅写到匿名管道的输出受旧版采集方式限制。
- 修复 Windows 上 ASA 控制台延迟出现或重新显示后留在桌面的问题。管理器在实例运行期间持续检查游戏窗口，也支持通过 ASA Server API 加载器启动的实例。
- 修复批量导入 `.profile` 时，同一个 Windows 集群共享目录因长路径与 8.3 短路径写法不同而被误报为冲突的问题。导入时保留所选来源的目录写法，仍会提示不同目录和 MOD 加载顺序的差异。

## v0.4.6

本次发布汇总了 `v0.4.3` 之后的全部改动。[查看两个版本间的完整差异](https://github.com/mangobubu/ARK-Survival-Ascended-Server-Manager/compare/v0.4.3...v0.4.6)

### 实例迁移与配置

- 新增「批量导入 .profile」，可一次选择旧管理器的多个实例。导入前会核对 INI、地图存档和启动日志，列出需要确认的差异，并跳过已登记的目录。确认后会写回原服务端目录，请先停止对应旧服。
- 实例配置现有 309 个字段。导入导出会保留自定义 INI 节、重复条目和地图专属设置，从服务端目录重新加载配置时可预览差异。
- 创建实例时可选择集群共享目录、选择内置地图或填写模组地图代号。网络设置可从主机网卡列表选择 IP 地址。物品堆叠编辑器按需加载物品目录，并补充了中文物品名称。

### ASA Server API 与模组

- 在实例的「更多」菜单中部署或更新 ASA Server API，可识别手动安装的版本。更新会保留已有的 API 和插件配置，多个实例可复用同一版本的下载包。
- 新增「API 插件管理」，可浏览插件目录、查看已安装版本和可用更新，并在停服后安装、更新或卸载插件，支持导入本地 ZIP 安装包。
- 可在「MOD 设置」按 CurseForge 项目 ID 批量添加游戏模组。排查模组启动失败时，可从游戏日志查看 ArkApi 和 CurseForge 的加载记录，也可使用随附的 Windows 跟踪脚本定位联网错误。

### 运行监控与维护

- 实例列表并排显示本机和官方服务端版本，还可查看已安装的 ASA Server API 版本和游戏进程当前占用的物理内存。
- 玩家进出服时，应用日志和对应实例的窗口日志会显示中文提示。可直接复制应用日志、服务端日志及 RCON 日志用于排查问题。
- SteamCMD 初始化和服务端更新时会实时显示输出与安装进度。Windows 防火墙配置会检查已有的游戏和 RCON 入站规则，按需更新。

### 发布构建

- 修复 Windows 安装包发布时的前端依赖审计失败。构建锁文件已更新至 Vite `8.4.1`、PostCSS `8.5.34`、nanoid `3.3.20` 和 source-map-js `1.3.0`。
- 更新管理器使用的 Rust 网络与 ZIP 依赖，修复依赖审计发现的问题。备份、SteamCMD、ASA Server API 和插件安装共用的 ZIP 库已升级至 `9.9.0`。

## v0.4.3

- 将右侧 ServerConfig 扩展到 224 个字段，新增离线突袭保护、衰减、驯养上限、经验制作、聊天语音、伤害恢复及 ASA 启动参数等高频配置，并补齐搜索分组与字段提示。
- 为 `GameUserSettings.ini`、`Game.ini` 和 `Engine.ini` 引入按节与键合并机制，保留社区未知配置、注释和重复项，并通过所有权标记支持自定义 INI 安全清空与改名。
- 完善配置默认值、目标元数据、双向导入和 Rust 消费链校验，修正友军伤害拆分、PvE 衰减反向语义、部落联盟、保存间隔及软驯养上限销毁键名。
- 接入 CurseForge 官方 ASA MOD 搜索目录与加密 API Key 配置，支持分页检索、批量选择、版本信息和更新状态展示。
- 修复桌面端 CurseForge MOD 详情页与 API Key 申请页链接无法可靠唤起系统浏览器的问题，统一通过 Tauri opener 打开，并将桌面权限严格限制在 CurseForge HTTPS 域名范围；Web 端继续使用隔离的新标签页。
- 新增 Web 实例目录管理，支持目录浏览、新建文件与文件夹、重命名、复制、粘贴和删除；配置导入导出改用浏览器上传下载通道，桌面端原有流程保持不变。
- 增加实例目录边界、目录穿越、符号链接和 Windows 非法名称校验，并将删除操作纳入 Web 高风险一次性确认机制。
- 加固实例配置保存、应用重启、安装更新和停止流程的并发互斥、取消等待、进程身份核验与进程树退出确认，避免重复操作和误杀进程。
- 补充配置落盘保留、扩展字段往返、自定义配置安全、生命周期并发、进程终止、Web 文件管理和配置导入导出等回归验证。
- 同步项目版本号至 `0.4.3`，确保前端包版本、Tauri 配置、Cargo 包信息、锁文件和发布标签版本一致。

## v0.4.2

- 新增 ASA 建筑始终可拾取开关，对应 `GameUserSettings.ini` 的 `AlwaysAllowStructurePickup`；开启后建筑不再受放置后的快速拾取时间窗口限制。
- 建立建筑拾取配置联动：启用“始终可拾起建筑物”后禁用“建筑可拾取时间”输入，同时保留原数值，关闭开关后可继续使用原有时间设置。
- 保持 `StructurePickupHoldDuration` 独立可配置，避免把拾取长按触发时长与放置后的可拾取时间窗口混为一谈。
- 为新参数补齐前端类型、前后端默认值、`GameUserSettings.ini` 生成、已有配置导入与回归测试，确保新建、保存和导入行为一致。
- 同步项目版本号至 `0.4.2`，确保前端包版本、Tauri 配置、Cargo 包信息、锁文件和发布标签版本一致。

## v0.4.1

- 新增 ASA PvE 补给箱投放点建筑开关，对应 `GameUserSettings.ini` 的 `PvEAllowStructuresAtSupplyDrops`；开启后允许玩家在 PvE 补给箱投放点附近建筑，并在界面中明确标注仅对 PvE 模式生效。
- 新增 ASA 重点资源区建筑禁区开关，对应 `GameUserSettings.ini` 的 `EnableExtraStructurePreventionVolumes`；开启后禁止在地图预设的资源富集区域建筑，并明确说明该参数不是所有普通资源节点周围的全局禁建开关。
- 为两个新增配置项补齐前端类型、默认值、配置元数据、`GameUserSettings.ini` 生成与现有配置导入链路，确保新建实例、保存应用和导入已有服务端配置的行为一致。
- 补充配置生成与导入回归测试，验证两个官方布尔参数能够正确写入 `[ServerSettings]` 并从已有 `GameUserSettings.ini` 恢复到管理器配置。
- 完成配置元数据一致性校验、前端生产构建、Rust 格式检查、146 项 Rust 测试与严格 Clippy 检查，确认本次配置扩展及 `v0.3.9` 基线功能无回归。
- 同步项目版本号至 `0.4.1`，确保前端包版本、Tauri 配置、Cargo 包信息、锁文件和发布标签版本一致。

## v0.3.9

- 修复 Windows Server 2016 启动 ARK: Survival Ascended 服务端时，`amd_fidelityfx_dx12.dll` 因 `SetThreadDescription` 链接兼容性触发系统错误弹窗并阻塞启动的问题。
- 新增 ASA 子进程专用 Windows 错误模式启动封装，通过继承 `SEM_FAILCRITICALERRORS` 等标志抑制会卡住无人值守启动流程的系统模态框。
- 使用互斥锁串行保护进程级错误模式切换，并通过 RAII 在子进程创建完成后自动恢复管理器原有状态，避免多个实例并发启动时互相污染。
- 补充真实子进程错误模式继承与父进程恢复回归测试，完成完整 Rust 测试、严格 Clippy 检查、前端生产构建及桌面管理器启动验证。
- 同步项目版本号至 `0.3.9`，确保前端页脚、Tauri 配置、Cargo 包信息、锁文件和发布标签版本一致。

## v0.3.8

- 修复 ASA 服务端“采集数量倍率”保存并应用重启后仍可能表现为官方 1x 基础数量的问题，在继续写入 `GameUserSettings.ini` 的 `HarvestAmountMultiplier` 基础上，同步把采集倍率追加到启动 URL，确保本次启动明确使用管理器配置值。
- 同步为 `HarvestHealthMultiplier` 增加启动 URL 兜底，保持采集数量倍率与采集物耐久倍率的运行时配置链路一致。
- 优化“采集数量倍率”界面提示，明确该字段对应 `HarvestAmountMultiplier`，并提示 ASA 官方 1x 若显示 `+2`，设置 5x 理论应显示 `+10`。
- 补充采集倍率启动参数顺序测试，确保新增倍率参数位于 `ServerAdminPassword` 之前，不破坏 ASA 管理员密码必须作为尾部 URL 选项的兼容处理。
- 补充配置渲染测试覆盖 `HarvestAmountMultiplier=5` 与 `HarvestHealthMultiplier=1.5` 的 `GameUserSettings.ini` 写入结果，降低后续倍率配置回归风险。
- 完成 `cargo test` 与 `npm run build` 验证，确认后端配置生成、启动参数构建和前端构建无回归。
- 同步项目版本号至 `0.3.8`，确保前端包版本、Tauri 配置、Cargo 包信息、锁文件和发布标签版本一致。

## v0.3.7

- 新增 ASA 服务端玩家进退服日志识别，将 `joined this ARK`、`joined the server`、`Join succeeded`、`left this ARK`、`logged out` 等服务端日志事件转写到集群“应用日志”页签。
- 新增基于 RCON `ListPlayers` 的在线玩家名单快照差异检测，不再只依赖 ASA 原始游戏日志文本，玩家加入或退出会在下一次状态轮询后稳定写入应用日志。
- 应用日志现在会按现有格式显示 `[时间] [实例名] 玩家名 加入了服务器 / 退出了服务器`，便于在集群视角快速追踪玩家进入与登出。
- 抽离 `server_player_events` 解析模块并补充 RCON 玩家列表解析、在线玩家差异快照、中英文玩家名、引号玩家名、Join succeeded 与无关日志过滤单元测试，避免把普通 ASA 服务端日志误判为玩家事件。
- 保持服务端窗口日志与游戏日志文件原始输出不变，仅额外生成面向管理员阅读的应用日志，降低改动范围并避免破坏现有实例日志面板。
- 完成 `cargo clippy --manifest-path src-tauri\Cargo.toml --all-targets -- -D warnings`、`cargo test --manifest-path src-tauri\Cargo.toml`、`npm run build`、`npm run check:config-metadata` 与本地 Vite 预览浏览器验证，确认构建、后端测试和 Web 登录页加载无回归。
- 同步项目版本号至 `0.3.7`，确保前端页脚、Tauri 配置、Cargo 包信息、锁文件和发布标签版本一致。

## v0.3.6

- 修复 Web 端安装/更新 ASA 服务端时桌面端未同步显示下载/更新进度的问题，新增桌面端与 Web 端共用的 2 秒跨端同步兜底刷新机制。
- 修复 Web 端保存配置后桌面端集群日志不实时更新的问题，将配置保存、备份恢复、启动停止、Web 服务状态等用户可见日志统一改为实时事件发布。
- 收口剩余业务路径中的 `runtime.add_log(...)` 直写调用，仅保留 `command_events::emit_instance_log` 作为统一日志写入与广播入口，避免后续新增功能再次漏发实时日志事件。
- 优化前端日志追加逻辑，按日志 `id` 去重，避免实时事件与兜底刷新同时命中时出现重复日志。
- 完成 `npm run build`、`cargo check`、`cargo test` 与 Tauri 开发版启动验证，确认桌面端和 Web 端同步链路无回归。
- 同步项目版本号至 `0.3.6`，确保前端页脚、Tauri 配置、Cargo 包信息、锁文件和发布标签版本一致。

## v0.3.5

- 新增 Web 端运行主机 ASA 服务端文件夹选择器，点击添加实例中的目录按钮即可浏览服务器存储目录内的主机文件夹。
- 新增只读后端目录浏览命令 `list_host_directories`，返回子目录、上级目录、ASA 配置文件和 `ArkAscendedServer.exe` 检测结果。
- 保留桌面端 Tauri 原生目录选择器逻辑，Web 端选择目录后复用现有配置导入流程自动回填路径、端口、管理员密码、地图和 MOD 信息。
- 强化 Web 目录浏览路径边界，只允许访问服务器存储目录内的文件夹，并补充越界访问、最近存在目录回退和 ASA 目录识别单元测试。
- 完成 `npm run build`、`cargo test --manifest-path src-tauri\Cargo.toml` 和浏览器 Web 交互验证，确认 Web 端不再提示只能手动输入路径。
- 同步项目版本号至 `0.3.5`，确保前端页脚、Tauri 配置、Cargo 包信息和发布标签版本一致。

## v0.3.4

- 修复应用左下角页脚长期硬编码显示 `v0.1.0 Rust Backend`，导致版本号不随发布版本变化的问题。
- 改为通过 Vite 构建期从 `package.json` 注入前端版本常量，页脚统一展示当前应用版本，避免后续版本展示再次漂移。
- 同步 `package.json`、`package-lock.json`、Tauri 配置、Cargo 包信息与锁文件版本至 `0.3.4`。
- 补充前端 `__APP_VERSION__` 类型声明，保持 TypeScript 严格类型检查通过。
- 完成 `npm run build`、`npm run check:config-metadata`、`cargo test` 验证，并启动本地 Vite 页面通过浏览器确认页面加载与构建产物版本文案。

## v0.3.3

- 修复 OpenResty for Windows 启动时使用相对 Lua 路径，导致 `asa_security` 安全网关脚本无法加载、域名反向代理无法访问的问题。
- 将 OpenResty 生成配置中的 `lua_package_path` 与 IP 白名单 CIDR 文件路径统一写入标准化绝对路径，避免工作目录差异造成脚本或白名单文件读取失败。
- 强化 OpenResty 启动状态检测逻辑：启动前清理旧 PID 文件，启动后读取 PID 并确认进程真实存活，不再因空 PID 文件误判反代已启动。
- 优化 OpenResty 启动失败诊断信息，失败时会带出 PID 文件状态与最近错误日志，便于快速定位配置或运行时问题。
- 增加同配置重保存时的进程存活校验，OpenResty 被外部退出后会自动重新拉起，减少用户手动排障成本。
- 补充反向代理配置渲染回归测试，并完成 `cargo test` 与 `npm run build` 验证。
- 同步项目版本号至 `0.3.3`，并补充 Release 工作流可读取的版本更新日志。

## v0.3.2

- 修复启用域名反向代理 HTTPS 时，OpenResty 将证书相对路径误解析到 `web-reverse-proxy/conf/certs` 导致配置校验失败的问题。
- 调整 OpenResty 配置生成逻辑，SSL 证书链与私钥统一写入带引号的标准化绝对路径，兼容 Windows 用户目录与应用数据目录。
- 补充 HTTPS 证书路径渲染回归测试，确保后续不会再次生成 `certs/...` 或 `conf/certs/...` 形式的错误证书引用。
- 同步项目版本号至 `0.3.2`，并补充 Release 工作流可读取的版本更新日志。

## v0.3.1

- 修复腾讯云 DNSPod 在 ACME DNS-01 验证中遇到已存在 `_acme-challenge` TXT 记录时无法继续申请 SSL 证书的问题。
- 新增 DNSPod `DescribeRecordList` 与 `ModifyTXTRecord` 幂等处理流程，记录已存在时会自动查询并更新为本次 ACME 验证 token。
- 优化 DNS TXT 验证记录清理策略：新建记录会删除，复用记录会保留，被临时修改的已有记录会在验证结束后还原。
- 补充 DNSPod 查询、修改、记录已存在错误识别与 ACME 清理策略相关单元测试，降低后续回归风险。
- 同步项目版本号至 `0.3.1`，并让 Release 工作流读取当前 tag 对应的更新日志写入 GitHub Release 页面。
