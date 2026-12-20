import { useEffect, useState } from 'react'
import { PlusOutlined, SearchOutlined } from '@ant-design/icons'
import { Alert, Button, Empty, Input, Select, Spin, Tag, Tooltip, Typography } from 'antd'
import AddModDialog from './AddModDialog'
import { getInstanceMods } from './backendApi'
import { normalizeModId, validModId } from './data'
import type { BatchModChange, ModInfo, ModItem, ServerInstance } from './types'

type ModGroup = { mod: ModInfo; states: Map<string, boolean> }
type Action = BatchModChange['kind'] | 'keep'

function groupMods(instances: ServerInstance[], lists: ModItem[][]) {
  const groups = new Map<string, ModGroup>()
  lists.forEach((mods, index) => {
    for (const item of mods) {
      const id = normalizeModId(item.id)
      const group = groups.get(id) ?? { mod: item, states: new Map<string, boolean>() }
      if (group.mod.name === `MOD ${group.mod.id}`) group.mod = item
      group.states.set(instances[index].id, item.enabled)
      groups.set(id, group)
    }
  })
  return groups
}

export function modChangeError(changes: BatchModChange[]) {
  const ids = new Set(changes.map(change => change.id))
  for (const change of changes) {
    if (change.kind !== 'replace') continue
    if (!validModId(change.newId)) return `请为 MOD ${change.id} 填写新的 CurseForge 项目 ID，必须是正整数。`
    if (ids.has(change.newId)) return `MOD ${change.newId} 的操作重复或冲突，请检查替换 ID。`
    ids.add(change.newId)
  }
}

export default function BatchModEditor({ instances, catalog, changes, onChange }: {
  instances: ServerInstance[]
  catalog: boolean
  changes: BatchModChange[]
  onChange: (changes: BatchModChange[]) => void
}) {
  const [groups, setGroups] = useState<Map<string, ModGroup>>()
  const [error, setError] = useState('')
  const [reload, setReload] = useState(0)
  const [search, setSearch] = useState('')
  const [picker, setPicker] = useState<'manual' | 'catalog' | null>(null)

  useEffect(() => {
    let active = true
    setError('')
    void Promise.all(instances.map(item => getInstanceMods(item.id))).then(lists => {
      if (active) setGroups(groupMods(instances, lists))
    }).catch(reason => {
      if (active) setError(reason instanceof Error ? reason.message : String(reason))
    })
    return () => { active = false }
  }, [instances, reload])

  if (error) return <Alert showIcon type="error" title="无法读取 MOD 列表" description={error}
    action={<Button size="small" onClick={() => setReload(reload + 1)}>重试</Button>} />
  if (!groups) return <Spin />

  const edits = new Map(changes.map(change => [change.id, change]))
  const existingIds = new Set(edits.keys())
  const rows = new Map<string, ModGroup>()
  for (const change of changes) {
    if (change.kind === 'replace') existingIds.add(change.newId)
    if (change.kind === 'add' && !groups.has(change.id)) {
      rows.set(change.id, { mod: change, states: new Map() })
    }
  }
  for (const [id, group] of groups) {
    if (group.states.size === instances.length) existingIds.add(id)
    rows.set(id, group)
  }
  const query = search.trim().toLowerCase()
  const visible = [...rows].filter(([id, { mod }]) => id.includes(query) || mod.name.toLowerCase().includes(query))

  function changeAction(id: string, mod: ModInfo, action: Action, newId = '') {
    const next = changes.filter(change => change.id !== id)
    if (action === 'add') next.push({ kind: action, id, name: mod.name, version: mod.version, size: mod.size })
    else if (action === 'replace') next.push({ kind: action, id, newId })
    else if (action !== 'keep') next.push({ kind: action, id })
    onChange(next)
  }

  return <div className="batch-mods">
    <div className="batch-mods__toolbar">
      <Input allowClear prefix={<SearchOutlined />} placeholder="搜索已有 MOD 名称或 ID" aria-label="搜索已有 MOD"
        value={search} onChange={event => setSearch(event.target.value)} />
      <Button icon={<PlusOutlined />} onClick={() => setPicker('manual')}>按 ID 添加</Button>
      {catalog && <Button onClick={() => setPicker('catalog')}>从 CurseForge 添加</Button>}
    </div>
    <Typography.Text type="secondary">
      新 MOD 追加到末尾并启用。替换 ID 保留原顺序和启用状态。地图必需的 MOD 始终加载。
    </Typography.Text>
    <div className="batch-config__edits themed-scrollbar">
      {!visible.length && <Empty image={Empty.PRESENTED_IMAGE_SIMPLE}
        description={query ? '没有匹配的 MOD' : '所选实例尚未添加 MOD'} />}
      {visible.map(([id, { mod, states }]) => {
        const edit = edits.get(id)
        const enabled = [...states.values()].filter(Boolean).length
        const missing = instances.length - states.size
        const action = edit?.kind ?? 'keep'
        const target = edit?.kind === 'replace' && edit.newId !== id ? groups.get(edit.newId) : undefined
        const conflicts = target && [...states.keys()].filter(key => target.states.has(key)).length
        return <div key={id} className="batch-mods__row" data-action={action}>
          <div className="batch-mods__name">
            <Typography.Text strong ellipsis title={mod.name}>{mod.name}</Typography.Text>
            <Typography.Text type="secondary">ID {id}</Typography.Text>
          </div>
          <Tooltip title={() => instances.map(item => <div key={item.id}>
            {item.name} · {states.has(item.id) ? states.get(item.id) ? '已启用' : '已禁用' : '未添加'}
          </div>)}>
            <div className="batch-mods__state">
              <Tag color={missing ? 'processing' : 'success'}>已添加 {states.size}/{instances.length}</Tag>
              <Typography.Text type="secondary">已启用 {enabled} 台</Typography.Text>
            </div>
          </Tooltip>
          <div className="batch-mods__action">
            {edit?.kind === 'replace' && <Input aria-label={`替换 MOD ${id} 的新 ID`} placeholder="新项目 ID" inputMode="numeric"
              value={edit.newId} status={validModId(edit.newId) ? undefined : 'error'}
              onChange={event => changeAction(id, mod, 'replace', normalizeModId(event.target.value))} />}
            {!states.size ? <>
              <Tag color="blue">待添加到 {missing} 台</Tag>
              <Button type="link" aria-label={`撤销添加 MOD ${id}`} onClick={() => changeAction(id, mod, 'keep')}>撤销</Button>
            </> : <Select<Action> aria-label={`MOD ${id} 操作`} value={action}
              onChange={value => changeAction(id, mod, value)}
              options={[
                { value: 'keep', label: '不修改' },
                ...(missing ? [{ value: 'add', label: `补齐 ${missing} 台` }] : []),
                { value: 'enable', label: `启用 ${states.size - enabled} 台`, disabled: enabled === states.size },
                { value: 'disable', label: `禁用 ${enabled} 台`, disabled: !enabled },
                { value: 'replace', label: '替换 ID' },
                { value: 'remove', label: <Typography.Text type="danger">删除 MOD</Typography.Text> },
              ]} />}
          </div>
          {!!conflicts && <Typography.Text type="warning" className="batch-mods__conflict">
            {conflicts} 台实例已有目标 ID，无法保存这些实例的本次修改。
          </Typography.Text>}
        </div>
      })}
    </div>
    {picker && <AddModDialog catalog={picker === 'catalog'} existingIds={existingIds}
      onCancel={() => setPicker(null)}
      onAdd={items => {
        onChange([...changes, ...items.map(item => ({ kind: 'add' as const, ...item }))])
        setSearch('')
        setPicker(null)
      }} />}
  </div>
}
