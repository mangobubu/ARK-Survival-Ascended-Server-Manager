import { useCallback, useEffect, useRef, useState } from 'react'
import { enforceRequiredRconConfig } from './appShell'
import { getInstanceEditor, saveInstanceConfig } from './backendApi'
import { defaultConfig, getMapSelection, mapSelectionError } from './data'
import type { InstanceConfigChangedEvent } from './syncEvents'
import type { InstanceDetailsEdits, InstanceEditorData, ModItem, ServerConfig, ServerInstance } from './types'

const editorId = crypto.getRandomValues(new Uint32Array(4)).join('-')
const SAVE_DELAY = 500

interface Draft {
  id: string
  config: ServerConfig
  details: InstanceDetailsEdits
  mods: ModItem[]
  baseline: InstanceEditorData
  dirty: boolean
  error?: string
  conflict?: boolean
}

function fromStored(id: string, name: string, baseline: InstanceEditorData): Draft {
  const { config, mods, details } = baseline
  return {
    id, baseline, mods, dirty: false,
    config: enforceRequiredRconConfig({ ...defaultConfig, sessionName: name, ...config }),
    details: {
      map: details?.map ? getMapSelection(details.map.code, details.map.name) : undefined,
      installPath: details?.installPath ?? undefined,
      description: details?.description ?? undefined,
    },
  }
}

function validationError({ config, details }: Draft) {
  if (!config.sessionName.trim()) return '请输入实例名称'
  if (details.installPath !== undefined && !details.installPath.trim()) return '请输入实例目录'
  if (!config.adminPassword.trim()) return '请先设置管理员密码，RCON 必须保持启用'
  return details.map && mapSelectionError(details.map)
}

export function useInstanceEditor(selected: Pick<ServerInstance, 'id' | 'name' | 'status'> | undefined, replaceInstance: (item: ServerInstance) => void) {
  const [draft, setDraft] = useState<Draft>()
  const [loadingError, setLoadingError] = useState('')
  const [saving, setSaving] = useState(false)
  const current = useRef<Draft | undefined>(undefined)
  const sequence = useRef(0)
  const writing = useRef<Promise<boolean> | null>(null)
  const timer = useRef<number | undefined>(undefined)
  const id = selected?.id
  const busy = !!selected && !['running', 'stopped', 'error'].includes(selected.status)

  const show = useCallback((next: Draft | undefined) => {
    current.current = next
    setDraft(next)
  }, [])

  const load = useCallback(async (instance: Pick<ServerInstance, 'id' | 'name'>) => {
    const ticket = ++sequence.current
    show(undefined)
    setLoadingError('')
    try {
      const stored = await getInstanceEditor(instance.id)
      if (ticket === sequence.current) show(fromStored(instance.id, instance.name, stored))
    } catch (error) {
      if (ticket === sequence.current) setLoadingError(String(error))
    }
  }, [show])

  useEffect(() => {
    if (selected) void load(selected)
    else show(undefined)
    return () => {
      sequence.current++
      window.clearTimeout(timer.current)
    }
    // 状态轮询会替换实例对象，只有切换实例才需要重新加载编辑器。
  }, [id, load, show])

  const edit = useCallback((change: (item: Draft) => Partial<Draft>) => {
    const item = current.current
    if (!item || item.id !== id) return
    show({ ...item, ...change(item), dirty: true, error: item.conflict ? item.error : undefined })
  }, [id, show])

  const updateConfig = useCallback(<K extends keyof ServerConfig>(key: K, value: ServerConfig[K]) => {
    edit(item => ({ config: { ...item.config, [key]: key === 'rconEnabled' ? true : value } }))
  }, [edit])

  const updateDetails = useCallback((changes: InstanceDetailsEdits) => {
    edit(item => ({ details: { ...item.details, ...changes } }))
  }, [edit])
  const updateMods = useCallback((mods: ModItem[]) => edit(() => ({ mods })), [edit])
  const adopt = useCallback((config: ServerConfig, mods: ModItem[]) => {
    edit(() => ({ config: enforceRequiredRconConfig(config), mods }))
  }, [edit])

  const flush = useCallback(async (): Promise<boolean> => {
    window.clearTimeout(timer.current)
    if (writing.current) return writing.current
    if (!current.current?.dirty) return true
    if (busy || current.current.id !== id || current.current.conflict) return false
    const ticket = sequence.current
    const save = async () => {
      // 请求期间继续编辑时，仅标记已提交的快照，随后串行保存最新输入。
      while (current.current?.dirty && ticket === sequence.current) {
        const snapshot = current.current
        if (snapshot.conflict || snapshot.id !== id) return false
        const problem = validationError(snapshot)
        if (problem) {
          show({ ...snapshot, error: problem })
          return false
        }
        try {
          const config = enforceRequiredRconConfig(snapshot.config)
          config.sessionName = config.sessionName.trim()
          const { editor, ...saved } = await saveInstanceConfig(snapshot.id, config, snapshot.mods, snapshot.details, editorId)
          if (ticket !== sequence.current || current.current?.conflict) return false
          replaceInstance(saved)
          const stored = editor ?? await getInstanceEditor(snapshot.id)
          if (ticket !== sequence.current || current.current?.conflict) return false
          if (current.current === snapshot) {
            show(fromStored(saved.id, saved.name, stored))
          } else if (current.current) {
            show({ ...current.current, baseline: stored })
          }
        } catch (error) {
          if (current.current === snapshot) {
            show({ ...snapshot, error: String(error) })
            return false
          }
        }
      }
      return ticket === sequence.current
    }
    setSaving(true)
    writing.current = save().finally(() => {
      writing.current = null
      setSaving(false)
    })
    return writing.current
  }, [busy, id, replaceInstance, show])

  const active = draft?.id === id ? draft : undefined
  useEffect(() => {
    if (!active?.dirty || active.error || busy || saving) return
    timer.current = window.setTimeout(() => void flush(), SAVE_DELAY)
    return () => window.clearTimeout(timer.current)
  }, [active, busy, saving, flush])

  useEffect(() => {
    if (!active?.dirty) return
    const onBlur = () => { if (!current.current?.error) void flush() }
    const beforeUnload = (event: BeforeUnloadEvent) => {
      if (!current.current?.dirty) return
      onBlur()
      event.preventDefault()
      event.returnValue = true
    }
    window.addEventListener('blur', onBlur)
    window.addEventListener('beforeunload', beforeUnload)
    return () => {
      window.removeEventListener('blur', onBlur)
      window.removeEventListener('beforeunload', beforeUnload)
    }
  }, [active?.dirty, flush])

  function receive(payload: InstanceConfigChangedEvent) {
    if (payload.sourceClientId === editorId) return
    replaceInstance(payload.instance)
    if (payload.instanceId !== id) return
    const local = current.current
    if (local?.dirty) {
      show({ ...local, conflict: true, error: '另一端已修改配置，自动保存已暂停。请选择保留本地修改或重新加载。' })
      return
    }
    sequence.current++
    show(fromStored(id, payload.instance.name, payload))
    setLoadingError('')
  }

  const retry = useCallback(() => {
    if (active) show({ ...active, conflict: false, error: undefined })
  }, [active, show])
  const isCurrent = useCallback((item: Draft) =>
    current.current?.id === item.id && current.current.mods === item.mods, [])

  return {
    draft: active, loadingError, busy, saving, load, flush, retry, receive,
    updateConfig, updateDetails, updateMods, adopt,
    isCurrent,
  }
}
