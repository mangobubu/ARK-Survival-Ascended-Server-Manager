import { memo, useCallback, useEffect, useMemo, useReducer, useRef, useState } from 'react'
import {
  ClearOutlined,
  CodeOutlined,
  SendOutlined,
  ThunderboltOutlined,
} from '@ant-design/icons'
import { Button, Empty, Flex, Input, message, Space, Tag, Typography } from 'antd'
import { clearRconHistory, executeRconCommand, queryRconHistory } from './backendApi'
import LogCopyButton from './LogCopyButton'
import { RCON_COMMANDS, normalizeRconInput, type RconCommandDoc } from './rconCommands'
import type { RconCursor, RconEntry, RconHistoryPage, ServerStatus } from './types'

const { Text } = Typography

interface RconWindowProps {
  instanceId?: string
  name?: string
  rconPort?: number
}

const categoryOrder: RconCommandDoc['category'][] = ['状态查询', '服务器公告', '运维控制', '玩家管理']

const logTime = new Intl.DateTimeFormat('zh-CN', { dateStyle: 'short', timeStyle: 'medium', hour12: false })

function statusText(status?: ServerStatus) {
  const labels: Record<ServerStatus, string> = {
    running: '运行中',
    stopped: '已停止',
    stopping: '停止中',
    starting: '启动中',
    updating: '更新中',
    queued: '排队中',
    backingUp: '备份中',
    error: '异常',
  }
  return status ? labels[status] : '读取中'
}

function statusColor(status?: ServerStatus) {
  if (status === 'queued') return 'gold'
  if (status === 'running') return 'success'
  if (status === 'error') return 'error'
  if (!status || status === 'starting' || status === 'stopping' || status === 'updating' || status === 'backingUp') return 'processing'
  return 'default'
}

function logKindLabel(kind: RconEntry['kind']) {
  if (kind === 'success') return '成功'
  if (kind === 'command') return '命令'
  if (kind === 'response') return '响应'
  if (kind === 'error') return '错误'
  if (kind === 'game') return '游戏'
  return '系统'
}

function commandToneColor(tone?: RconCommandDoc['tone']) {
  if (tone === 'danger') return 'red'
  if (tone === 'warning') return 'gold'
  return 'blue'
}

async function copyHistory(instanceId: string, end: RconCursor) {
  const lines: string[] = []
  let cursor: RconCursor | undefined
  do {
    const batch = await queryRconHistory(instanceId, cursor)
    if (batch.cursor.generation !== end.generation || (cursor && batch.reset)) {
      throw new Error('历史已清空，请重新复制')
    }
    for (const line of batch.entries) {
      lines.push(`[${logTime.format(line.timestamp)}] ${logKindLabel(line.kind)} ${line.message}`)
    }
    cursor = batch.cursor
    if (!batch.hasMore) break
  } while (cursor.offset < end.offset)
  return lines.join('\n')
}

const RconLogPanel = memo(function RconLogPanel({ instanceId, latest, error }: {
  instanceId: string
  latest: RconHistoryPage | null
  error: string
}) {
  const logRef = useRef<HTMLDivElement>(null)
  const [older, setOlder] = useState<RconHistoryPage | null>(null)
  const [paging, setPaging] = useState(false)
  const [pageError, setPageError] = useState('')
  const page = older ?? latest
  const logs = page?.entries ?? []
  async function browse(cursor: RconCursor, direction: 'before' | 'after') {
    setPaging(true)
    setPageError('')
    try {
      const result = await queryRconHistory(instanceId, cursor, direction)
      setOlder(result.reset || !result.entries.length || (direction === 'after' && !result.hasMore) ? null : result)
    } catch (reason) {
      setPageError(`历史翻页失败：${String(reason)}`)
    } finally {
      setPaging(false)
    }
  }
  useEffect(() => {
    const panel = logRef.current
    if (panel) panel.scrollTop = older ? 0 : panel.scrollHeight
  }, [older, page?.entries])

  return (
    <section className="rcon-panel rcon-log-panel">
      <div className="rcon-panel__title">
        <span><ThunderboltOutlined /> RCON日志</span>
        <small>{older ? '历史' : '最近'} {logs.length} 条</small>
      </div>
      <LogCopyButton
        logName="RCON 日志"
        disabled={logs.length === 0}
        getText={() => latest ? copyHistory(instanceId, latest.cursor) : ''}
      />
      {(error || pageError) && <Text type="danger" role="alert">{error || pageError}</Text>}
      <div className="rcon-log themed-scrollbar" ref={logRef}>
        {logs.length === 0 ? (
          <Empty image={Empty.PRESENTED_IMAGE_SIMPLE} description={!latest && !error ? '正在读取 RCON 历史…' : '暂无 RCON 日志'} />
        ) : logs.map((line, index) => (
          <div className={`rcon-log-line rcon-log-line--${line.kind}`} key={index}>
            <span>[{logTime.format(line.timestamp)}]</span>
            <b>{logKindLabel(line.kind)}</b>
            <pre>{line.message}</pre>
          </div>
        ))}
      </div>
      {(page?.before || older) && (
        <Space className="rcon-log-pages">
          <Button size="small" disabled={paging || !page?.before} onClick={() => page?.before && void browse(page.before, 'before')}>更早记录</Button>
          <Button size="small" disabled={paging || !older} onClick={() => older && void browse(older.cursor, 'after')}>更新记录</Button>
          <Button size="small" disabled={paging || !older} onClick={() => { setPageError(''); setOlder(null) }}>回到最新</Button>
        </Space>
      )}
    </section>
  )
})

const RconCommandCatalog = memo(function RconCommandCatalog({ insertCommand }: { insertCommand: (item: RconCommandDoc) => void }) {
  const groupedCommands = useMemo(() => categoryOrder.map((category) => ({
    category,
    items: RCON_COMMANDS.filter((item) => item.category === category),
  })), [])

  return (
    <aside className="rcon-panel rcon-docs">
      <div className="rcon-panel__title">
        <span>ASA RCON命令说明</span>
        <small>常用</small>
      </div>
      <div className="rcon-docs__content themed-scrollbar">
        <div className="rcon-docs__note">
          <b>输入技巧：</b>在左侧输入框键入 <code>/</code> 会列出命令；点击右侧命令卡片也会自动填入输入框。
        </div>
        {groupedCommands.map((group) => (
          <section className="rcon-doc-group" key={group.category}>
            <h4>{group.category}</h4>
            <div className="rcon-doc-list">
              {group.items.map((item) => (
                <button type="button" className="rcon-doc-item" key={item.command} onClick={() => insertCommand(item)}>
                  <div>
                    <strong>{item.signature}</strong>
                    <Tag color={commandToneColor(item.tone)}>{item.category}</Tag>
                  </div>
                  <p>{item.description}</p>
                  <code>{item.example}</code>
                </button>
              ))}
            </div>
          </section>
        ))}
      </div>
    </aside>
  )
})

export default function RconWindow({ instanceId: propInstanceId, name: propName, rconPort: propRconPort }: RconWindowProps = {}) {
  const params = useMemo(() => new URLSearchParams(window.location.search), [])
  const instanceId = propInstanceId ?? params.get('instanceId') ?? ''
  const initialName = propName ?? params.get('name') ?? ''
  const initialRconPort = propRconPort ?? (Number(params.get('rconPort') ?? 0) || null)

  const [commandText, setCommandText] = useState('')
  const [commandFocused, setCommandFocused] = useState(false)
  const [sending, setSending] = useState(false)
  const [activeSuggestionIndex, setActiveSuggestionIndex] = useState(0)
  const [history, setHistory] = useState<RconHistoryPage | null>(null)
  const [historyError, setHistoryError] = useState('')
  const [clearing, setClearing] = useState(false)
  const [revision, refresh] = useReducer((value: number) => value + 1, 0)
  const cursor = useRef<RconCursor>(undefined)
  const [messageApi, contextHolder] = message.useMessage()

  useEffect(() => {
    cursor.current = undefined
    setHistory(null)
    setHistoryError(instanceId ? '' : '缺少实例 ID，无法读取 RCON 历史。')
  }, [instanceId])

  useEffect(() => {
    let alive = true
    if (!instanceId) return undefined
    let timer: number
    async function read() {
      try {
        const result = await queryRconHistory(instanceId, cursor.current, 'latest')
        if (!alive) return
        cursor.current = result.cursor
        setHistory(previous => {
          if (!previous || result.reset) return result
          if (result.entries.length) {
            const keep = result.keepPrevious ?? 0
            const retained = keep ? previous.entries.slice(-keep) : []
            return { ...result, entries: retained.concat(result.entries) }
          }
          if (previous.connected === result.connected && previous.status === result.status
            && previous.name === result.name && previous.rconPort === result.rconPort) return previous
          return { ...result, entries: previous.entries, before: previous.before }
        })
        setHistoryError('')
      } catch (error) {
        if (alive) setHistoryError(`读取 RCON 历史失败：${String(error)}`)
      }
      if (alive) timer = window.setTimeout(read, 2000)
    }
    void read()
    return () => {
      alive = false
      window.clearTimeout(timer)
    }
  }, [instanceId, revision])

  const suggestionQuery = commandText.startsWith('/') ? commandText.slice(1).trimStart().toLowerCase() : ''
  const inputDisabled = !history?.connected || history.status !== 'running' || Boolean(historyError)
  const showSuggestions = !inputDisabled && commandFocused && commandText.startsWith('/')
  const suggestions = useMemo(() => {
    if (!commandText.startsWith('/')) return []
    const matched = suggestionQuery
      ? RCON_COMMANDS.filter((item) => {
        const haystack = `${item.command} ${item.signature} ${item.description} ${item.category}`.toLowerCase()
        return haystack.includes(suggestionQuery)
      })
      : RCON_COMMANDS
    return matched.slice(0, 8)
  }, [commandText, suggestionQuery])

  useEffect(() => {
    setActiveSuggestionIndex(0)
  }, [suggestionQuery])

  const insertCommand = useCallback((item: RconCommandDoc) => {
    if (inputDisabled) {
      messageApi.warning('RCON 未连接，命令输入已禁用')
      return
    }
    setCommandText(`/${item.insertText}`)
    setCommandFocused(true)
    window.setTimeout(() => document.querySelector<HTMLTextAreaElement>('.rcon-command-input')?.focus(), 0)
  }, [inputDisabled, messageApi])

  const sendCommand = useCallback(async () => {
    if (sending) return
    const command = normalizeRconInput(commandText)
    if (!instanceId) {
      messageApi.error('缺少实例 ID，无法发送 RCON 命令')
      return
    }
    if (inputDisabled) {
      messageApi.warning('RCON 未连接，命令输入已禁用')
      return
    }
    if (!command) {
      messageApi.warning('请输入 RCON 命令')
      return
    }

    setSending(true)
    try {
      await executeRconCommand(instanceId, command)
      setCommandText('')
    } catch (error) {
      const errorText = String(error)
      messageApi.error(`RCON 执行失败：${errorText}`)
    } finally {
      setSending(false)
      refresh()
    }
  }, [commandText, inputDisabled, instanceId, messageApi, sending])

  const clearHistory = async () => {
    setClearing(true)
    try {
      await clearRconHistory(instanceId)
      refresh()
    } catch (error) {
      messageApi.error(String(error))
    } finally {
      setClearing(false)
    }
  }

  const handleCommandKeyDown = (event: React.KeyboardEvent<HTMLTextAreaElement>) => {
    if (showSuggestions && suggestions.length > 0) {
      if (event.key === 'ArrowDown') {
        event.preventDefault()
        setActiveSuggestionIndex((current) => (current + 1) % suggestions.length)
        return
      }
      if (event.key === 'ArrowUp') {
        event.preventDefault()
        setActiveSuggestionIndex((current) => (current - 1 + suggestions.length) % suggestions.length)
        return
      }
      const exactSuggestion = suggestions.some((item) => item.command.toLowerCase() === normalizeRconInput(commandText).toLowerCase())
      if (event.key === 'Tab' || (event.key === 'Enter' && !event.shiftKey && !exactSuggestion)) {
        event.preventDefault()
        insertCommand(suggestions[activeSuggestionIndex] ?? suggestions[0])
        return
      }
    }

    if (event.key === 'Enter' && !event.shiftKey) {
      event.preventDefault()
      void sendCommand()
    }
  }

  const titleName = history?.name || initialName || '实例'
  const rconPort = history?.rconPort ?? initialRconPort ?? '-'
  useEffect(() => { document.title = `${titleName} RCON管理` }, [titleName])
  const connectionTag = history?.connected && !historyError
    ? { color: 'success', text: 'RCON已连接' }
    : history?.status === 'running' || history?.status === 'starting'
      ? { color: 'processing', text: '等待 RCON 连接' }
      : { color: 'default', text: 'RCON 未连接' }
  const commandPlaceholder = inputDisabled
    ? history?.status === 'stopped' ? '实例已停止，可查看和复制历史记录' : '等待实例和 RCON 连接就绪'
    : '输入 / 查看常用命令，例如 /ListPlayers；也可直接输入 SaveWorld'
  const canSend = Boolean(instanceId && normalizeRconInput(commandText) && !sending && !inputDisabled)

  return (
    <Flex vertical className="rcon-window">
      {contextHolder}
      <header className="rcon-header" data-tauri-drag-region="deep">
        <div className="rcon-header__mark"><CodeOutlined /></div>
        <div className="rcon-header__main">
          <h3>{titleName} RCON管理</h3>
          <Text>127.0.0.1:{rconPort} · 命令会自动移除前导 / 后发送到 ASA RCON</Text>
        </div>
        <Space size={8}>
          <Tag color={statusColor(history?.status)}>{statusText(history?.status)}</Tag>
          <Tag color={connectionTag.color}>{connectionTag.text}</Tag>
          <Tag color="blue">RCON {rconPort}</Tag>
        </Space>
      </header>

      <main className="rcon-layout">
        <section className="rcon-left">
          <RconLogPanel key={history?.cursor.generation} instanceId={instanceId} latest={history} error={historyError} />

          <section className="rcon-panel rcon-command-panel">
            <div className="rcon-panel__title">
              <span>命令输入</span>
              <small>Enter 发送 · Shift+Enter 换行 · / 补全</small>
            </div>
            <div className="rcon-command-box">
              {showSuggestions && (
                <div className="rcon-suggestions themed-scrollbar" onMouseDown={(event) => event.preventDefault()}>
                  {suggestions.length === 0 ? (
                    <div className="rcon-suggestions__empty">没有匹配的 RCON 命令</div>
                  ) : suggestions.map((item, index) => (
                    <button
                      type="button"
                      className={`rcon-suggestion${index === activeSuggestionIndex ? ' rcon-suggestion--active' : ''}`}
                      key={item.command}
                      onClick={() => insertCommand(item)}
                    >
                      <strong>/{item.signature}</strong>
                      <span>{item.description}</span>
                    </button>
                  ))}
                </div>
              )}
              <Input.TextArea
                classNames={{ textarea: 'rcon-command-input themed-scrollbar' }}
                value={commandText}
                onChange={(event) => setCommandText(event.target.value)}
                onFocus={() => setCommandFocused(true)}
                onBlur={() => window.setTimeout(() => setCommandFocused(false), 120)}
                onKeyDown={handleCommandKeyDown}
                disabled={inputDisabled}
                autoSize={{ minRows: 3, maxRows: 5 }}
                placeholder={commandPlaceholder}
              />
              <div className="rcon-command-actions">
                <Text type="secondary">历史记录按实例保存在管理器主机上。</Text>
                <Space>
                  <Button icon={<ClearOutlined />} disabled={!history?.entries.length} loading={clearing} onClick={() => void clearHistory()}>清空日志</Button>
                  <Button type="primary" icon={<SendOutlined />} loading={sending} disabled={!canSend} onClick={() => void sendCommand()}>发送命令</Button>
                </Space>
              </div>
            </div>
          </section>
        </section>

        <RconCommandCatalog insertCommand={insertCommand} />
      </main>
    </Flex>
  )
}
