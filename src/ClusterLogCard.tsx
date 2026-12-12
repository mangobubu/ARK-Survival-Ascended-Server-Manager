import { memo, useCallback, useEffect, useImperativeHandle, useMemo, useRef, useState, type Ref } from 'react'
import { LineChartOutlined } from '@ant-design/icons'
import { Button, Checkbox, Space, Tabs, message } from 'antd'
import { clearLogs, clearScopedLogs, queryLogs } from './backendApi'
import { LOG_LINE_EVENT, LOGS_CLEARED_EVENT, LOGS_RESET_EVENT, subscribeBackendEvent } from './syncEvents'
import type { LogClearScope, LogLine, ServerInstance } from './types'
import {
  APPLICATION_LOG_TAB_KEY,
  InstanceLogPanes,
  LogConsole,
  LogTabLabel,
  SERVER_CONSOLE_LOG_KIND,
  SERVER_FILE_LOG_KIND,
  type ServerLogKind,
  getServerLogKind,
  matchesLogClearScope,
} from './appLogPanels'

const LOG_LIMIT = 500

function appendLines(current: LogLine[], incoming: LogLine[]) {
  if (!incoming.length) return current
  const ids = new Set(current.map(line => line.id))
  const added = incoming.filter(line => {
    if (ids.has(line.id)) return false
    ids.add(line.id)
    return true
  })
  if (!added.length) return current
  return [...current, ...added].sort((a, b) => a.id - b.id).slice(-LOG_LIMIT)
}

// 定时器被后台节流、历史查询长时间未结束时也限制暂存量。按 ID 保留最新行，
// 允许乱序和重复投递，避免简单截取末尾时把较新的日志挤掉。
function bufferLine(buffer: LogLine[], line: LogLine) {
  buffer.push(line)
  if (buffer.length >= LOG_LIMIT * 2) {
    const latest = appendLines([], buffer)
    buffer.splice(0, buffer.length, ...latest)
  }
}

export interface ClusterLogHandle {
  refresh: () => Promise<void>
}

interface Props {
  ref: Ref<ClusterLogHandle>
  instances: Pick<ServerInstance, 'id' | 'name'>[]
  onProgressLogs: (lines: LogLine[]) => void
}

export const ClusterLogCard = memo(function ClusterLogCard({ ref, instances, onProgressLogs }: Props) {
  const [logs, setLogs] = useState<LogLine[]>([])
  const [autoScrollLogs, setAutoScrollLogs] = useState(true)
  const [activeLogTab, setActiveLogTab] = useState(APPLICATION_LOG_TAB_KEY)
  const [messageApi, contextHolder] = message.useMessage()
  const queued = useRef<LogLine[]>([])
  // 只用后端确认过的快照作游标，实时事件可能乱序或缺失。
  const confirmed = useRef<LogLine[]>([])
  const receivedDuringRead = useRef<LogLine[] | null>(null)

  const removeLogs = useCallback((scope?: LogClearScope) => {
    // 在清除前发出的历史请求不能把已删除的日志放回界面。
    receivedDuringRead.current = null
    confirmed.current = []
    const keep = (line: LogLine) => !!scope && !matchesLogClearScope(line, scope)
    queued.current = queued.current.filter(keep)
    setLogs(current => current.filter(keep))
  }, [])

  const refresh = useCallback(async () => {
    const received: LogLine[] = []
    receivedDuringRead.current = received
    try {
      const result = await queryLogs(LOG_LIMIT, confirmed.current)
      if (receivedDuringRead.current !== received) return
      const history = Array.isArray(result) ? result : appendLines(confirmed.current, result.append)
      confirmed.current = history
      const next = appendLines(history, received)
      // 后端日志是追加记录，ID 唯一；相同快照可以复用现有行。
      setLogs(current => current.length === next.length && current.every((line, i) => line.id === next[i].id)
        ? current : next)
      onProgressLogs(Array.isArray(result) ? history : result.append)
    } finally {
      if (receivedDuringRead.current === received) receivedDuringRead.current = null
    }
  }, [onProgressLogs])
  useImperativeHandle(ref, () => ({ refresh }), [refresh])

  useEffect(() => {
    let timer: number | undefined
    const flush = () => {
      timer = undefined
      const batch = queued.current
      queued.current = []
      setLogs(current => appendLines(current, batch))
      onProgressLogs(batch)
    }
    const unsubscribeLine = subscribeBackendEvent(LOG_LINE_EVENT, line => {
      bufferLine(queued.current, line)
      if (receivedDuringRead.current) bufferLine(receivedDuringRead.current, line)
      if (timer === undefined) timer = window.setTimeout(flush, 40)
    })
    const unsubscribeClear = subscribeBackendEvent(LOGS_CLEARED_EVENT, removeLogs)
    const unsubscribeReset = subscribeBackendEvent(LOGS_RESET_EVENT, () => removeLogs())
    return () => {
      unsubscribeLine()
      unsubscribeClear()
      unsubscribeReset()
      window.clearTimeout(timer)
      queued.current = []
      receivedDuringRead.current = null
    }
  }, [onProgressLogs, removeLogs])

  const applicationLogs = useMemo(() => logs.filter((line) => line.source !== 'server'), [logs])
  const serverLogsByInstanceName = useMemo(() => {
    const grouped = new Map<string, { console: LogLine[]; file: LogLine[] }>()
    logs.forEach((line) => {
      if (line.source !== 'server') return
      const streams = grouped.get(line.instance) ?? { console: [], file: [] }
      streams[getServerLogKind(line)].push(line)
      grouped.set(line.instance, streams)
    })
    return grouped
  }, [logs])
  const handleClearApplicationLogs = useCallback(async () => {
    const scope: LogClearScope = { source: 'application' }
    try {
      await clearScopedLogs(scope)
      removeLogs(scope)
      messageApi.success('已清除应用日志')
    } catch (error) {
      messageApi.error(`清除应用日志失败：${String(error)}`)
    }
  }, [messageApi, removeLogs])
  const handleClearServerLogs = useCallback(async (instanceName: string, serverLogKind: ServerLogKind) => {
    const kindText = serverLogKind === SERVER_FILE_LOG_KIND ? '游戏日志文件' : '服务端窗口日志'
    const scope: LogClearScope = { source: 'server', instance: instanceName, serverLogKind }
    try {
      await clearScopedLogs(scope)
      removeLogs(scope)
      messageApi.success(`已清除 ${instanceName} 的${kindText}`)
    } catch (error) {
      messageApi.error(`清除${kindText}失败：${String(error)}`)
    }
  }, [messageApi, removeLogs])
  const handleClearAllLogs = useCallback(async () => {
    try {
      await clearLogs()
      removeLogs()
      messageApi.success('已清除所有日志')
    } catch (error) {
      messageApi.error(`清除所有日志失败：${String(error)}`)
    }
  }, [messageApi, removeLogs])
  const logTabItems = useMemo(() => [
    {
      key: APPLICATION_LOG_TAB_KEY,
      label: <LogTabLabel title="应用日志" count={applicationLogs.length} />,
      children: (
        <LogConsole
          lines={applicationLogs}
          showInstance
          emptyText="暂无应用日志"
          autoScroll={autoScrollLogs && activeLogTab === APPLICATION_LOG_TAB_KEY}
          clearTitle="清除应用日志"
          onClear={handleClearApplicationLogs}
        />
      ),
    },
    ...instances.map((item) => {
      const instanceLogs = serverLogsByInstanceName.get(item.name) ?? { console: [], file: [] }
      const totalLogs = instanceLogs.console.length + instanceLogs.file.length
      return {
        key: item.id,
        label: <LogTabLabel title={item.name} count={totalLogs} />,
        children: (
          <InstanceLogPanes
            consoleLines={instanceLogs.console}
            fileLines={instanceLogs.file}
            autoScroll={autoScrollLogs && activeLogTab === item.id}
            onClearConsole={() => handleClearServerLogs(item.name, SERVER_CONSOLE_LOG_KIND)}
            onClearFile={() => handleClearServerLogs(item.name, SERVER_FILE_LOG_KIND)}
          />
        ),
      }
    }),
  ], [activeLogTab, autoScrollLogs, applicationLogs, handleClearApplicationLogs, handleClearServerLogs, instances, serverLogsByInstanceName])

  useEffect(() => {
    if (activeLogTab !== APPLICATION_LOG_TAB_KEY && !instances.some((item) => item.id === activeLogTab)) {
      setActiveLogTab(APPLICATION_LOG_TAB_KEY)
    }
  }, [activeLogTab, instances])

  return (
    <section className="surface cluster-log-card">
      {contextHolder}
      <div className="surface__title">
        <span><LineChartOutlined /> 集群日志 / 实例状态</span>
        <Space>
          <Checkbox checked={autoScrollLogs} onChange={(event) => setAutoScrollLogs(event.target.checked)}>自动滚动</Checkbox>
          <Button size="small" onClick={handleClearAllLogs}>清除所有日志</Button>
        </Space>
      </div>
      <Tabs
        className="log-tabs"
        destroyOnHidden={autoScrollLogs}
        activeKey={activeLogTab}
        onChange={setActiveLogTab}
        items={logTabItems}
        size="small"
      />
    </section>
  )
}, (a, b) => a.ref === b.ref && a.onProgressLogs === b.onProgressLogs
  && a.instances.length === b.instances.length
  && a.instances.every((item, i) => item.id === b.instances[i].id && item.name === b.instances[i].name))
