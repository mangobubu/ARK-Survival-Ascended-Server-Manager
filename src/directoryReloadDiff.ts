import { defaultConfig } from './data'
import { hiddenIniKeys, type InstanceMap } from './asaIniFields'
import type { ImportedServerConfigPreview, IniFileName, ModItem, PreservedIni, ServerConfig } from './types'

type FieldKey = Exclude<keyof ServerConfig, 'preservedIni'>

export type ReloadDraft = {
  config: ServerConfig
  baseline: Partial<ServerConfig>
  mods: ModItem[]
  savedMods: ModItem[]
}

type FieldChange = {
  key: FieldKey | 'activeMods'
  kind: '新增' | '修改' | '移除'
  conflict: boolean
  detail: string
}

const instanceFields = new Set<FieldKey>(['sessionName', 'gamePort', 'rconPort', 'maxPlayers', 'clusterId', 'clusterDirOverride', 'adminPassword', 'pve'])
const fileNames: IniFileName[] = ['Game.ini', 'GameUserSettings.ini', 'Engine.ini']
const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b)
const activeIds = (mods: ModItem[]) => mods.filter(mod => mod.enabled).map(mod => mod.id)

function describe(value: unknown) {
  if (typeof value === 'boolean') return value ? '开启' : '关闭'
  if (typeof value === 'number') return String(value)
  if (Array.isArray(value)) return value.length + ' 项'
  // 任意模组或自定义字符串都可能含凭据，差异列表只展示文本状态。
  if (typeof value === 'string' && value.length) return '已设置文本'
  return '未设置'
}

function groupEntries(data: PreservedIni) {
  const groups = new Map<string, { label: string; values: string[] }>()
  for (const file of fileNames) {
    for (const section of data[file] ?? []) {
      for (const entry of section.entries) {
        if (entry.custom) continue
        const id = JSON.stringify([file, section.section.toLowerCase(), entry.key.toLowerCase()])
        const group = groups.get(id) ?? { label: file + ' [' + section.section + '] ' + entry.key, values: [] }
        group.values.push(entry.value)
        groups.set(id, group)
      }
    }
  }
  return groups
}

function comparePreserved(preview: ImportedServerConfigPreview, current: PreservedIni = {}) {
  const preserved = { ...current }
  const found = new Set(preview.foundFiles.map(path => path.split(/[\\/]/).pop()?.toLowerCase()))
  // 未找到的文件仍可从上次保存的副本重建。
  for (const file of fileNames) {
    if (!found.has(file.toLowerCase())) continue
    const sections = preview.config.preservedIni?.[file]
    if (sections?.length) preserved[file] = sections
    else delete preserved[file]
  }
  const before = groupEntries(current)
  const after = groupEntries(preserved)
  const raw = []
  for (const id of new Set([...before.keys(), ...after.keys()])) {
    const old = before.get(id)
    const fresh = after.get(id)
    if (!same(old?.values, fresh?.values)) {
      raw.push({ id, label: (fresh ?? old)!.label, kind: !old ? '新增' : !fresh ? '移除' : '修改' })
    }
  }
  return { preserved, raw, rawChanged: !same(current, preserved) }
}

export function compareDirectory(preview: ImportedServerConfigPreview, draft: ReloadDraft, instance: InstanceMap) {
  const hidden = hiddenIniKeys(instance)
  const changes: FieldChange[] = []
  const next: Partial<ServerConfig> = {}
  const presentKeys = Object.keys(preview.config) as (keyof ServerConfig)[]
  const candidates = new Set([...(preview.managedFields ?? []), ...presentKeys])
  for (const key of candidates) {
    if (key === 'activeMods' || key === 'preservedIni' || key === 'rconEnabled' || hidden.has(key) || !Object.hasOwn(defaultConfig, key)) continue
    const present = Object.hasOwn(preview.config, key)
    if (!present && instanceFields.has(key)) continue
    const current = draft.config[key]
    if (!present && defaultConfig[key] === undefined && current == null) continue
    const value = present ? preview.config[key] : defaultConfig[key] ?? null
    if (same(value, current)) continue
    const hasPrior = Object.hasOwn(draft.baseline, key)
    const prior = hasPrior ? draft.baseline[key] : defaultConfig[key]
    Object.assign(next, { [key]: value })
    changes.push({
      key,
      kind: !present ? '移除' : hasPrior ? '修改' : '新增',
      conflict: !same(prior, current),
      detail: describe(current) + ' → ' + describe(value),
    })
  }

  let mods = draft.mods
  if (preview.managedFields?.includes('activeMods') && !same(activeIds(mods), activeIds(preview.mods))) {
    const ids = new Set(preview.mods.map(mod => mod.id))
    const existing = new Map(mods.map(mod => [mod.id, mod]))
    mods = [
      ...preview.mods.map(mod => ({ ...(existing.get(mod.id) ?? mod), enabled: true })),
      ...mods.filter(mod => !ids.has(mod.id)).map(mod => ({ ...mod, enabled: false })),
    ]
    changes.push({
      key: 'activeMods', kind: '修改',
      conflict: !same(activeIds(draft.savedMods), activeIds(draft.mods)),
      detail: '启用的 MOD 数量 ' + activeIds(draft.mods).length + ' → ' + ids.size,
    })
  }
  return { changes, next, mods, ...comparePreserved(preview, draft.config.preservedIni) }
}
