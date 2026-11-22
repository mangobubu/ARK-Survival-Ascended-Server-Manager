// 参数拼写、默认值及地图范围见 https://ark.wiki.gg/wiki/Server_configuration 。
// 补充参数取自 ASA 78.28、86.12、88.22、89.24 的更新说明。
import catalog from './asaIniFields.json'
import serverMaps from './serverMaps.json'
import type { ServerInstance } from './types'

export type IniOverrides = Partial<
  Record<keyof typeof catalog.booleans, boolean | null> &
  Record<keyof typeof catalog.numbers, number | null> &
  Record<keyof typeof catalog.texts, string | null>
>

interface Definition {
  ini: string
  section: string
  label: string
  group: string
  default: boolean | number | string | null
  help: string
  maps?: readonly string[]
  format?: string
  min?: number
  positive?: boolean
  integer?: boolean
  asaUnverified?: boolean
}

function fieldsOf<K extends keyof typeof catalog>(kind: K, definitions: typeof catalog[K]) {
  return (Object.keys(definitions) as (keyof typeof catalog[K] & string)[]).map(key => ({
    kind, key, spec: definitions[key] as Definition,
  }))
}

export const iniFields = [
  ...fieldsOf('booleans', catalog.booleans),
  ...fieldsOf('numbers', catalog.numbers),
  ...fieldsOf('texts', catalog.texts),
]

export const inheritedIniDefaults = Object.fromEntries(iniFields.map(({ key }) => [key, undefined])) as Record<keyof IniOverrides, undefined>

export type InstanceMap = Pick<ServerInstance, 'map' | 'mapCode'>
const officialMapCodes = new Set(serverMaps.map(map => map.code.toLowerCase()))

export function iniFieldVisible(spec: Definition, instance: InstanceMap) {
  const selected = instance.mapCode.trim().toLowerCase()
  return !spec.maps || spec.maps.some(code => code === 'Fjordur'
    ? !officialMapCodes.has(selected) && instance.map.trim().toLowerCase() === 'fjordur'
    : code.toLowerCase() === selected)
}

export function hiddenIniKeys(instance: InstanceMap): Set<string> {
  const hidden = new Set<string>(iniFields.filter(({ spec }) => !iniFieldVisible(spec, instance)).map(({ key }) => key))
  if (instance.mapCode !== 'Aberration_WP') hidden.add('crossArkAllowForeignDinoDownloads')
  if (instance.mapCode !== 'LostColony_WP') {
    for (const key of ['limitBunkersPerTribe', 'limitBunkersPerTribeNum', 'allowBunkersInPreventionZones',
      'allowRidingDinosInsideBunkers', 'allowBunkerModulesAboveGround', 'allowDinoAIInsideBunkers',
      'allowBunkerModulesInPreventionZones', 'minDistanceBetweenBunkers', 'enemyAccessBunkerHPThreshold',
      'bunkerUnderHPThresholdDmgMultiplier']) hidden.add(key)
  }
  return hidden
}
