import { Channel, invoke } from '@tauri-apps/api/core'
import { getWebApiBaseUrl, isTauriRuntime } from './runtime'
import { resolveMapSelection } from './data'
import type { ApiPluginAction, ApiPluginResource, InstalledApiPlugin } from './apiPlugins'
import type {
  AddInstancePayload,
  BatchModChange,
  ProfileDecision,
  ProfileImportFile,
  ProfileOutcome,
  ProfilePreview,
  AsaConfigMetadataDocument,
  BackupItem,
  CurseForgeModSearchResult,
  ExportResult,
  GlobalSettings,
  HostDirectoryListing,
  HostNetworkInterface,
  ImportResult,
  ImportedServerConfigPreview,
  InstanceDirectoryListing,
  InstanceDetailsEdits,
  InstanceEditorData,
  InstancePortKind,
  JobProgress,
  LogClearScope,
  LogLine,
  ManagerUpdate,
  MapSelection,
  ModItem,
  PortCheckResult,
  RconCursor,
  RconHistoryPage,
  ServerConfig,
  ServerInstance,
  SteamCmdCheck,
  SteamBuildReport,
  SteamCmdInstallEvent,
  SteamCmdInstallResult,
  WebAcmeCertificateStatus,
  WebSecurityBanRecord,
  WebSecurityUnbanResult,
} from './types'

export interface WebAuthStatus {
  configured: boolean
  captchaRequired: boolean
}

export interface WebCaptcha {
  required: boolean
  token: string
  imageSvg: string
  expiresInSeconds: number
}

export interface WebCaptchaInput {
  token: string
  answer: string
}

interface WebRiskConfirmation {
  token: string
  command: string
  expiresInSeconds: number
}

type WebCommandRisk = 'read' | 'write' | 'high'

interface WebCommandSecurityPolicy {
  command: string
  label: string
  risk: WebCommandRisk
}

interface WebExportTransfer {
  fileName: string
  content: string
  exportedInstances: number
}

const MAX_INSTANCE_CONFIG_UPLOAD_BYTES = 8 * 1024 * 1024

let webCommandSecurityPoliciesPromise: Promise<Map<string, WebCommandSecurityPolicy>> | null = null

export function getAuthorizedWebUrl(path: string) {
  const url = new URL(path, `${getWebApiBaseUrl()}/`)
  return url.toString()
}

async function parseWebApiPayload<T>(response: Response, fallbackError: string) {
  const payload = await response.json().catch(() => null) as { ok?: boolean; data?: T; error?: string } | null
  if (!response.ok || !payload?.ok) {
    throw new Error(payload?.error ?? fallbackError)
  }
  return payload.data as T
}

export async function getWebAuthStatus() {
  const response = await fetch(`${getWebApiBaseUrl()}/api/auth/status`)
  return parseWebApiPayload<WebAuthStatus>(response, '无法读取 Web 鉴权状态')
}

export async function getWebCaptcha() {
  const response = await fetch(`${getWebApiBaseUrl()}/api/auth/captcha`, {
    credentials: 'same-origin',
  })
  return parseWebApiPayload<WebCaptcha>(response, '无法刷新 Web 登录验证码')
}

export async function loginWeb(username: string, password: string, captcha?: WebCaptchaInput) {
  const response = await fetch(`${getWebApiBaseUrl()}/api/auth/login`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    credentials: 'same-origin',
    body: JSON.stringify({
      username,
      password,
      captchaToken: captcha?.token,
      captchaAnswer: captcha?.answer,
    }),
  })
  return parseWebApiPayload<void>(response, 'Web 登录失败')
}

export async function logoutWeb() {
  try {
    await fetch(`${getWebApiBaseUrl()}/api/auth/logout`, {
      method: 'POST',
      credentials: 'same-origin',
    })
  } finally {
    // Web 登录态仅由 HttpOnly Cookie 承载，前端不保存可读取 token。
  }
}

async function invokeCommand<T>(command: string, args: Record<string, unknown> = {}) {
  if (isTauriRuntime()) return invoke<T>(command, args)
  return webInvoke<T>(command, args)
}

// 专用确认框已列明操作对象，每个高风险 Web 请求仍需单独领取一次性令牌。
async function invokeConfirmedCommand<T>(command: string, args: Record<string, unknown>) {
  if (isTauriRuntime()) return invoke<T>(command, args)
  return sendWebCommand<T>(await getWebCommandSecurityPolicy(command), args)
}

async function webInvoke<T>(command: string, args: Record<string, unknown>) {
  const policy = await getWebCommandSecurityPolicy(command)
  if (policy.risk === 'high' && !window.confirm(
    `即将执行高风险 Web 管理操作：${policy.label}\n\n该操作可能修改服务器配置、执行 RCON、恢复备份，或删除实例及其目录内容。确认继续吗？`,
  )) {
    throw new Error('已取消高风险 Web 管理操作')
  }
  return sendWebCommand<T>(policy, args)
}

async function sendWebCommand<T>(policy: WebCommandSecurityPolicy, args: Record<string, unknown>) {
  const command = policy.command
  const payloadArgs = policy.risk === 'high'
    ? { ...args, riskConfirmationToken: await requestWebRiskToken(command) }
    : args
  const response = await fetch(`${getWebApiBaseUrl()}/api/invoke`, {
    method: 'POST',
    credentials: 'same-origin',
    headers: {
      'Content-Type': 'application/json',
    },
    body: JSON.stringify({ command, args: payloadArgs }),
  })

  return parseWebApiPayload<T>(response, `Web API 调用失败：${command}`)
}

async function getWebCommandSecurityPolicy(command: string) {
  const policies = await loadWebCommandSecurityPolicies()
  const policy = policies.get(command)
  if (!policy) {
    throw new Error(`Web 命令 ${command} 未出现在后端安全元数据中，已阻止执行`)
  }
  return policy
}

async function loadWebCommandSecurityPolicies() {
  if (!webCommandSecurityPoliciesPromise) {
    webCommandSecurityPoliciesPromise = fetch(`${getWebApiBaseUrl()}/api/commands/security`, {
      credentials: 'same-origin',
    })
      .then((response) => parseWebApiPayload<WebCommandSecurityPolicy[]>(response, '无法读取 Web 命令安全元数据'))
      .then((policies) => new Map(policies.map((policy) => [policy.command, policy])))
      .catch((error) => {
        webCommandSecurityPoliciesPromise = null
        throw error
      })
  }
  return webCommandSecurityPoliciesPromise
}

async function requestWebRiskToken(command: string) {
  const response = await fetch(`${getWebApiBaseUrl()}/api/risk/confirm`, {
    method: 'POST',
    credentials: 'same-origin',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ command }),
  })
  const confirmation = await parseWebApiPayload<WebRiskConfirmation>(response, '无法获取 Web 高风险操作确认令牌')
  return confirmation.token
}

export const getSettings = () => invokeCommand<GlobalSettings>('get_settings')

export const checkManagerUpdate = (refresh = false) => invokeCommand<ManagerUpdate | null>('check_manager_update', { refresh })

export const downloadManagerUpdate = (tag: string) => invokeCommand<void>('download_manager_update', { tag })

export const openConfirmedManagerUpdate = (tag: string) => invokeConfirmedCommand<void>('open_manager_update', { tag })

export const getAsaConfigMetadata = () => invokeCommand<AsaConfigMetadataDocument>('get_asa_config_metadata')

export const saveSettings = (settings: GlobalSettings) => invokeCommand<GlobalSettings>('save_settings', { settings })

export const listWebSecurityBans = () => invokeCommand<WebSecurityBanRecord[]>('list_web_security_bans')

export const getWebAcmeCertificateStatus = () => invokeCommand<WebAcmeCertificateStatus | null>('get_web_acme_certificate_status')

export const unbanWebSecurityIp = (ip: string) => invokeCommand<WebSecurityUnbanResult>('unban_web_security_ip', { ip })

export const checkSteamCmd = (path: string) => invokeCommand<SteamCmdCheck>('check_steamcmd', { path })

export const installSteamCmd = (parentPath: string, onEvent: (event: SteamCmdInstallEvent) => void) => {
  if (isTauriRuntime()) {
    const progress = new Channel<SteamCmdInstallEvent>()
    progress.onmessage = onEvent
    return invoke<SteamCmdInstallResult>('install_steamcmd', { parentPath, progress })
  }
  return invokeCommand<SteamCmdInstallResult>('install_steamcmd', { parentPath })
}

export const listInstances = () => invokeCommand<ServerInstance[]>('list_instances')

export const getOfficialServerVersion = () => invokeCommand<string>('get_official_server_version')

export const getSteamBuildStatus = (refresh = false) =>
  invokeCommand<SteamBuildReport>('get_steam_build_status', { refresh })

export const suggestInstancePorts = () =>
  invokeCommand<Record<InstancePortKind, number | null>>('suggest_instance_ports')

export const checkInstancePort = (port: number, portKind: InstancePortKind) =>
  invokeCommand<PortCheckResult>('check_instance_port', { port, portKind })

export const createInstance = (payload: AddInstancePayload) => invokeCommand<ServerInstance>('create_instance', { payload })

export const duplicateInstance = (sourceId: string, name: string, map: MapSelection, installPath: string) =>
  invokeCommand<ServerInstance>('duplicate_instance', { sourceId, payload: { name, map: resolveMapSelection(map), installPath } })

export const readServerDirectoryConfig = (path: string) =>
  invokeCommand<ImportedServerConfigPreview>('read_server_directory_config', { path })

export const listHostDirectories = (path?: string | null) =>
  invokeCommand<HostDirectoryListing>('list_host_directories', { path: path ?? null })

export const listHostNetworkInterfaces = () =>
  invokeCommand<HostNetworkInterface[]>('list_host_network_interfaces')

export const getInstanceEditor = (instanceId: string) =>
  invokeCommand<InstanceEditorData>('get_instance_editor', { instanceId })

export const getInstanceMods = (instanceId: string) =>
  invokeCommand<ModItem[]>('get_instance_mods', { instanceId })

export interface BatchOutcome {
  instanceId: string
  ok: boolean
  message: string
  skipped?: boolean
}

export const batchSaveInstanceConfig = (instanceIds: string[], patch: Partial<ServerConfig> & { modChanges?: BatchModChange[] }) =>
  invokeCommand<BatchOutcome[]>('batch_save_instance_config', { instanceIds, patch })

type SavedInstance = ServerInstance & { editor?: InstanceEditorData | null }

export async function saveInstanceConfig(
  instanceId: string,
  config: ServerConfig,
  mods: ModItem[],
  edits: InstanceDetailsEdits,
  sourceClientId: string,
) {
  const details = { ...edits, map: edits.map && resolveMapSelection(edits.map) }
  const args = { instanceId, config, mods, details, sourceClientId }
  const command = 'save_instance_config'
  if (isTauriRuntime()) return invoke<SavedInstance>(command, args)
  // 编辑器自动保存不弹出逐次确认框，Web 请求仍按原策略逐次领取一次性令牌。
  return sendWebCommand<SavedInstance>(await getWebCommandSecurityPolicy(command), args)
}

export const updateInstanceMods = (instanceId: string, mods: ModItem[]) =>
  invokeCommand<ModItem[]>('update_instance_mods', { instanceId, mods })

export const checkModUpdates = (mods: ModItem[]) => invokeCommand<ModItem[]>('check_mod_updates', { mods })

export const searchCurseForgeMods = (query: string, index: number, pageSize: number) =>
  invokeCommand<CurseForgeModSearchResult>('search_curseforge_mods', { query, index, pageSize })

export const installOrUpdateInstance = (instanceId: string, onProgress: (progress: JobProgress) => void) => {
  if (!isTauriRuntime()) return invokeCommand<ServerInstance>('install_or_update_instance', { instanceId })
  const progress = new Channel<JobProgress>()
  progress.onmessage = onProgress
  return invoke<ServerInstance>('install_or_update_instance', { instanceId, progress })
}

export const enqueueInstanceUpdates = (instanceIds: string[]) =>
  invokeCommand<Array<{ instanceId: string; error: string }>>('enqueue_instance_updates', { instanceIds })

export const startInstance = (instanceId: string) => invokeCommand<ServerInstance>('start_instance', { instanceId })

export const deployServerApi = (instanceId: string) => invokeCommand<string>('deploy_server_api', { instanceId })

export const listApiPluginCatalog = (refresh = false) =>
  invokeCommand<{ items: ApiPluginResource[]; warning: string | null }>('list_api_plugin_catalog', { refresh })

export const listInstalledApiPlugins = (instanceId: string) =>
  invokeCommand<{ apiReady: boolean; plugins: InstalledApiPlugin[] }>('list_installed_api_plugins', { instanceId })

export const manageApiPlugin = (instanceId: string, action: ApiPluginAction) =>
  invokeCommand<string>('manage_api_plugin', { instanceId, action })

export function batchManageApiPlugin(targets: { instanceId: string; folder?: string }[], action: ApiPluginAction) {
  // 已安装的目录名可能因插件版本而异，每个目标单独传递。
  const { folder: _, ...operation } = action
  return invokeCommand<BatchOutcome[]>('batch_manage_api_plugin', { targets, action: operation })
}

export const stopConfirmedInstance = (instanceId: string) => invokeConfirmedCommand<ServerInstance>('stop_instance', { instanceId })

export const restartConfirmedInstance = (instanceId: string) => invokeConfirmedCommand<ServerInstance>('restart_instance', { instanceId })

export const refreshInstanceStatus = (instanceId: string) => invokeCommand<ServerInstance>('refresh_instance_status', { instanceId })

export const executeRconCommand = (instanceId: string, command: string) =>
  invokeCommand<string>('execute_rcon_command', { instanceId, command })

export const queryRconHistory = (instanceId: string, cursor?: RconCursor, direction?: 'latest' | 'before' | 'after') =>
  invokeCommand<RconHistoryPage>('query_rcon_history', { instanceId, cursor, direction })

export const clearRconHistory = (instanceId: string) =>
  invokeCommand<void>('clear_rcon_history', { instanceId })

export const queryLogs = (limit: number, history: LogLine[]) =>
  invokeCommand<LogLine[] | { append: LogLine[] }>('query_logs', {
    limit,
    cursor: history.length ? {
      firstId: history[0].id, lastId: history[history.length - 1].id, count: history.length,
    } : undefined,
  })

export const clearLogs = () => invokeCommand<void>('clear_logs')

export const clearScopedLogs = (scope: LogClearScope) =>
  invokeCommand<void>('clear_scoped_logs', {
    source: scope.source,
    instance: scope.instance ?? undefined,
    serverLogKind: scope.serverLogKind ?? undefined,
  })

export const createBackup = (instanceId: string) => invokeCommand<BackupItem>('create_backup', { instanceId })

export const listBackups = (instanceId: string) => invokeCommand<BackupItem[]>('list_backups', { instanceId })

export const restoreBackup = (instanceId: string, backupPath: string) =>
  invokeCommand<void>('restore_backup', { instanceId, backupPath })

function downloadWebExport(transfer: WebExportTransfer): ExportResult {
  const blob = new Blob([transfer.content], { type: 'application/json;charset=utf-8' })
  const url = URL.createObjectURL(blob)
  const anchor = document.createElement('a')
  anchor.href = url
  anchor.download = transfer.fileName
  anchor.style.display = 'none'
  document.body.appendChild(anchor)
  anchor.click()
  anchor.remove()
  window.setTimeout(() => URL.revokeObjectURL(url), 60_000)
  return {
    path: transfer.fileName,
    exportedInstances: transfer.exportedInstances,
  }
}

export const exportInstanceConfig = async (instanceIds: string[]) => {
  if (isTauriRuntime()) {
    return invoke<ExportResult>('export_instance_config', { instanceIds })
  }
  const transfer = await webInvoke<WebExportTransfer>('export_instance_config_for_download', { instanceIds })
  return downloadWebExport(transfer)
}

export const exportCluster = async () => {
  if (isTauriRuntime()) return invoke<ExportResult>('export_cluster')
  const transfer = await webInvoke<WebExportTransfer>('export_cluster_for_download', {})
  return downloadWebExport(transfer)
}

export const importInstanceConfig = (path: string) => invokeCommand<ImportResult>('import_instance_config', { path })

export const previewProfileImport = (files: ProfileImportFile[]) =>
  invokeCommand<ProfilePreview[]>('preview_profile_import', { files })

export const importProfiles = (files: ProfileImportFile[], decisions: Record<string, ProfileDecision>) =>
  invokeCommand<ProfileOutcome[]>('import_profiles', { files, decisions })

export const importInstanceConfigFile = async (file: File) => {
  if (isTauriRuntime()) {
    throw new Error('桌面端导入实例配置应使用系统文件选择器')
  }
  if (!file.name.toLowerCase().endsWith('.json')) {
    throw new Error('Web 导入仅支持 .json 格式的 ASA 实例导出文件')
  }
  if (file.size > MAX_INSTANCE_CONFIG_UPLOAD_BYTES) {
    throw new Error(`Web 导入文件不能超过 ${MAX_INSTANCE_CONFIG_UPLOAD_BYTES / 1024 / 1024} MB`)
  }
  return webInvoke<ImportResult>('import_instance_config_upload', {
    fileName: file.name,
    content: await file.text(),
  })
}

export const listInstanceFiles = (instanceId: string, path?: string | null) =>
  invokeCommand<InstanceDirectoryListing>('list_instance_files', { instanceId, path: path ?? null })

export const createInstanceFileEntry = (
  instanceId: string,
  parentPath: string,
  name: string,
  entryType: 'directory' | 'file',
) => invokeCommand<string>('create_instance_file_entry', { instanceId, parentPath, name, entryType })

export const renameInstanceFileEntry = (instanceId: string, path: string, newName: string) =>
  invokeCommand<string>('rename_instance_file_entry', { instanceId, path, newName })

export const copyInstanceFileEntry = (instanceId: string, sourcePath: string, targetDirectory: string) =>
  invokeCommand<string>('copy_instance_file_entry', { instanceId, sourcePath, targetDirectory })

export const deleteInstanceFileEntry = (instanceId: string, path: string) =>
  invokeCommand<void>('delete_instance_file_entry', { instanceId, path })

export const deleteInstance = (instanceId: string) => invokeCommand<ServerInstance>('delete_instance', { instanceId })

export const openInstanceDirectory = (instanceId: string) => invokeCommand<void>('open_instance_directory', { instanceId })

export const openDirectoryPath = (path: string) => invokeCommand<void>('open_directory_path', { path })
