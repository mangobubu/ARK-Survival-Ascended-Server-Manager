export interface ApiPluginResource {
  id: number
  name: string
  author: string
  description: string
  latestVersion: string
  paid: boolean
  price: string
  url: string
}

export interface InstalledApiPlugin {
  folder: string
  name: string
  version: string | null
  resourceId: number | null
}

export interface ApiPluginRow {
  key: string
  local?: InstalledApiPlugin
  resource?: ApiPluginResource
}

export interface PluginGroup extends ApiPluginRow {
  locals: Map<string, InstalledApiPlugin>
}

export function groupPlugins(resources: ApiPluginResource[], inventories: Map<string, { plugins: InstalledApiPlugin[] }>) {
  const groups = new Map<string, PluginGroup>()
  for (const [id, { plugins }] of inventories) {
    // 先在单台实例内匹配资源，再合并显示。不同版本的同一资源可能有不同目录名。
    for (const row of pluginRows(resources, plugins)) {
      const key = row.key.toLowerCase()
      let group = groups.get(key)
      if (!group) {
        group = { ...row, locals: new Map() }
        groups.set(key, group)
      }
      if (row.local) {
        group.local ??= row.local
        group.locals.set(id, row.local)
      }
    }
  }
  if (!inventories.size) return resources.map<PluginGroup>(resource => ({
    key: `resource-${resource.id}`, resource, locals: new Map(),
  }))
  return [...groups.values()].sort((a, b) => Number(Boolean(b.local)) - Number(Boolean(a.local)))
}

export type PluginImportSource = { desktopPath: string } | { zipBase64: string }
export type ApiPluginAction =
  | { kind: 'download'; resourceId: number; folder?: string }
  | { kind: 'associate'; resourceId: number; folder: string }
  | { kind: 'import'; resourceId?: number; folder?: string; source: PluginImportSource }
  | { kind: 'uninstall'; folder: string }

function nameKey(value: string) {
  return value.split('|', 1)[0].toLowerCase()
    .replace(/\b(?:ark[\s:-]*sa|asa|ascended)\b/g, '').replace(/[^\p{L}\p{N}]/gu, '')
}

export function pluginRows(resources: ApiPluginResource[], installed: InstalledApiPlugin[]): ApiPluginRow[] {
  const linked = new Map<number, InstalledApiPlugin>()
  const byName = new Map<string, ApiPluginResource[]>()
  for (const item of resources) {
    const local = installed.find(plugin => plugin.resourceId === item.id)
    if (local) { linked.set(item.id, local); continue }
    const key = nameKey(item.name)
    if (key) byName.set(key, [...(byName.get(key) ?? []), item])
  }
  // 手动安装没有资源 ID。只有目录两端都唯一匹配时才合并，否则留给服主关联。
  const candidates = new Map<number, InstalledApiPlugin[]>()
  for (const local of installed) {
    if (local.resourceId !== null) continue
    const matches = new Set([local.name, local.folder].flatMap(name => byName.get(nameKey(name)) ?? []))
    if (matches.size !== 1) continue
    const [match] = matches
    candidates.set(match.id, [...(candidates.get(match.id) ?? []), local])
  }
  for (const [id, local] of candidates) if (local.length === 1) linked.set(id, local[0])
  const matched = new Set(linked.values())
  return [
    ...installed.filter(item => !matched.has(item)).map(local => ({ key: `local-${local.folder}`, local })),
    ...resources.map(resource => ({ key: `resource-${resource.id}`, resource, local: linked.get(resource.id) })),
  ].sort((a, b) => Number(Boolean(b.local)) - Number(Boolean(a.local)))
}

export function comparePluginVersions(current?: string | null, latest?: string) {
  if (!current?.trim() || !latest?.trim()) return 'unknown'
  const clean = (s: string) => s.trim().toLowerCase().replace(/^v(?=\d)/, '')
  const a = clean(current)
  const b = clean(latest)
  if (a === b) return 'same'
  if (![a, b].every(v => /^\d+(\.\d+)*$/.test(v))) return 'different'
  if (a.replace(/(?:\.0)+$/, '') === b.replace(/(?:\.0)+$/, '')) return 'same'
  const left = a.split('.').map(Number)
  const right = b.split('.').map(Number)
  for (let i = 0; i < Math.max(left.length, right.length); i++) {
    const diff = (left[i] ?? 0) - (right[i] ?? 0)
    if (diff) return diff < 0 ? 'update' : 'ahead'
  }
  // 有些发布者区分 1.01 与 1.1，数字相等时也保留切换官网版的入口。
  return 'different'
}
