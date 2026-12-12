import { Suspense, lazy, type Key, useCallback, useEffect, useEffectEvent, useMemo, useRef, useState } from 'react'
import {
  CheckCircleOutlined,
  CloudDownloadOutlined,
  CloudServerOutlined,
  DatabaseOutlined,
  ExclamationCircleFilled,
  FolderOpenOutlined,
  PlayCircleFilled,
  ReloadOutlined,
  SaveOutlined,
  SettingOutlined,
  StopFilled,
  TeamOutlined,
} from '@ant-design/icons'
import { WebviewWindow } from '@tauri-apps/api/webviewWindow'
import { open } from '@tauri-apps/plugin-dialog'
import { Button, Empty, message, Modal, Space, Splitter, Typography } from 'antd'
import type { MenuProps } from 'antd'
import { defaultConfig, mapSelectionError } from './data'
import {
  Logo,
  PanelLoading,
  StatCard,
  instanceStopAction,
  isInstanceInactive,
  serverApiAction,
  enforceRequiredRconConfig,
} from './appShell'
import { QuickActions } from './appDashboardPanels'
import { ClusterLogCard, type ClusterLogHandle } from './ClusterLogCard'
import {
  mergeJobProgress,
  parseSteamCmdProgressLog,
} from './jobProgressView'
import InstanceTable from './InstanceTable'
import type { ConfigPanelNavigation } from './ConfigPanel'
import WebInstanceFileManagerDialog from './WebInstanceFileManagerDialog'
import AppChildDialog, { type WebDialogState } from './AppChildDialog'
import {
  checkModUpdates,
  createBackup,
  deleteInstance as deleteInstanceCommand,
  deployServerApi,
  exportCluster,
  exportInstanceConfig,
  getInstanceConfig,
  getInstanceMods,
  importInstanceConfig,
  importInstanceConfigFile,
  installOrUpdateInstance,
  enqueueInstanceUpdates,
  listInstances,
  openDirectoryPath,
  openInstanceDirectory,
  refreshInstanceStatus,
  submitInstanceConfig,
  startInstance as startInstanceCommand,
  stopConfirmedInstance,
  suggestInstancePorts,
} from './backendApi'
import { isTauriRuntime } from './runtime'
import SteamCmdSetup from './SteamCmdSetup'
import { currentWindowBackgroundColor } from './themePreference'
import {
  ADD_INSTANCE_CREATED_EVENT,
  INSTANCE_CONFIG_CHANGED_EVENT,
  INSTANCE_DELETED_EVENT,
  INSTANCE_STATUS_EVENT,
  INSTANCES_CHANGED_EVENT,
  JOB_PROGRESS_EVENT,
  subscribeBackendEvent,
  type InstanceConfigChangedEvent,
} from './syncEvents'
import type {
  GlobalSettings,
  InstanceDetailsEdits,
  InstanceCreatedEvent,
  JobProgress,
  LogLine,
  ModItem,
  ServerConfig,
  ServerInstance,
} from './types'
import { ADD_INSTANCE_WINDOW_LABEL, MAIN_WINDOW_LABEL, RCON_WINDOW_LABEL_PREFIX } from './windowEvents'

const { Text } = Typography
const ConfigPanel = lazy(() => import('./ConfigPanel'))
const ProfileImportDialog = lazy(() => import('./ProfileImportDialog'))
const PLAYER_STATUS_POLL_INTERVAL_MS = 5_000
const BACKEND_SYNC_WATCHDOG_INTERVAL_MS = 2_000
const appVersionLabel = `v${__APP_VERSION__} Rust Backend`
// 每个窗口或标签页单独生成，局域网 HTTP 页面也能使用 getRandomValues。
const configEditorId = crypto.getRandomValues(new Uint32Array(4)).join('-')

type ConfigOperationKind = 'save' | 'apply'

function draftValidationError(config: ServerConfig, details: InstanceDetailsEdits) {
  if (!config.sessionName.trim()) return '请输入实例名称'
  if (details.installPath !== undefined && !details.installPath.trim()) return '请输入实例目录'
  if (!config.adminPassword) return '请先设置管理员密码，RCON 必须保持启用'
  return details.map && mapSelectionError(details.map)
}

interface ConfigOperation {
  id: number
  instanceId: string
  kind: ConfigOperationKind
}

// 实例列表和实时状态事件中的字段都是标量。
function sameInstance(a: ServerInstance, b: ServerInstance) {
  const keys = Object.keys(a) as (keyof ServerInstance)[]
  return keys.length === Object.keys(b).length && keys.every(key => a[key] === b[key])
}

function stopConfirmationOptions(items: ServerInstance[]) {
  if (items.length === 1) {
    const [item] = items
    const isUpdating = instanceStopAction(item.status) === 'cancelUpdate'
    return {
      title: isUpdating ? `取消 ${item.name} 的安装/更新？` : `停止 ${item.name}？`,
      content: isUpdating
        ? '管理器将取消当前安装或更新任务，并把实例状态恢复为已停止。'
        : '管理器将优先通过 RCON 保存世界，再停止服务端进程。',
      okText: isUpdating ? '取消更新' : '保存并停止',
    }
  }

  const actionLabels = { stop: '保存并停止', cancelUpdate: '取消安装/更新' }
  return {
    title: `批量停止服务器（已选 ${items.length} 台）`,
    content: (
      <ul className="themed-scrollbar" style={{ maxHeight: '40vh', overflowY: 'auto', overflowWrap: 'anywhere', paddingInlineStart: 20 }}>
        {items.map(item => {
          const action = instanceStopAction(item.status)
          const skipLabel = item.status === 'stopped' ? '已停止，跳过' : '停止中，跳过'
          return <li key={item.id}><strong>{item.name}</strong> · {action ? actionLabels[action] : skipLabel}</li>
        })}
      </ul>
    ),
    okText: '确定停止',
  }
}

interface AppProps {
  globalSettings: GlobalSettings
  settingsReady: boolean
  onSettingsChange: (settings: GlobalSettings) => void
}

export default function App({ globalSettings, settingsReady, onSettingsChange }: AppProps) {
  const [instances, setInstances] = useState<ServerInstance[]>([])
  const [selectedId, setSelectedId] = useState('')
  const [selectedRows, setSelectedRows] = useState<Key[]>([])
  const [config, setConfig] = useState<ServerConfig>(defaultConfig)
  const [details, setDetails] = useState<InstanceDetailsEdits>({})
  const [configLoad, setConfigLoad] = useState<{ id: string; error?: string }>({ id: '' })
  const configNavigation = useRef<ConfigPanelNavigation>({ activeTab: 'basic', search: '', positions: {} })
  const [mods, setMods] = useState<ModItem[]>([])
  const clusterLogRef = useRef<ClusterLogHandle>(null)
  const [dirty, setDirty] = useState(false)
  const savedConfigRef = useRef<Partial<ServerConfig>>({})
  const savedModsRef = useRef<ModItem[]>([])
  const childWindowBackgroundColor = currentWindowBackgroundColor(globalSettings.theme)
  const [jobProgress, setJobProgress] = useState<Record<string, JobProgress>>({})
  const [checkingMods, setCheckingMods] = useState(false)
  const [configOperation, setConfigOperation] = useState<ConfigOperation | null>(null)
  const [applyConfirmationOpen, setApplyConfirmationOpen] = useState(false)
  const [webDialog, setWebDialog] = useState<WebDialogState>(null)
  const [webFileManagerInstance, setWebFileManagerInstance] = useState<ServerInstance | null>(null)
  const webImportInputRef = useRef<HTMLInputElement>(null)
  const [profileImportOpen, setProfileImportOpen] = useState(false)
  const instancesRef = useRef<ServerInstance[]>([])
  const selectedIdRef = useRef('')
  const configRevisionRef = useRef(0)
  const configLoadSequence = useRef(0)
  const configOperationRef = useRef<ConfigOperation | null>(null)
  const configOperationSequenceRef = useRef(0)
  const applyConfirmationOpenRef = useRef(false)
  const statusPollInFlightRef = useRef(false)
  const steamCmdProgressSamplesRef = useRef<Record<string, { downloadedBytes: number; lineId: number }>>({})
  const [messageApi, contextHolder] = message.useMessage()
  const [modal, modalContext] = Modal.useModal()

  const selected = instances.find((item) => item.id === selectedId)
  const draftReady = !!selected && selected.id === configLoad.id && !configLoad.error
  const selectedItems = useMemo(() => {
    const ids = new Set(selectedRows)
    return instances.filter(item => ids.has(item.id))
  }, [instances, selectedRows])
  const configOperationBusy = configOperation !== null
  const savingConfig = configOperation?.kind === 'save'
  const applyingConfig = configOperation?.kind === 'apply'
  const selectedLifecycleBusy = selected
    ? ['starting', 'stopping', 'queued', 'updating', 'backingUp'].includes(selected.status)
    : false
  const running = instances.filter((item) => item.status === 'running').length
  const totalPlayers = instances.reduce((sum, item) => sum + item.players, 0)
  const playerCapacity = instances.reduce((sum, item) => sum + item.maxPlayers, 0)
  useEffect(() => {
    instancesRef.current = instances
  }, [instances])

  useEffect(() => {
    selectedIdRef.current = selectedId
  }, [selectedId])

  const replaceInstance = useCallback((next: ServerInstance) => {
    setInstances((current) => {
      const existing = current.find(item => item.id === next.id)
      if (existing && sameInstance(existing, next)) return current
      const updated = existing
        ? current.map(item => item.id === next.id ? next : item)
        : [...current, next]
      instancesRef.current = updated
      return updated
    })
  }, [])

  const pollLiveInstanceStatus = useCallback(async () => {
    if (statusPollInFlightRef.current) return

    const liveInstanceIds = instancesRef.current
      .filter((item) => item.status === 'running' || item.status === 'starting')
      .map((item) => item.id)
    if (liveInstanceIds.length === 0) return

    statusPollInFlightRef.current = true
    try {
      const results = await Promise.allSettled(liveInstanceIds.map((id) => refreshInstanceStatus(id)))
      results.forEach((result) => {
        if (result.status === 'fulfilled') replaceInstance(result.value)
      })
    } finally {
      statusPollInFlightRef.current = false
    }
  }, [replaceInstance])

  useEffect(() => {
    const timer = window.setInterval(() => {
      void pollLiveInstanceStatus()
    }, PLAYER_STATUS_POLL_INTERVAL_MS)
    return () => window.clearInterval(timer)
  }, [pollLiveInstanceStatus])

  const updateJobProgressFromLog = useCallback((line: LogLine) => {
    const instance = instancesRef.current.find((item) => item.name === line.instance)
    if (instance?.status !== 'updating') return

    const previous = steamCmdProgressSamplesRef.current[instance.id]
    // 轮询会重放实时通道已经收到的日志，后端的毫秒日志 ID 可用来去重和计算间隔。
    if (previous && line.id <= previous.lineId) return
    const parsed = parseSteamCmdProgressLog(line.message)
    if (!parsed) return
    const elapsedSeconds = previous ? (line.id - previous.lineId) / 1000 : 0
    const bytesPerSecond = previous && elapsedSeconds > 0 && parsed.downloadedBytes >= previous.downloadedBytes
      ? Math.round((parsed.downloadedBytes - previous.downloadedBytes) / elapsedSeconds)
      : 0

    steamCmdProgressSamplesRef.current[instance.id] = {
      downloadedBytes: parsed.downloadedBytes,
      lineId: line.id,
    }

    setJobProgress((current) => {
      if (current[instance.id]?.phase === 'deployingApi') return current
      const next: JobProgress = {
        jobId: `steamcmd-log-${line.id}`,
        instanceId: instance.id,
        phase: parsed.phase,
        percent: parsed.percent,
        message: 'SteamCMD progress',
        detail: line.message,
        downloadedBytes: parsed.downloadedBytes,
        totalBytes: parsed.totalBytes,
        bytesPerSecond,
      }
      return {
        ...current,
        [instance.id]: mergeJobProgress(current[instance.id], next),
      }
    })
  }, [])

  const loadInstances = useCallback(async () => {
    const loaded = await listInstances()
    setInstances(current => {
      const previous = new Map(current.map(item => [item.id, item]))
      const next = loaded.map(item => {
        const existing = previous.get(item.id)
        return existing && sameInstance(existing, item) ? existing : item
      })
      const unchanged = next.length === current.length && next.every((item, i) => item === current[i])
      instancesRef.current = unchanged ? current : next
      return instancesRef.current
    })
    setSelectedId((current) => {
      const next = current && loaded.some((item) => item.id === current)
        ? current
        : loaded[0]?.id ?? ''
      selectedIdRef.current = next
      return next
    })
    const ids = new Set(loaded.map(item => item.id))
    setSelectedRows(current => current.every(id => ids.has(String(id))) ? current : current.filter(id => ids.has(String(id))))
    return loaded
  }, [])

  const loadInstanceDetails = useCallback(async (instanceId: string) => {
    if (!instanceId) return
    const sequence = ++configLoadSequence.current
    setConfigLoad({ id: '' })
    try {
      const [loadedConfig, loadedMods] = await Promise.all([getInstanceConfig(instanceId), getInstanceMods(instanceId)])
      if (selectedIdRef.current !== instanceId || configLoadSequence.current !== sequence) return
      configRevisionRef.current += 1
      savedConfigRef.current = loadedConfig
      savedModsRef.current = loadedMods
      const name = instancesRef.current.find(item => item.id === instanceId)?.name ?? defaultConfig.sessionName
      setConfig(enforceRequiredRconConfig({ ...defaultConfig, sessionName: name, ...loadedConfig }))
      setConfigLoad({ id: instanceId })
      setDetails({})
      setMods(loadedMods)
      setDirty(false)
    } catch (error) {
      if (selectedIdRef.current === instanceId && configLoadSequence.current === sequence) {
        setConfigLoad({ id: instanceId, error: String(error) })
      }
    }
  }, [])

  const updateJobProgressFromLogs = useCallback((lines: LogLine[]) => {
    if (instancesRef.current.some(item => item.status === 'updating')) lines.forEach(updateJobProgressFromLog)
  }, [updateJobProgressFromLog])

  const refreshLogs = useCallback(async () => {
    await clusterLogRef.current?.refresh()
  }, [])

  useEffect(() => {
    void Promise.all([loadInstances(), refreshLogs()]).catch((error) => {
      messageApi.error(`初始化管理器状态失败：${String(error)}`)
    })
  }, [loadInstances, messageApi, refreshLogs])

  useEffect(() => {
    void loadInstanceDetails(selectedId)
  }, [loadInstanceDetails, selectedId])

  useEffect(() => {
    let pending = false
    const sync = async () => {
      if (pending || document.hidden) return
      pending = true
      const results = await Promise.allSettled([loadInstances(), refreshLogs()])
      pending = false
      for (const result of results) {
        if (result.status === 'rejected') console.error('刷新跨端同步状态失败', result.reason)
      }
    }
    const timer = window.setInterval(sync, BACKEND_SYNC_WATCHDOG_INTERVAL_MS)
    document.addEventListener('visibilitychange', sync)
    return () => {
      window.clearInterval(timer)
      document.removeEventListener('visibilitychange', sync)
    }
  }, [loadInstances, refreshLogs])

  const installInstance = useCallback(async (item: ServerInstance) => {
    try {
      const updated = await installOrUpdateInstance(item.id, (progress) => {
        setJobProgress((current) => ({
          ...current,
          [item.id]: mergeJobProgress(current[item.id], progress),
        }))
      })
      replaceInstance(updated)
      messageApi.success(`${item.name} 服务端文件校验完成，构建信息见实例日志`)
      await refreshLogs()
    } catch (error) {
      const errorText = String(error)
      if (errorText.includes('取消')) {
        setJobProgress((current) => ({
          ...current,
          [item.id]: {
            jobId: `cancelled-${Date.now()}`,
            instanceId: item.id,
            phase: 'cancelled',
            percent: 0,
            message: '安装/更新已取消',
            detail: null,
            downloadedBytes: 0,
            totalBytes: null,
            bytesPerSecond: 0,
          },
        }))
        messageApi.info(`${item.name} 安装/更新已取消`)
      } else {
        setJobProgress((current) => ({
          ...current,
          [item.id]: {
            jobId: `failed-${Date.now()}`,
            instanceId: item.id,
            phase: 'failed',
            percent: 0,
            message: errorText,
            detail: errorText,
            downloadedBytes: 0,
            totalBytes: null,
            bytesPerSecond: 0,
          },
        }))
        messageApi.error(`${item.name} 安装/更新失败：${errorText}`)
      }
      await refreshLogs()
    }
  }, [messageApi, refreshLogs, replaceInstance])

  const onInstanceCreated = useEffectEvent(({ instance }: InstanceCreatedEvent) => {
    replaceInstance(instance)
    if (!dirty) {
      selectedIdRef.current = instance.id
      setSelectedId(instance.id)
    }
    void refreshLogs()
    messageApi.success(`${instance.name} 已添加，游戏端口 ${instance.gamePort}，RCON 端口 ${instance.rconPort}`)
  })

  const onConfigChanged = useEffectEvent((payload: InstanceConfigChangedEvent) => {
    if (payload.sourceClientId === configEditorId) return
    replaceInstance(payload.instance)
    if (payload.instanceId !== selectedIdRef.current) return
    if (dirty && draftReady) {
      messageApi.info('检测到另一端已更新当前实例配置；已保留你本地尚未保存的编辑')
      return
    }
    configRevisionRef.current += 1
    configLoadSequence.current += 1
    savedConfigRef.current = payload.config
    savedModsRef.current = payload.mods
    setConfig(enforceRequiredRconConfig({ ...defaultConfig, sessionName: payload.instance.name, ...payload.config }))
    setConfigLoad({ id: payload.instanceId })
    setDetails({})
    setMods(payload.mods)
    setDirty(false)
  })

  useEffect(() => {
    let disposed = false
    const unlisteners: Array<() => void> = []

    unlisteners.push(subscribeBackendEvent(INSTANCE_STATUS_EVENT, (instance) => {
      if (!disposed) replaceInstance(instance)
    }))

    unlisteners.push(subscribeBackendEvent(JOB_PROGRESS_EVENT, (progress) => {
      if (disposed || !progress.instanceId) return
      setJobProgress((current) => ({
        ...current,
        [progress.instanceId as string]: mergeJobProgress(current[progress.instanceId as string], progress),
      }))
    }))

    unlisteners.push(subscribeBackendEvent(ADD_INSTANCE_CREATED_EVENT, (eventPayload) => {
      if (!disposed) onInstanceCreated(eventPayload)
    }))

    unlisteners.push(subscribeBackendEvent(INSTANCE_CONFIG_CHANGED_EVENT, onConfigChanged))

    unlisteners.push(subscribeBackendEvent(INSTANCE_DELETED_EVENT, (removed) => {
      if (disposed) return
      setInstances((current) => {
        const updated = current.filter((item) => item.id !== removed.id)
        instancesRef.current = updated
        return updated
      })
      setSelectedRows((current) => current.filter((id) => id !== removed.id))
      setJobProgress((current) => {
        const next = { ...current }
        delete next[removed.id]
        return next
      })
      if (selectedIdRef.current === removed.id) {
        selectedIdRef.current = ''
        configRevisionRef.current += 1
        setSelectedId('')
        setConfig(defaultConfig)
        setMods([])
        setDirty(false)
      }
    }))

    unlisteners.push(subscribeBackendEvent(INSTANCES_CHANGED_EVENT, () => {
      if (!disposed) void loadInstances().catch((error) => console.error('同步实例列表失败', error))
    }))

    return () => {
      disposed = true
      unlisteners.forEach((unlisten) => unlisten())
    }
  }, [loadInstances, messageApi, refreshLogs, replaceInstance])

  const deployApi = useCallback(async (item: ServerInstance) => {
    const key = `deploy-api-${item.id}`
    messageApi.open({ key, type: 'loading', content: `${item.name} 正在检查并${serverApiAction(item)}…`, duration: 0 })
    try {
      const result = await deployServerApi(item.id)
      messageApi.open({ key, type: 'success', content: `${item.name}：${result}` })
    } catch (error) {
      const detail = String(error)
      messageApi.open({ key, type: detail.includes('取消') ? 'info' : 'error', content: `${item.name}：${detail}` })
    }
  }, [messageApi])

  const startInstance = useCallback(async (item: ServerInstance) => {
    try {
      const updated = await startInstanceCommand(item.id)
      replaceInstance(updated)
      if (updated.status === 'starting') {
        messageApi.info(`${item.name} 正在启动，等待服务端确认可加入`)
      } else if (updated.status === 'running') {
        messageApi.success(`${item.name} 已在运行`)
      }
      await refreshLogs()
    } catch (error) {
      messageApi.error(`${item.name} 启动失败：${String(error)}`)
    }
  }, [messageApi, refreshLogs, replaceInstance])

  const submitStopRequests = useCallback(async (items: ServerInstance[]) => {
    let submitted = 0
    for (const item of items) {
      const action = instanceStopAction(item.status)
      if (!action) continue
      const latest = instancesRef.current.find(instance => instance.id === item.id)
      if (!latest || instanceStopAction(latest.status) !== action) {
        messageApi.info(`${item.name} 状态已变化，已跳过`)
        continue
      }
      try {
        const updated = await stopConfirmedInstance(item.id)
        replaceInstance(updated)
        if (action === 'cancelUpdate') {
          setJobProgress((current) => ({
            ...current,
            [item.id]: {
              jobId: `cancelled-${Date.now()}`,
              instanceId: item.id,
              phase: 'cancelled',
              percent: 0,
              message: '安装/更新取消请求已发送',
              detail: null,
              downloadedBytes: 0,
              totalBytes: null,
              bytesPerSecond: 0,
            },
          }))
        }
        submitted += 1
      } catch (error) {
        messageApi.error(`${item.name} 停止请求失败：${String(error)}`)
      }
    }
    if (submitted === 0) return
    if (items.length === 1) {
      const [item] = items
      messageApi.success(instanceStopAction(item.status) === 'cancelUpdate' ? `${item.name} 安装/更新取消请求已发送` : `${item.name} 停止请求已发送，后台继续处理`)
    } else {
      messageApi.success(`已向 ${submitted} 台服务器发送停止请求，后台继续处理`)
    }
    await refreshLogs().catch(error => messageApi.warning(`刷新日志失败：${String(error)}`))
  }, [messageApi, refreshLogs, replaceInstance])

  const confirmStopInstances = useCallback((items: ServerInstance[]) => {
    if (!items.length) return
    if (!items.some(item => instanceStopAction(item.status))) {
      messageApi.info('所选服务器均已停止或正在停止')
      return
    }
    modal.confirm({
      ...stopConfirmationOptions(items),
      icon: <ExclamationCircleFilled />,
      cancelText: '取消',
      okButtonProps: { danger: true },
      onOk: () => submitStopRequests(items),
    })
  }, [messageApi, modal, submitStopRequests])

  const stopInstance = useCallback((item: ServerInstance) => confirmStopInstances([item]), [confirmStopInstances])

  const beginConfigOperation = useCallback((instanceId: string, kind: ConfigOperationKind) => {
    if (configOperationRef.current) return null
    const operation: ConfigOperation = {
      id: ++configOperationSequenceRef.current,
      instanceId,
      kind,
    }
    configOperationRef.current = operation
    setConfigOperation(operation)
    return operation
  }, [])

  const finishConfigOperation = useCallback((operation: ConfigOperation) => {
    if (configOperationRef.current?.id !== operation.id) return
    configOperationRef.current = null
    setConfigOperation((current) => current?.id === operation.id ? null : current)
  }, [])

  const refreshLogsAfterConfigOperation = useCallback(async () => {
    try {
      await refreshLogs()
    } catch (error) {
      messageApi.warning(`配置操作已完成，但刷新日志失败：${String(error)}`)
    }
  }, [messageApi, refreshLogs])

  const refreshSavedDraft = useCallback(async (id: string, revision: number, submittedMods: ModItem[]) => {
    const stored = await getInstanceConfig(id)
    if (selectedIdRef.current !== id) return
    savedConfigRef.current = stored
    savedModsRef.current = submittedMods
    if (configRevisionRef.current !== revision) return
    setConfig(enforceRequiredRconConfig({ ...defaultConfig, ...stored }))
    setDetails({})
    setDirty(false)
  }, [])

  const prepareConfig = useCallback(() => {
    const next = enforceRequiredRconConfig(config)
    const problem = draftValidationError(next, details)
    if (problem) {
      messageApi.warning(problem)
      return null
    }
    return { ...next, sessionName: next.sessionName.trim() }
  }, [config, details, messageApi])

  const saveConfig = useCallback(async () => {
    if (!selected || !draftReady) return
    if (configOperationRef.current || applyConfirmationOpenRef.current) {
      messageApi.warning('已有配置操作正在进行，请等待当前操作完成')
      return
    }
    const nextConfig = prepareConfig()
    if (!nextConfig) return
    const targetInstanceId = selected.id
    const submittedRevision = configRevisionRef.current
    const operation = beginConfigOperation(targetInstanceId, 'save')
    if (!operation) return
    try {
      const updated = await submitInstanceConfig('save_instance_config', targetInstanceId, nextConfig, mods, details, configEditorId)
      replaceInstance(updated)
      await refreshSavedDraft(targetInstanceId, submittedRevision, mods)
      await refreshLogsAfterConfigOperation()
      messageApi.success('实例配置已保存并写入文件')
    } catch (error) {
      messageApi.error(`保存实例配置失败：${String(error)}`)
    } finally {
      finishConfigOperation(operation)
    }
  }, [beginConfigOperation, details, draftReady, finishConfigOperation, messageApi, mods, prepareConfig, refreshLogsAfterConfigOperation, refreshSavedDraft, replaceInstance, selected])

  const applyConfig = useCallback(() => {
    if (!selected || !draftReady) return
    if (configOperationRef.current || applyConfirmationOpenRef.current) {
      messageApi.warning('已有配置操作正在进行，请等待当前操作完成')
      return
    }
    if (selectedLifecycleBusy) {
      messageApi.warning('实例正在执行生命周期任务，请等待当前操作完成')
      return
    }
    const nextConfig = prepareConfig()
    if (!nextConfig) return
    const targetInstance = selected
    const submittedRevision = configRevisionRef.current
    applyConfirmationOpenRef.current = true
    setApplyConfirmationOpen(true)
    modal.confirm({
      title: `保存并应用 ${targetInstance.name}？`,
      icon: <ReloadOutlined className="confirm-blue-icon" />,
      content: targetInstance.status === 'running' ? '当前实例会先保存世界并完全停止，再写入配置并重新启动。' : '将先确认旧服务端进程已停止，再写入配置并启动实例。',
      okText: targetInstance.status === 'running' ? '保存并重启' : '保存并启动',
      cancelText: '取消',
      afterClose: () => {
        applyConfirmationOpenRef.current = false
        setApplyConfirmationOpen(false)
      },
      onCancel: () => {
        applyConfirmationOpenRef.current = false
        setApplyConfirmationOpen(false)
      },
      onOk: async () => {
        applyConfirmationOpenRef.current = false
        setApplyConfirmationOpen(false)
        const operation = beginConfigOperation(targetInstance.id, 'apply')
        if (!operation) {
          messageApi.warning('已有配置操作正在进行，请等待当前操作完成')
          return
        }
        try {
          const updated = await submitInstanceConfig('apply_instance_config', targetInstance.id, nextConfig, mods, details, configEditorId)
          replaceInstance(updated)
          await refreshSavedDraft(targetInstance.id, submittedRevision, mods)
          await refreshLogsAfterConfigOperation()
          messageApi.success(targetInstance.status === 'running' ? '配置已保存，旧实例已停止并开始重新启动' : '配置已保存，实例已开始启动')
        } catch (error) {
          messageApi.error(`应用并重启失败：${String(error)}`)
        } finally {
          finishConfigOperation(operation)
        }
      },
    })
  }, [beginConfigOperation, details, draftReady, finishConfigOperation, messageApi, modal, mods, prepareConfig, refreshLogsAfterConfigOperation, refreshSavedDraft, replaceInstance, selected, selectedLifecycleBusy])

  const updateDetails = useCallback((changes: InstanceDetailsEdits) => {
    configRevisionRef.current += 1
    setDetails(current => ({ ...current, ...changes }))
    setDirty(true)
  }, [])

  const updateConfig = useCallback(<K extends keyof ServerConfig>(key: K, value: ServerConfig[K]) => {
    configRevisionRef.current += 1
    setConfig((current) => enforceRequiredRconConfig({ ...current, [key]: key === 'rconEnabled' ? true : value }))
    setDirty(true)
  }, [])

  const adoptConfig = useCallback((adopted: ServerConfig, adoptedMods: ModItem[]) => {
    configRevisionRef.current += 1
    setConfig(enforceRequiredRconConfig(adopted))
    setMods(adoptedMods)
    setDirty(true)
  }, [])

  const handleModsChange = useCallback((next: ModItem[]) => {
    configRevisionRef.current += 1
    setMods(next)
    setDirty(true)
  }, [])

  const handleCheckModUpdates = useCallback(async () => {
    const instanceId = selectedIdRef.current
    const loadSequence = configLoadSequence.current
    const isCurrentDraft = () => selectedIdRef.current === instanceId && configLoadSequence.current === loadSequence
    setCheckingMods(true)
    try {
      const checked = await checkModUpdates(mods)
      if (!isCurrentDraft()) return
      configRevisionRef.current += 1
      setMods(checked)
      setDirty(true)
      messageApi.success('MOD 列表已完成本地校验')
    } catch (error) {
      if (isCurrentDraft()) messageApi.error(`MOD 检查失败：${String(error)}`)
    } finally {
      setCheckingMods(false)
    }
  }, [messageApi, mods])

  const openAddInstanceWindow = useCallback(async () => {
    try {
      const nextIndex = instances.length + 1
      const ports = await suggestInstancePorts()
      const params = new URLSearchParams({
        window: 'add-instance',
        index: String(nextIndex),
        gamePort: String(ports.gamePort ?? ''),
        rconPort: String(ports.rconPort ?? ''),
        serverRoot: globalSettings.serverStoragePath,
      })

      if (!isTauriRuntime()) {
        setWebDialog({ type: 'add-instance', params })
        return
      }

      const existing = await WebviewWindow.getByLabel(ADD_INSTANCE_WINDOW_LABEL)
      if (existing) {
        await existing.setFocus()
        return
      }

      const webview = new WebviewWindow(ADD_INSTANCE_WINDOW_LABEL, {
        url: `/index.html?${params.toString()}`,
        title: '添加服务器实例',
        width: 760,
        height: 690,
        minWidth: 720,
        minHeight: 640,
        preventOverflow: true,
        center: true,
        resizable: true,
        parent: MAIN_WINDOW_LABEL,
        backgroundColor: childWindowBackgroundColor,
      })

      webview.once('tauri://error', (event) => {
        console.error('创建添加实例窗口失败', event)
        void WebviewWindow.getByLabel(ADD_INSTANCE_WINDOW_LABEL).then((window) => window?.setFocus())
      })
    } catch (error) {
      messageApi.error(`无法打开添加实例窗口：${String(error)}`)
    }
  }, [childWindowBackgroundColor, globalSettings.serverStoragePath, instances, messageApi])

  const openSettingsWindow = () => {
    if (!isTauriRuntime()) {
      setWebDialog({ type: 'settings' })
      return
    }

    const webview = new WebviewWindow('settings', {
      url: '/index.html?window=settings',
      title: '全局设置 (Global Settings)',
      width: 860,
      height: 660,
      minWidth: 720,
      minHeight: 560,
      center: true,
      resizable: true,
      parent: MAIN_WINDOW_LABEL,
      backgroundColor: childWindowBackgroundColor,
    })

    webview.once('tauri://error', (event) => {
      console.error('创建设置窗口失败', event)
      void WebviewWindow.getByLabel('settings').then((window) => window?.setFocus())
    })
  }

  const openRconWindow = useCallback(async (item: ServerInstance) => {
    if (!isTauriRuntime()) {
      setWebDialog({ type: 'rcon', instance: item })
      return
    }

    const label = `${RCON_WINDOW_LABEL_PREFIX}-${item.id}`
    try {
      const existing = await WebviewWindow.getByLabel(label)
      if (existing) {
        await existing.setFocus()
        return
      }

      const params = new URLSearchParams({
        window: 'rcon',
        instanceId: item.id,
        name: item.name,
        rconPort: String(item.rconPort),
      })

      const webview = new WebviewWindow(label, {
        url: `/index.html?${params.toString()}`,
        title: `${item.name} RCON管理`,
        width: 1080,
        height: 720,
        minWidth: 900,
        minHeight: 620,
        center: true,
        resizable: true,
        parent: MAIN_WINDOW_LABEL,
        backgroundColor: childWindowBackgroundColor,
      })

      webview.once('tauri://error', (event) => {
        console.error('创建 RCON 管理窗口失败', event)
        void WebviewWindow.getByLabel(label).then((window) => window?.setFocus())
      })
    } catch (error) {
      messageApi.error(`无法打开 RCON 管理窗口：${String(error)}`)
    }
  }, [childWindowBackgroundColor, messageApi])

  const runForSelected = useCallback(async (action: (item: ServerInstance) => Promise<void> | void) => {
    for (const item of selectedItems) await action(item)
  }, [selectedItems])

  const createSelectedBackup = async () => {
    if (!selected) return
    try {
      const backup = await createBackup(selected.id)
      await refreshLogs()
      messageApi.success(`备份已创建：${backup.path}`)
    } catch (error) {
      messageApi.error(`创建备份失败：${String(error)}`)
    }
  }

  const exportSelected = async () => {
    try {
      const result = await exportInstanceConfig(selectedRows.map(String))
      messageApi.success(
        isTauriRuntime()
          ? `已导出 ${result.exportedInstances} 个实例：${result.path}`
          : `已下载 ${result.exportedInstances} 个实例配置：${result.path}`,
      )
    } catch (error) {
      messageApi.error(`导出实例失败：${String(error)}`)
    }
  }

  const exportAll = async () => {
    try {
      const result = await exportCluster()
      messageApi.success(
        isTauriRuntime()
          ? `已导出整个集群：${result.path}`
          : `已下载整个集群配置：${result.path}`,
      )
    } catch (error) {
      messageApi.error(`导出集群失败：${String(error)}`)
    }
  }

  const importConfig = async () => {
    try {
      if (!isTauriRuntime()) {
        webImportInputRef.current?.click()
        return
      }
      const selectedPath = await open({
        title: '选择 ASA 实例导出文件',
        multiple: false,
        filters: [{ name: 'ASA 导出文件', extensions: ['json'] }],
      })
      if (!selectedPath) return
      const result = await importInstanceConfig(selectedPath)
      await loadInstances()
      messageApi.success(`已导入 ${result.importedInstances} 个实例，跳过 ${result.skippedInstances} 个重复实例`)
    } catch (error) {
      messageApi.error(`导入实例失败：${String(error)}`)
    }
  }

  const importWebConfigFile = async (file: File) => {
    try {
      const result = await importInstanceConfigFile(file)
      await loadInstances()
      messageApi.success(`已上传并导入 ${result.importedInstances} 个实例，跳过 ${result.skippedInstances} 个重复实例`)
    } catch (error) {
      const text = String(error)
      if (text.includes('已取消高风险 Web 管理操作')) {
        messageApi.info('已取消导入')
      } else {
        messageApi.error(`导入实例失败：${text}`)
      }
    }
  }

  const openManagedInstanceDirectory = useCallback((item: ServerInstance) => {
    if (!isTauriRuntime()) {
      setWebFileManagerInstance(item)
      return
    }
    void openInstanceDirectory(item.id)
      .catch((error) => messageApi.error(`打开目录失败：${String(error)}`))
  }, [messageApi])

  const refreshSelectedStatus = useCallback(async () => {
    try {
      if (selected) replaceInstance(await refreshInstanceStatus(selected.id))
      await loadInstances()
      await refreshLogs()
      messageApi.success('实例状态已刷新')
    } catch (error) {
      messageApi.error(`刷新状态失败：${String(error)}`)
    }
  }, [loadInstances, messageApi, refreshLogs, replaceInstance, selected])

  const askOpenDeletedInstanceDirectory = useCallback((item: ServerInstance) => {
    if (!isTauriRuntime()) {
      modal.info({
        title: '实例文件仍保留在服务端主机',
        icon: <FolderOpenOutlined className="confirm-blue-icon" />,
        content: (
          <Space direction="vertical" size={8}>
            <Text>实例记录已删除。由于该目录不再绑定实例，Web 文件管理器不会继续开放操作。</Text>
            <Text code copyable={{ text: item.installPath }}>{item.installPath}</Text>
          </Space>
        ),
        okText: '知道了',
      })
      return
    }

    modal.confirm({
      title: '是否打开保留的实例文件夹？',
      icon: <FolderOpenOutlined className="confirm-blue-icon" />,
      content: (
        <Space direction="vertical" size={8}>
          <Text>实例记录已删除，服务器文件仍保留在原目录。</Text>
          <Text code copyable={{ text: item.installPath }}>{item.installPath}</Text>
        </Space>
      ),
      okText: '打开文件夹',
      cancelText: '稍后手动处理',
      onOk: async () => {
        try {
          await openDirectoryPath(item.installPath)
        } catch (error) {
          messageApi.error(`打开文件夹失败：${String(error)}`)
        }
      },
    })
  }, [messageApi, modal])

  const deleteInstanceRecord = useCallback((item: ServerInstance) => {
    if (!isInstanceInactive(item.status)) {
      messageApi.warning(`${item.name} 当前不是已停止状态，请先停止实例后再删除`)
      return
    }

    modal.confirm({
      title: `删除 ${item.name} 的实例记录？`,
      icon: <ExclamationCircleFilled />,
      content: (
        <Space direction="vertical" size={8}>
          <Text>此操作只会从管理器列表中删除实例记录，不会删除实例目录、存档、配置或备份。</Text>
          <Text>如果需要彻底删除服务器文件，请在删除实例记录后手动删除以下文件夹：</Text>
          <Text code copyable={{ text: item.installPath }}>{item.installPath}</Text>
        </Space>
      ),
      okText: '删除记录',
      cancelText: '取消',
      okButtonProps: { danger: true },
      onOk: async () => {
        try {
          const removed = await deleteInstanceCommand(item.id)
          await loadInstances()
          setSelectedRows((current) => current.filter((id) => id !== removed.id))
          setJobProgress((current) => {
            const next = { ...current }
            delete next[removed.id]
            return next
          })
          if (selectedId === removed.id) {
            setConfig(defaultConfig)
            setMods([])
            setDirty(false)
          }
          await refreshLogs()
          messageApi.success(`${removed.name} 已从管理器删除，服务器文件未删除`)
          askOpenDeletedInstanceDirectory(removed)
        } catch (error) {
          messageApi.error(`删除实例失败：${String(error)}`)
        }
      },
    })
  }, [askOpenDeletedInstanceDirectory, loadInstances, messageApi, modal, refreshLogs, selectedId])

  const batchMenu = useMemo<MenuProps>(() => ({
    items: [
      { key: 'install', label: '安装/更新所选', icon: <CloudDownloadOutlined /> },
      { key: 'backup', label: '备份所选', icon: <DatabaseOutlined /> },
      { key: 'refresh', label: '刷新所选状态', icon: <ReloadOutlined /> },
    ],
    onClick: ({ key }) => {
      if (key === 'install') {
        void enqueueInstanceUpdates(selectedItems.map(item => item.id)).then(errors => {
          const accepted = selectedItems.length - errors.length
          if (accepted) messageApi.success(`已提交 ${accepted} 个安装/更新任务`)
          for (const { instanceId, error } of errors) {
            const name = selectedItems.find(item => item.id === instanceId)?.name ?? instanceId
            messageApi.warning(`${name}：${error}`)
          }
        }).catch(error => messageApi.error(`提交安装/更新失败：${String(error)}`))
      }
      if (key === 'backup') void runForSelected(async (item) => {
        await createBackup(item.id)
        await refreshLogs()
      }).then(() => messageApi.success('所选实例备份完成')).catch((error) => messageApi.error(`批量备份失败：${String(error)}`))
      if (key === 'refresh') void refreshSelectedStatus()
    },
  }), [selectedItems, messageApi, refreshLogs, refreshSelectedStatus, runForSelected])

  const selectInstanceInTable = useCallback((id: string) => {
    selectedIdRef.current = id
    setSelectedId(id)
  }, [])

  const createInstanceBackupFromTable = useCallback((item: ServerInstance) => {
    void createBackup(item.id)
      .then((backup) => messageApi.success(`备份已创建：${backup.path}`))
      .catch((error) => messageApi.error(`创建备份失败：${String(error)}`))
  }, [messageApi])

  const closeWebDialog = useCallback(() => setWebDialog(null), [])
  const closeFileManager = useCallback(() => setWebFileManagerInstance(null), [])

  return (
    <div className="app-shell">
      {contextHolder}{modalContext}
      <header className="topbar" data-tauri-drag-region="deep">
        <Logo />
        <div className="topbar__actions" data-tauri-drag-region="false">
          <Button icon={<PlayCircleFilled />} disabled={selectedRows.length === 0} onClick={() => void runForSelected((item) => startInstance(item))}>启动所选</Button>
          <Button danger icon={<StopFilled />} disabled={selectedRows.length === 0} onClick={() => confirmStopInstances(selectedItems)}>停止所选</Button>
          <Button icon={<SaveOutlined />} loading={savingConfig} disabled={!draftReady || configOperationBusy || applyConfirmationOpen} onClick={() => void saveConfig()}>保存配置</Button>
          <Button className="apply-button" icon={<ReloadOutlined />} loading={applyingConfig} disabled={!draftReady || configOperationBusy || applyConfirmationOpen || selectedLifecycleBusy} onClick={applyConfig}>应用并重启</Button>
          <Button icon={<SettingOutlined />} aria-label="全局设置" onClick={openSettingsWindow} />
        </div>
      </header>

      <main className="workspace">
        <SteamCmdSetup
          settings={globalSettings}
          settingsReady={settingsReady}
          onSettingsChange={onSettingsChange}
        />
        <section className="stats-grid">
          <StatCard icon={<CloudServerOutlined />} label="总服务器数" value={instances.length} suffix="个实例" />
          <StatCard icon={<CheckCircleOutlined />} label="运行中" value={`${running} / ${instances.length}`} suffix="个实例" tone="green" />
          <StatCard icon={<DatabaseOutlined />} label="地图数量" value={new Set(instances.map((item) => item.map)).size} suffix="张地图" />
          <StatCard icon={<TeamOutlined />} label="总玩家数" value={`${totalPlayers} / ${playerCapacity}`} suffix="" />
        </section>

        <Splitter className="workspace-splitter">
          <Splitter.Panel className="left-column" defaultSize="75%" min="40%">
            <InstanceTable
              instances={instances}
              steamCmdPath={globalSettings.steamCmdPath}
              language={globalSettings.language}
              selectedId={selectedId}
              selectedRows={selectedRows}
              jobProgress={jobProgress}
              batchMenu={batchMenu}
              onAddInstance={openAddInstanceWindow}
              onRefreshStatus={refreshSelectedStatus}
              onSelectedRowsChange={setSelectedRows}
              onSelectInstance={selectInstanceInTable}
              onStartInstance={startInstance}
              onStopInstance={stopInstance}
              onInstallInstance={installInstance}
              onDeployApi={deployApi}
              onCreateBackup={createInstanceBackupFromTable}
              onOpenDirectory={openManagedInstanceDirectory}
              onOpenRcon={openRconWindow}
              onDeleteInstance={deleteInstanceRecord}
            />

            <ClusterLogCard ref={clusterLogRef} instances={instances} onProgressLogs={updateJobProgressFromLogs} />
          </Splitter.Panel>

          <Splitter.Panel className="config-column" min="20%">
            {selected && configLoad.id === selected.id && configLoad.error ? (
              <section className="surface config-panel">
                <Empty description={`加载实例配置失败：${configLoad.error}`}>
                  <Button onClick={() => void loadInstanceDetails(selected.id)}>重新加载</Button>
                </Empty>
              </section>
            ) : selected && !draftReady ? <PanelLoading /> : selected ? (
              <Suspense fallback={<PanelLoading />}>
                <ConfigPanel
                  key={selected.id}
                  navigation={configNavigation.current}
                  instance={selected}
                  details={details}
                  onDetailsChange={updateDetails}
                  config={config}
                  mods={mods}
                  dirty={dirty}
                  baseline={savedConfigRef.current}
                  savedMods={savedModsRef.current}
                  onAdopt={adoptConfig}
                  language={globalSettings.language}
                  curseforgeApiKeyConfigured={globalSettings.curseforgeApiKeyConfigured}
                  onConfigChange={updateConfig}
                  onModsChange={handleModsChange}
                  onSave={saveConfig}
                  onApply={applyConfig}
                  onCheckModUpdates={handleCheckModUpdates}
                  checkingMods={checkingMods}
                  configOperation={configOperation?.instanceId === selected.id ? configOperation.kind : null}
                  actionsDisabled={configOperationBusy || applyConfirmationOpen || selectedLifecycleBusy}
                />
              </Suspense>
            ) : (
              <section className="surface config-panel">
                <Empty image={Empty.PRESENTED_IMAGE_SIMPLE} description="创建或导入服务器实例后即可编辑真实配置" />
              </section>
            )}
          </Splitter.Panel>
        </Splitter>

        <QuickActions
          instancesCount={instances.length}
          selected={selected}
          selectedRowsCount={selectedRows.length}
          onImportConfig={() => void importConfig()}
          onImportProfiles={() => setProfileImportOpen(true)}
          onExportSelected={() => void exportSelected()}
          onExportAll={() => void exportAll()}
          onCreateSelectedBackup={() => void createSelectedBackup()}
          onOpenSelectedDirectory={() => selected && openManagedInstanceDirectory(selected)}
          onDeleteSelected={() => selected && deleteInstanceRecord(selected)}
        />
      </main>

      <input
        ref={webImportInputRef}
        accept=".json,application/json"
        className="web-import-file-input"
        onChange={(event) => {
          const file = event.currentTarget.files?.[0]
          event.currentTarget.value = ''
          if (file) void importWebConfigFile(file)
        }}
        type="file"
      />

      <AppChildDialog dialog={webDialog} onClose={closeWebDialog} />
      {profileImportOpen && <Suspense fallback={null}>
        <ProfileImportDialog onClose={() => setProfileImportOpen(false)} onImported={loadInstances} />
      </Suspense>}
      {webFileManagerInstance && (
        <WebInstanceFileManagerDialog instance={webFileManagerInstance} onClose={closeFileManager} />
      )}

      <footer className="app-footer">
        <Text type="secondary">{appVersionLabel}</Text>
        <div><span>▣ 上次保存：{dirty ? '存在未保存修改' : '已同步'}</span><span>▧ 配置目录：{selected ? `${selected.installPath}\\ShooterGame\\Saved\\Config\\WindowsServer` : globalSettings.serverStoragePath}</span></div>
      </footer>
    </div>
  )
}
