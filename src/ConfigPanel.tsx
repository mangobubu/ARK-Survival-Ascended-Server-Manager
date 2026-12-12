import { memo, startTransition, useCallback, useEffect, useMemo, useRef, useState } from 'react'
import {
  ApartmentOutlined,
  ArrowDownOutlined,
  ArrowUpOutlined,
  BugOutlined,
  CloudSyncOutlined,
  CodeOutlined,
  DeleteOutlined,
  FileSearchOutlined,
  FolderOpenOutlined,
  HistoryOutlined,
  LinkOutlined,
  PlusOutlined,
  ReloadOutlined,
  SafetyCertificateOutlined,
  SearchOutlined,
  SettingOutlined,
  ThunderboltOutlined,
} from '@ant-design/icons'
import type { MouseEvent, ReactNode } from 'react'
import {
  Alert,
  Avatar,
  Button,
  Checkbox,
  Empty,
  Input,
  Modal,
  Pagination,
  Progress,
  Space,
  Spin,
  Switch,
  Tabs,
  Tag,
  Tooltip,
  Typography,
  message,
} from 'antd'
import { getInstanceMapDisplay, getActiveModIds, getMapSelection, resolveMapSelection, serverMapsByCode } from './data'
import { groupVisibleIniFields, renderCommonField, renderIniFieldGroups } from './iniFieldControls'
import ItemStackOverrideEditor from './itemStackOverrideEditor'
import DirectoryReload from './DirectoryReload'
import { statusMeta } from './appShell'
import HostDirectoryInput from './HostDirectoryInput'
import ServerMapSelect from './ServerMapSelect'
import ManualModDialog from './ManualModDialog'
import { searchCurseForgeMods } from './backendApi'
import { openExternalLink } from './externalLinks'
import { hasLaunchFlag, launchArgumentTokens, setPlayerStorageFlag, transferBackupFlag, useStoreFlag } from './playerStorageArgs'
import {
  AccordionGroup,
  type AccordionPosition,
  Field,
  NumberField,
  SectionCard,
  indexSearchNode,
  hasRenderableNode,
  normalizeSearchText,
} from './configPanelLayout'
import type {
  CurseForgeModSearchResult,
  CurseForgeModSummary,
  GlobalSettings,
  InstanceDetailsEdits,
  ItemStackOverride,
  ModItem,
  ServerConfig,
  ServerInstance,
} from './types'

const { Text, Paragraph } = Typography
const downloadCountFormat = new Intl.NumberFormat('zh-CN', { notation: 'compact', maximumFractionDigits: 1 })
const modDateFormat = new Intl.DateTimeFormat('zh-CN', { year: 'numeric', month: '2-digit', day: '2-digit' })

type AppLanguage = GlobalSettings['language']

const CURSEFORGE_PAGE_SIZE = 20
const EMPTY_CURSEFORGE_RESULT: CurseForgeModSearchResult = { items: [], totalCount: 0 }

function formatDownloadCount(value: number) {
  return downloadCountFormat.format(value)
}

function formatModDate(value: string) {
  const date = new Date(value)
  if (Number.isNaN(date.getTime())) return '未知时间'
  return modDateFormat.format(date)
}

interface ConfigTab {
  key: string
  label: string
  disabled?: boolean
  className?: string
  render: () => ReactNode
}

// 由主窗口持有，切换实例只继承浏览位置。表单草稿和弹窗仍随实例加载。
export interface ConfigPanelNavigation {
  activeTab: string
  search: string
  positions: Partial<Record<string, AccordionPosition>>
}

interface ConfigTabBodyProps {
  active: boolean
  tab: ConfigTab
  position: AccordionPosition
  searching: boolean
}

const ConfigTabBody = memo(function ConfigTabBody({ tab, position, searching }: ConfigTabBodyProps) {
  return <AccordionGroup position={position} forceExpand={searching} className={tab.className}>{tab.render()}</AccordionGroup>
}, (prev, next) => !next.active || (prev.tab === next.tab && prev.searching === next.searching))

function ConfigTabs({ tabs, navigation, searching }: { tabs: ConfigTab[]; navigation: ConfigPanelNavigation; searching: boolean }) {
  const [activeTab, setActiveTab] = useState(navigation.activeTab)
  const activeKey = tabs.some(tab => tab.key === activeTab) ? activeTab : tabs[0].key
  const items = tabs.map(tab => {
    const { key, label, disabled } = tab
    const position = navigation.positions[key] ??= {}
    return {
      key, label, disabled,
      children: disabled ? tab.render() : <ConfigTabBody active={key === activeKey} tab={tab} position={position} searching={searching} />,
    }
  })
  function selectTab(key: string) {
    navigation.activeTab = key
    setActiveTab(key)
  }
  return <Tabs activeKey={activeKey} onChange={selectTab} items={items} />
}

type IniControls = ReturnType<typeof renderIniFieldGroups>

function SearchableConfigTabs({ getTabs, navigation }: {
  getTabs: (searching: boolean) => ConfigTab[]
  navigation: ConfigPanelNavigation
}) {
  const [query, setQuery] = useState(() => normalizeSearchText(navigation.search))
  const timer = useRef<number | undefined>(undefined)
  const composing = useRef(false)
  useEffect(() => () => window.clearTimeout(timer.current), [])
  function search(value: string) {
    navigation.search = value
    window.clearTimeout(timer.current)
    const next = normalizeSearchText(value)
    if (!next) setQuery('')
    else if (!composing.current) {
      timer.current = window.setTimeout(() => startTransition(() => setQuery(next)), 100)
    }
  }

  const searching = !!query
  const tabs = useMemo(() => getTabs(searching), [getTabs, searching])
  const index = useMemo(() => searching
    ? tabs.map(tab => ({ tab, label: normalizeSearchText(tab.label), match: indexSearchNode(tab.render()) }))
    : null, [tabs, searching])
  const filtered = index ? index.map(({ tab, label, match }) => {
    if (label.includes(query)) return tab
    const children = match(query)
    return hasRenderableNode(children) ? { ...tab, render: () => children } : null
  }).filter((tab): tab is ConfigTab => tab !== null) : tabs
  const visible = filtered.length ? filtered : [{
    key: 'config-search-empty', label: '无结果', disabled: true,
    render: () => <div className="config-panel__search-empty">
      <Empty image={Empty.PRESENTED_IMAGE_SIMPLE} description="没有匹配的配置项" />
    </div>,
  }]

  return <>
    <div className="config-panel__search">
      <Input
        allowClear aria-label="搜索配置项" placeholder="搜索配置项、分组或 INI 参数" prefix={<SearchOutlined />}
        defaultValue={navigation.search}
        onCompositionStart={() => { composing.current = true; window.clearTimeout(timer.current) }}
        onCompositionEnd={event => { composing.current = false; search(event.currentTarget.value) }}
        onChange={event => search(event.target.value)}
      />
      {searching && (
        <div className="config-panel__search-meta">
          <span>{filtered.length ? `已筛选 ${filtered.length} 个页签` : '未找到匹配配置'}</span>
          <span>搜索时自动展开匹配分组</span>
        </div>
      )}
    </div>
    <ConfigTabs tabs={visible} navigation={navigation} searching={searching} />
  </>
}

interface ConfigPanelProps {
  navigation: ConfigPanelNavigation
  instance: Pick<ServerInstance, 'id' | 'name' | 'map' | 'mapCode' | 'installPath' | 'description' | 'status'>
  details: InstanceDetailsEdits
  onDetailsChange: (changes: InstanceDetailsEdits) => void
  config: ServerConfig
  mods: ModItem[]
  saveStatus: string
  saveError?: string
  conflict?: boolean
  onRetry: () => void
  onReload: () => void
  baseline: Partial<ServerConfig>
  savedMods: ModItem[]
  onAdopt: (config: ServerConfig, mods: ModItem[]) => void
  language: AppLanguage
  curseforgeApiKeyConfigured: boolean
  onConfigChange: <K extends keyof ServerConfig>(key: K, value: ServerConfig[K]) => void
  onModsChange: (mods: ModItem[]) => void
  onRestart: () => void
  onCheckModUpdates: () => void
  checkingMods?: boolean
  restarting: boolean
  actionsDisabled?: boolean
}

export default memo(function ConfigPanel({
  navigation, instance, details, onDetailsChange, config, mods, baseline, savedMods, onAdopt,
  language, curseforgeApiKeyConfigured, onConfigChange, onModsChange, onCheckModUpdates,
  saveStatus, saveError, conflict, onRetry, onReload, onRestart, restarting,
  checkingMods = false, actionsDisabled = false,
}: ConfigPanelProps) {
  const [messageApi, contextHolder] = message.useMessage()
  const [modDialog, setModDialog] = useState<'manual' | 'catalog' | null>(null)
  const [itemStackModalOpen, setItemStackModalOpen] = useState(false)
  const [modSearch, setModSearch] = useState('')
  const [modSearchPage, setModSearchPage] = useState(1)
  const [modCatalog, setModCatalog] = useState<CurseForgeModSearchResult>(EMPTY_CURSEFORGE_RESULT)
  const [modCatalogLoading, setModCatalogLoading] = useState(false)
  const [modCatalogError, setModCatalogError] = useState('')
  const [modCatalogReload, setModCatalogReload] = useState(0)
  const [selectedCatalogMods, setSelectedCatalogMods] = useState<CurseForgeModSummary[]>([])
  const modRequestSequence = useRef(0)
  const set = onConfigChange
  const commonField = renderCommonField(config, onConfigChange)
  const selection = details.map ?? getMapSelection(instance.mapCode, instance.map)
  const draftMap = details.map && resolveMapSelection(details.map)
  const map = draftMap?.name ?? instance.map
  const mapCode = draftMap?.code ?? instance.mapCode
  const installPath = details.installPath ?? instance.installPath
  const mapName = getInstanceMapDisplay({ map, mapCode }, language).name
  const isAberration = mapCode === 'Aberration_WP'
  const isLostColony = mapCode === 'LostColony_WP'
  const iniGroups = useMemo(() => groupVisibleIniFields({ map, mapCode }), [map, mapCode])
  const itemStackOverrides = useMemo(() => config.itemStackOverrides ?? [], [config.itemStackOverrides])
  const updateItemOverrides = useCallback((next: ItemStackOverride[]) => set('itemStackOverrides', next), [set])
  const hasItemOverrides = itemStackOverrides.length > 0
  const [itemCatalog, setItemCatalog] = useState<typeof import('./itemStackCatalog')>()
  useEffect(() => {
    if (itemCatalog || (!hasItemOverrides && !itemStackModalOpen)) return
    let active = true
    void import('./itemStackCatalog').then(catalog => {
      if (active) setItemCatalog(catalog)
    }).catch(error => {
      if (!active) return
      if (itemStackModalOpen) {
        setItemStackModalOpen(false)
        messageApi.error('物品目录加载失败，请重新打开物品覆盖')
      }
      console.error('加载物品目录失败', error)
    })
    return () => { active = false }
  }, [hasItemOverrides, itemCatalog, itemStackModalOpen, messageApi])
  const existingModIds = useMemo(() => new Set(mods.map((mod) => mod.id)), [mods])
  const selectedCatalogModIds = useMemo(
    () => new Set(selectedCatalogMods.map((mod) => mod.id)),
    [selectedCatalogMods],
  )
  const selectableCatalogMods = modCatalog.items.filter((mod) => !existingModIds.has(mod.id))
  const selectedOnCurrentPage = selectableCatalogMods.filter((mod) => selectedCatalogModIds.has(mod.id)).length
  const allCurrentPageSelected = selectableCatalogMods.length > 0
    && selectedOnCurrentPage === selectableCatalogMods.length

  const handleExternalLinkClick = (event: MouseEvent<HTMLElement>, url: string) => {
    event.preventDefault()
    void openExternalLink(url).catch((error) => {
      void messageApi.error(`无法打开外部链接：${String(error)}`)
    })
  }

  useEffect(() => {
    if (modDialog !== 'catalog') return
    const requestId = ++modRequestSequence.current
    let cancelled = false
    setModCatalogLoading(true)
    setModCatalogError('')
    const timer = window.setTimeout(() => {
      void searchCurseForgeMods(
        modSearch.trim(),
        (modSearchPage - 1) * CURSEFORGE_PAGE_SIZE,
        CURSEFORGE_PAGE_SIZE,
      ).then((result) => {
        if (cancelled || requestId !== modRequestSequence.current) return
        setModCatalog(result)
      }).catch((error) => {
        if (cancelled || requestId !== modRequestSequence.current) return
        setModCatalog(EMPTY_CURSEFORGE_RESULT)
        setModCatalogError(String(error))
      }).finally(() => {
        if (!cancelled && requestId === modRequestSequence.current) setModCatalogLoading(false)
      })
    }, modSearch.trim() ? 350 : 0)

    return () => {
      cancelled = true
      window.clearTimeout(timer)
    }
  }, [modDialog, modCatalogReload, modSearch, modSearchPage])

  const openItemStackModal = () => {
    setItemStackModalOpen(true)
  }

  const openModModal = () => {
    setModSearch('')
    setModSearchPage(1)
    setModCatalog(EMPTY_CURSEFORGE_RESULT)
    setModCatalogError('')
    setSelectedCatalogMods([])
    setModDialog(curseforgeApiKeyConfigured ? 'catalog' : 'manual')
  }

  const closeModModal = () => {
    modRequestSequence.current += 1
    setModDialog(null)
  }

  const toggleCatalogMod = (item: CurseForgeModSummary) => {
    if (existingModIds.has(item.id)) return
    setSelectedCatalogMods((current) => current.some((mod) => mod.id === item.id)
      ? current.filter((mod) => mod.id !== item.id)
      : [...current, item])
  }

  const toggleCurrentCatalogPage = () => {
    const currentPageIds = new Set(selectableCatalogMods.map((mod) => mod.id))
    if (allCurrentPageSelected) {
      setSelectedCatalogMods((current) => current.filter((mod) => !currentPageIds.has(mod.id)))
      return
    }
    setSelectedCatalogMods((current) => {
      const selectedIds = new Set(current.map((mod) => mod.id))
      return [...current, ...selectableCatalogMods.filter((mod) => !selectedIds.has(mod.id))]
    })
  }

  const addMods = (items: Pick<ModItem, 'id' | 'name' | 'version' | 'size'>[]) => {
    const additions: ModItem[] = items
      .filter((item) => !existingModIds.has(item.id))
      .map((item) => ({
        id: item.id,
        name: item.name,
        version: item.version,
        size: item.size,
        enabled: true,
      }))
    if (additions.length === 0) return
    onModsChange([...mods, ...additions])
    closeModModal()
  }

  const moveMod = (index: number, direction: -1 | 1) => {
    const target = index + direction
    if (target < 0 || target >= mods.length) return
    const next = [...mods]
    ;[next[index], next[target]] = [next[target], next[index]]
    onModsChange(next)
  }


  const renderBasicTab = (fields: IniControls) => (
    <>
      <SectionCard title="实例资料" icon={<SettingOutlined />}>
        <Field label="实例名称" tip="游戏内显示的服务器名称，对应 [SessionSettings] SessionName" wide>
          <Input aria-label="实例名称" value={config.sessionName} onChange={e => set('sessionName', e.target.value)} />
        </Field>
        <Field label="地图" tip="下次启动时使用所选地图。自定义地图需在 MOD 设置中启用相应模组。" wide>
          <ServerMapSelect value={selection} onChange={map => onDetailsChange({ map })} />
        </Field>
        <Field label="实例目录" tip="手动输入后按回车或移开焦点即可保存。服务端程序和存档需自行迁移。" wide>
          <HostDirectoryInput commitOnBlur purpose="instance" value={installPath} onChange={installPath => onDetailsChange({ installPath })} />
          {installPath.trim() !== instance.installPath && <Text type="secondary">保存后配置将写入新目录。原有程序和存档留在原目录。</Text>}
        </Field>
        <Field label="备注" wide>
          <Input.TextArea aria-label="备注" rows={2} maxLength={120} value={details.description ?? instance.description} onChange={e => onDetailsChange({ description: e.target.value })} />
        </Field>
        {instance.status === 'running' && (mapCode !== instance.mapCode || installPath.trim() !== instance.installPath) && (
          <Text type="secondary">地图和目录修改将自动保存，停服后写入新配置。点击「重启」可切换并启动。</Text>
        )}
      </SectionCard>
      <SectionCard title="网络与远程管理" icon={<ApartmentOutlined />}>
        {fields['网络与远程管理']}
        <div className="field-pair">
          <Field label="游戏端口" tip="[SessionSettings] Port"><NumberField value={config.gamePort} min={1024} max={65535} onChange={(v) => set('gamePort', v)} /></Field>
          <Field label="RCON 端口"><NumberField value={config.rconPort} min={1024} max={65535} onChange={(v) => set('rconPort', v)} /></Field>
        </div>
        <Field label="RCON 远程控制" tip="管理器通过 RCON 查询在线玩家、保存世界和停止服务端"><Switch checked disabled /></Field>
        <Field label="加入服务器密码" tip="ServerPassword，玩家加入时需要输入的密码"><Input.Password value={config.serverPassword} onChange={(e) => set('serverPassword', e.target.value)} placeholder="留空表示无密码" /></Field>
        <Field label="管理员密码" tip="必填，管理器使用此密码进行 RCON 身份验证"><Input.Password value={config.adminPassword} status={config.adminPassword.trim() ? undefined : 'error'} onChange={(e) => set('adminPassword', e.target.value)} placeholder="必填" /></Field>
        <Field label="观察者密码"><Input.Password value={config.spectatorPassword} onChange={(e) => set('spectatorPassword', e.target.value)} placeholder="留空表示不启用" /></Field>
        <Field label="集群 ID" tip="-clusterid" wide><Input aria-label="集群 ID" value={config.clusterId} onChange={(e) => set('clusterId', e.target.value)} /></Field>
        <Field label="集群共享目录" tip="-ClusterDirOverride 指向同一集群所有实例共用的目录" wide>
          <HostDirectoryInput commitOnBlur purpose="cluster" value={config.clusterDirOverride} onChange={(v) => set('clusterDirOverride', v)} />
        </Field>
        {commonField('crossTransfer')}
      </SectionCard>

      <SectionCard title="游戏规则与倍率" icon={<SafetyCertificateOutlined />}>
        {fields['游戏规则与倍率']}
        <div className="field-pair">
          {commonField('pve')}
          {commonField('maxPlayers')}
        </div>
        {commonField('difficulty')}
        <div className="field-pair">
          {commonField('xpMultiplier')}
          {commonField('tamingSpeed')}
        </div>
        {commonField('harvestAmount')}
        {commonField('harvestHealthMultiplier')}
        {commonField('hardcore')}
        {commonField('disableFriendlyFire')}
        {commonField('disableFriendlyFirePvP')}
        {commonField('enablePvPGamma')}
        {commonField('allowHitMarkers')}
        {commonField('thirdPerson')}
        {commonField('crosshair')}
        {commonField('showMapPlayer')}
        {commonField('flyerCarry')}
      </SectionCard>

      <SectionCard title="登录公告" icon={<SettingOutlined />} note="GameUserSettings.ini · MessageOfTheDay">
        {fields['登录公告']}
      </SectionCard>

      <SectionCard title="聊天与玩家体验" icon={<SafetyCertificateOutlined />} note="ServerSettings / Game.ini">
        {fields['聊天与玩家体验']}
        {commonField('globalVoiceChat')}
        {commonField('proximityChat')}
        {commonField('showPlayerJoinNotifications')}
        {commonField('showFloatingDamageText')}
        {commonField('serverForceNoHud')}
        {commonField('allowHideDamageSourceFromLogs')}
        {commonField('preventSpawnAnimations')}
        {commonField('disablePhotoMode')}
        {commonField('photoModeRangeLimit', config.disablePhotoMode)}
      </SectionCard>

      <SectionCard title="伤害、抗性与生存消耗" icon={<SafetyCertificateOutlined />} note="GameUserSettings.ini">
        {commonField('playerDamageMultiplier')}
        {commonField('playerResistanceMultiplier')}
        {commonField('dinoDamageMultiplier')}
        {commonField('dinoResistanceMultiplier')}
        {commonField('tamedDinoDamageMultiplier')}
        {commonField('tamedDinoResistanceMultiplier')}
        {commonField('playerFoodDrainMultiplier')}
        {commonField('playerWaterDrainMultiplier')}
        {commonField('playerStaminaDrainMultiplier')}
        {commonField('dinoFoodDrainMultiplier')}
        {commonField('dinoStaminaDrainMultiplier')}
        {commonField('playerHealthRecoveryMultiplier')}
        {commonField('dinoHealthRecoveryMultiplier')}
        {commonField('oxygenSwimSpeedStatMultiplier')}
      </SectionCard>

      <SectionCard title="资源、物品与战利品" icon={<CloudSyncOutlined />} note="常用倍率">
        {fields['资源、物品与战利品']}
        {commonField('resourceNoReplenishRadiusPlayers')}
        {commonField('resourceNoReplenishRadiusStructures')}
        {commonField('cropGrowthSpeedMultiplier')}
        {commonField('cropDecaySpeedMultiplier')}
        {commonField('supplyCrateLootQualityMultiplier')}
        {commonField('fishingLootQualityMultiplier')}
        {commonField('fuelConsumptionIntervalMultiplier')}
        {commonField('clampItemSpoilingTimes')}
        {commonField('clampResourceHarvestDamage')}
        {commonField('randomSupplyCratePoints')}
        {commonField('itemStackSizeMultiplier')}
        {commonField('globalSpoilingTimeMultiplier')}
        {commonField('globalItemDecompositionTimeMultiplier')}
        {commonField('globalCorpseDecompositionTimeMultiplier')}
      </SectionCard>

      <SectionCard title="物品单独叠加覆盖" icon={<CodeOutlined />} note="Game.ini">
        <div className="item-stack-toolbar item-stack-toolbar--summary">
          <div className="item-stack-toolbar__summary">
            <Text strong>已配置 {itemStackOverrides.length} 条物品覆盖</Text>
            <span>在子窗口中集中搜索、添加与编辑 ConfigOverrideItemMaxQuantity。</span>
          </div>
          <Button type="primary" icon={<PlusOutlined />} onClick={openItemStackModal}>管理物品覆盖</Button>
        </div>
        {itemStackOverrides.length === 0 ? (
          <Empty image={Empty.PRESENTED_IMAGE_SIMPLE} description="尚未添加单物品叠加覆盖，点击“管理物品覆盖”在子窗口中添加" />
        ) : (
          <div className="item-stack-summary">
            {itemStackOverrides.slice(0, 5).map((override, index) => {
              const selectedItem = itemCatalog?.stackableItemsByClass.get(override.itemClassString)
              const selectedItemLabel = selectedItem && itemCatalog ? itemCatalog.getItemStackItemLabel(selectedItem, language)
                : override.itemClassString || itemCatalog?.itemStackLanguageText[language].unselectedItem || '…'

              return (
                <Tag key={(override.itemClassString || 'empty') + '-' + index} color={override.itemClassString ? 'cyan' : 'default'}>
                  {selectedItemLabel} · {Math.max(1, Math.trunc(override.maxItemQuantity || 1))}
                </Tag>
              )
            })}
            {itemStackOverrides.length > 5 && <Tag color="blue">+{itemStackOverrides.length - 5} 条</Tag>}
          </div>
        )}
      </SectionCard>

      <SectionCard title="自动化与维护" icon={<HistoryOutlined />}>
        {commonField('autoRestart')}
        {commonField('restartTime')}
        {commonField('saveInterval')}
        {commonField('backupRetention')}
        {commonField('autoUpdateServer')}
        {commonField('autoUpdateMods')}
        {commonField('restartOnCrash')}
        {commonField('saveOnStop')}
        <Alert type="info" showIcon title="配置会自动保存。运行中的实例需要重启才能使大多数参数生效。" />
      </SectionCard>
    </>
  )

  const renderAdvancedTab = (fields: IniControls) => (
    <>
      <SectionCard title="世界节奏与生态" icon={<CloudSyncOutlined />} note="GameUserSettings.ini">
        <div className="field-pair">
          {commonField('dayCycleSpeed')}
          {commonField('dayTimeSpeed')}
        </div>
        <div className="field-pair">
          {commonField('nightTimeSpeed')}
          {commonField('resourceRespawn')}
        </div>
        {commonField('dinoCount')}
        {commonField('maxTamedDinos')}
        {commonField('destroyWildDinos')}
      </SectionCard>

      <SectionCard title="繁殖与成长" icon={<BugOutlined />} note="Game.ini">
        {commonField('matingInterval')}
        {commonField('matingSpeedMultiplier')}
        <div className="field-pair">
          {commonField('eggHatchSpeed')}
          {commonField('babyMatureSpeed')}
        </div>
        {commonField('cuddleInterval')}
        {commonField('babyFoodConsumption')}
        {commonField('layEggIntervalMultiplier')}
        {commonField('babyCuddleGracePeriodMultiplier')}
        {commonField('babyCuddleLoseImprintQualitySpeedMultiplier')}
        {commonField('babyImprintingStatScaleMultiplier')}
        <Field
          label="单次留痕量（一次满留痕）"
          tip="对应 Game.ini 的 BabyImprintAmountMultiplier；倍率越高，每次留痕增加越多。想一次留痕留满可设为 100，并将留痕互动间隔同步压到 0.01。"
        >
          <Space wrap>
            <NumberField value={config.babyImprintAmountMultiplier} min={0.01} max={100} step={0.1} onChange={(v) => set('babyImprintAmountMultiplier', v)} addonAfter="x" />
            <Button
              size="small"
              onClick={() => {
                set('babyImprintAmountMultiplier', 100)
                set('cuddleInterval', 0.01)
              }}
            >
              设为一次满留痕
            </Button>
          </Space>
        </Field>
        {commonField('allowAnyoneBabyImprintCuddle')}
        {commonField('disableImprintDinoBuff')}
        {commonField('preventMateBoost')}
        {commonField('poopIntervalMultiplier')}
        {commonField('wildDinoFoodDrainMultiplier')}
      </SectionCard>

      <SectionCard title="玩家每级属性成长" icon={<SettingOutlined />} note="Game.ini">
        {fields['玩家每级属性成长']}
      </SectionCard>

      <SectionCard title="经验与制作" icon={<SettingOutlined />} note="Game.ini">
        {fields['经验与制作']}
        {commonField('genericXpMultiplier')}
        {commonField('harvestXpMultiplier')}
        {commonField('killXpMultiplier')}
        {commonField('specialXpMultiplier')}
        {commonField('craftXpMultiplier')}
        {commonField('craftingSkillBonusMultiplier')}
        {commonField('customRecipeEffectivenessMultiplier')}
        {commonField('customRecipeSkillMultiplier')}
        {commonField('allowUnlimitedRespecs')}
        {commonField('showCreativeMode')}
        {commonField('hairGrowthSpeedMultiplier')}
        {commonField('maxFallSpeedMultiplier')}
      </SectionCard>

      <SectionCard title="建筑、部落与衰减" icon={<ApartmentOutlined />} note="Game.ini / ServerSettings">
        {fields['建筑、部落与衰减']}
        <div className="field-pair">
          {commonField('structureLimit')}
          {commonField('platformStructureMultiplier')}
        </div>
        {commonField('platformSaddleBuildAreaBoundsMultiplier')}
        {commonField('structureResistanceMultiplier')}
        {commonField('disablePlacementCollision')}
        {commonField('pveAllowStructuresAtSupplyDrops')}
        {commonField('enableExtraStructurePreventionVolumes')}
        {commonField('maxTribeSize')}
        {commonField('tribeAlliances')}
        {commonField('allowCaveBuildingPvE')}
        {commonField('allowCaveBuildingPvP')}
        {commonField('structureDamageRepairCooldown')}
        {commonField('alwaysAllowStructurePickup')}
        {commonField('structurePickupTimeAfterPlacement', config.alwaysAllowStructurePickup, config.alwaysAllowStructurePickup ? '已开启始终可拾起建筑物，此时间窗口不再生效' : '建筑放置后允许快速拾取的时间窗口')}
        {commonField('structurePickupHoldDuration')}
        {commonField('autoDestroyOldStructuresMultiplier')}
        {commonField('fastDecayUnsnappedCoreStructures')}
        {commonField('limitGeneratorsNum')}
        {commonField('limitGeneratorsRange')}
        {commonField('allowMultipleAttachedC4')}
        {commonField('forceAllStructureLocking')}
        {commonField('disableWirelessCrafting')}
        {commonField('wirelessCraftingRangeOverride', config.disableWirelessCrafting)}
        {commonField('allowCryoFridgeOnSaddle')}
        {commonField('disableCryopodEnemyCheck')}
        {commonField('disableCryopodFridgeRequirement')}
        {commonField('disableCryopodCooldown')}
      </SectionCard>

      <SectionCard title="低温医院" icon={<BugOutlined />} note="GameUserSettings.ini">
        {fields['低温医院']}
      </SectionCard>

      <SectionCard title="生物堆叠检测" icon={<BugOutlined />} note="按 INI 文件分别编辑">
        {fields['生物堆叠检测']}
      </SectionCard>

      <SectionCard title="生物、飞行与冷冻舱" icon={<BugOutlined />} note="GameUserSettings.ini / Game.ini / 启动参数">
        {fields['生物、飞行与冷冻舱']}
        {commonField('allowSpeedLeveling')}
        {commonField('allowFlyerSpeedLeveling')}
        {commonField('forceAllowCaveFlyers')}
        {commonField('allowFlyingStaminaRecovery')}
        {commonField('raidDinoFoodDrainMultiplier')}
        {commonField('allowRaidDinoFeeding')}
        {commonField('maxPersonalTamedDinos')}
        {commonField('maxTamedDinosSoftTameLimit')}
        {commonField('maxTamedDinosSoftTameLimitCountdown')}
        {commonField('destroyTamesOverSoftTameLimit')}
        {commonField('useDinoLevelUpAnimations')}
      </SectionCard>

      <SectionCard title="玩家、疾病与部落" icon={<SafetyCertificateOutlined />} note="服务器规则">
        {fields['玩家、疾病与部落']}
        {commonField('enableIdlePlayerKick')}
        {commonField('kickIdlePlayersPeriod')}
        {commonField('enableDiseases')}
        {commonField('nonPermanentDiseases')}
        {commonField('tribeNameChangeCooldown')}
        {commonField('maxAlliancesPerTribe')}
        {commonField('maxTribesPerAlliance')}
      </SectionCard>

      <SectionCard title="离线保护与衰减" icon={<HistoryOutlined />} note="ServerSettings">
        {fields['离线保护与衰减']}
        {commonField('preventOfflinePvP')}
        {commonField('preventOfflinePvPInterval', !config.preventOfflinePvP)}
        {commonField('pveStructureDecay')}
        {commonField('pveDinoDecay')}
        {commonField('pveDinoDecayPeriodMultiplier', !config.pveDinoDecay)}
        {commonField('pvpDinoDecay')}
      </SectionCard>

      <SectionCard title="准入与跨服传输" icon={<SafetyCertificateOutlined />} note="集群安全">
        {fields['准入与跨服传输']}
        {commonField('whitelist')}
        {commonField('exclusiveJoin')}
        <div className="transfer-grid">
          <Text type="secondary">下载限制（进入本服）</Text>
          <Checkbox checked={config.preventDownloadItems} onChange={(e) => set('preventDownloadItems', e.target.checked)}>禁止物品</Checkbox>
          <Checkbox checked={config.preventDownloadDinos} onChange={(e) => set('preventDownloadDinos', e.target.checked)}>禁止恐龙</Checkbox>
          <Checkbox checked={config.preventDownloadSurvivors} onChange={(e) => set('preventDownloadSurvivors', e.target.checked)}>禁止角色</Checkbox>
          <Text type="secondary">上传限制（离开本服）</Text>
          <Checkbox checked={config.preventUploadItems} onChange={(e) => set('preventUploadItems', e.target.checked)}>禁止物品</Checkbox>
          <Checkbox checked={config.preventUploadDinos} onChange={(e) => set('preventUploadDinos', e.target.checked)}>禁止恐龙</Checkbox>
          <Checkbox checked={config.preventUploadSurvivors} onChange={(e) => set('preventUploadSurvivors', e.target.checked)}>禁止角色</Checkbox>
        </div>
        {commonField('noTributeDownloads')}
        {commonField('minimumDinoReuploadInterval')}
        {commonField('tributeCharacterExpirationSeconds')}
        {commonField('tributeDinoExpirationSeconds')}
        {commonField('tributeItemExpirationSeconds')}
        {commonField('maxTributeDinos')}
        {commonField('maxTributeItems')}
        {commonField('noTransferFromFiltering')}
        <Alert type="warning" showIcon title="跨服集群应统一 Cluster ID，并显式设置上传/下载规则。" />
      </SectionCard>

      {(isAberration || isLostColony || fields['地图专属']) && (
        <SectionCard sectionKey="地图专属" title={`${mapName} 专属设置`} icon={<SettingOutlined />} note="仅当前地图生效">
          {fields['地图专属']}
          {isAberration && (
            <Field label="允许下载非原生生物" tip="CrossARKAllowForeignDinoDownloads；仅 Aberration 的原生生物限制使用">
              <Switch checked={config.crossArkAllowForeignDinoDownloads} onChange={(v) => set('crossArkAllowForeignDinoDownloads', v)} />
            </Field>
          )}
          {isLostColony && <>
            <Field label="限制每部落地堡"><Switch checked={config.limitBunkersPerTribe} onChange={(v) => set('limitBunkersPerTribe', v)} /></Field>
            <Field label="每部落地堡上限"><NumberField value={config.limitBunkersPerTribeNum} min={0} max={100} onChange={(v) => set('limitBunkersPerTribeNum', v)} /></Field>
            <Field label="地堡允许建于限制区"><Switch checked={config.allowBunkersInPreventionZones} onChange={(v) => set('allowBunkersInPreventionZones', v)} /></Field>
            <Field label="允许在地堡内骑乘"><Switch checked={config.allowRidingDinosInsideBunkers} onChange={(v) => set('allowRidingDinosInsideBunkers', v)} /></Field>
            <Field label="地堡模块允许露出地面"><Switch checked={config.allowBunkerModulesAboveGround} onChange={(v) => set('allowBunkerModulesAboveGround', v)} /></Field>
            <Field label="允许地堡内生物 AI"><Switch checked={config.allowDinoAIInsideBunkers} onChange={(v) => set('allowDinoAIInsideBunkers', v)} /></Field>
            <Field label="模块允许建于限制区"><Switch checked={config.allowBunkerModulesInPreventionZones} onChange={(v) => set('allowBunkerModulesInPreventionZones', v)} /></Field>
            <Field label="地堡最小间距"><NumberField value={config.minDistanceBetweenBunkers} min={0} max={100000} step={100} onChange={(v) => set('minDistanceBetweenBunkers', v)} /></Field>
            <Field label="敌方进入血量阈值"><NumberField value={config.enemyAccessBunkerHPThreshold} min={0} max={1} step={0.05} onChange={(v) => set('enemyAccessBunkerHPThreshold', v)} /></Field>
            <Field label="低血量伤害倍率"><NumberField value={config.bunkerUnderHPThresholdDmgMultiplier} min={0} max={10} step={0.05} onChange={(v) => set('bunkerUnderHPThresholdDmgMultiplier', v)} addonAfter="x" /></Field>
          </>}
        </SectionCard>
      )}
    </>
  )

  const launchArgs = useMemo(() => [
    `-port=${config.gamePort}`,
    `-WinLiveMaxPlayers=${config.maxPlayers}`,
    config.multiHomeEnabled && !/(?:^|\s)-multihome(?:=|\s|$)/i.test(config.customLaunchArgs) && '-MULTIHOME',
    config.useAllCores && '-USEALLAVAILABLECORES',
    config.noBattlEye && '-NoBattlEye',
    config.noDinos && '-NoDinos',
    config.noWildBabies && '-NoWildBabies',
    config.disableCustomCosmetics && '-DisableCustomCosmetics',
    config.unstasisDinoObstructionCheck && '-UnstasisDinoObstructionCheck',
    config.useServerNetSpeedCheck && '-UseServerNetSpeedCheck',
    config.noSound && '-nosound',
    config.allowFlyerSpeedLeveling && '-AllowFlyerSpeedLeveling',
    config.forceAllowCaveFlyers && '-ForceAllowCaveFlyers',
    config.enableIdlePlayerKick && '-EnableIdlePlayerKick',
    config.preventHibernation && '-preventhibernation',
    config.stasisKeepControllers && '-StasisKeepControllers',
    config.useStructureStasisGrid && '-UseStructureStasisGrid',
    config.alwaysTickDedicatedSkeletalMeshes && '-AlwaysTickDedicatedSkeletalMeshes',
    config.noTransferFromFiltering && '-NoTransferFromFiltering',
    config.gbUsageToForceRestart > 0 && `-GBUsageToForceRestart=${config.gbUsageToForceRestart}`,
    config.serverPlatform && `-ServerPlatform=${config.serverPlatform}`,
    config.activeEvent && `-ActiveEvent=${config.activeEvent}`,
    config.clusterId?.trim() && `-clusterid=${config.clusterId.trim()}`,
    config.clusterId?.trim() && config.clusterDirOverride?.trim() && `-ClusterDirOverride="${config.clusterDirOverride.trim()}"`,
    config.useDynamicConfig && '-UseDynamicConfig',
    config.useDynamicConfig && config.customDynamicConfigUrl && `-CustomDynamicConfigUrl="${config.customDynamicConfigUrl}"`,
    config.serverGameLog && '-servergamelog',
    config.serverGameLogIncludeTribe && '-servergamelogincludetribelogs',
    config.serverGameLogIncludeTribe && '-ServerRCONOutputTribeLogs',
    config.destroyWildDinos && '-ForceRespawnDinos',
    (config.whitelist || config.exclusiveJoin) && '-exclusivejoin',
    config.customLaunchArgs,
  ].filter(Boolean).join(' '), [config])

  const customArgTokens = useMemo(() => launchArgumentTokens(config.customLaunchArgs), [config.customLaunchArgs])
  const useStore = hasLaunchFlag(customArgTokens, useStoreFlag)
  const setStorageFlag = (flag: string, enabled: boolean) =>
    set('customLaunchArgs', setPlayerStorageFlag(customArgTokens, flag, enabled))

  const renderPerformanceTab = () => (
    <>
      <SectionCard title="进程资源调度" icon={<ThunderboltOutlined />} note="管理器级设置">
        {commonField('processPriority')}
        <Field label="CPU 核心亲和性" tip="自动或填写核心编号，例如 0-7"><Input value={config.cpuAffinity} onChange={(e) => set('cpuAffinity', e.target.value)} /></Field>
        {commonField('memoryWarningGb')}
        {commonField('useAllCores')}
        {commonField('noBattlEye')}
        <Alert type="info" showIcon title="资源阈值由管理器监控，不会写入 ARK 的 INI 文件。" />
      </SectionCard>

      <SectionCard title="网络与 RCON 调优" icon={<CloudSyncOutlined />} note="谨慎修改">
        {commonField('networkTickRate')}
        {commonField('maxClientRate')}
        {commonField('rconBufferSize')}
        <div className="resource-meter">
          <div><span>CPU 预算</span><span>62%</span></div><Progress percent={62} showInfo={false} strokeColor="#00b8ff" railColor="#10273a" />
          <div><span>内存预算</span><span>13.6 / {config.memoryWarningGb} GB</span></div><Progress percent={Math.round(13.6 / config.memoryWarningGb * 100)} showInfo={false} strokeColor="#18cf7a" railColor="#10273a" />
        </div>
      </SectionCard>

      <SectionCard title="存档与世界内存" icon={<HistoryOutlined />} note="稳定性优先">
        <Field label="新保存方式（人物随地图保存）" tip="-usestore 从地图 .ark 读取并保存人物。接管旧服时请沿用原存储方式，修改后重启实例生效。">
          <Switch aria-label="新保存方式（人物随地图保存）" checked={useStore} onChange={v => setStorageFlag(useStoreFlag, v)} />
        </Field>
        <Field label="跨服传送时备份人物" tip="-BackupTransferPlayerDatas 在使用新保存方式时，额外保存传送人物的备份。">
          <Switch aria-label="跨服传送时备份人物" disabled={!useStore} checked={useStore && hasLaunchFlag(customArgTokens, transferBackupFlag)} onChange={v => setStorageFlag(transferBackupFlag, v)} />
        </Field>
        <Field label="保存间隔"><NumberField value={config.saveInterval} min={5} max={120} onChange={(v) => set('saveInterval', v)} addonAfter="分钟" /></Field>
        {commonField('compressBackups')}
        {commonField('snapshotBeforeRestart')}
        {commonField('preventHibernation')}
        {commonField('stasisKeepControllers')}
      </SectionCard>

      <SectionCard title="平台、事件与动态配置" icon={<SettingOutlined />} note="ASA 启动参数">
        {commonField('serverPlatform')}
        {commonField('activeEvent')}
        {commonField('gbUsageToForceRestart')}
        {commonField('useStructureStasisGrid')}
        {commonField('alwaysTickDedicatedSkeletalMeshes')}
        {commonField('useDynamicConfig')}
        {config.useDynamicConfig && <Field label="动态配置 URL" wide><Input value={config.customDynamicConfigUrl} onChange={(e) => set('customDynamicConfigUrl', e.target.value)} placeholder="https://example.com/dynamicconfig.ini" /></Field>}
      </SectionCard>

      <SectionCard title="服务端启动行为" icon={<ThunderboltOutlined />} note="ASA 启动参数">
        {commonField('noDinos')}
        {commonField('noWildBabies')}
        {commonField('disableCustomCosmetics')}
        {commonField('unstasisDinoObstructionCheck')}
        {commonField('useServerNetSpeedCheck')}
        {commonField('noSound')}
      </SectionCard>

      <SectionCard title="启动参数预览" icon={<CodeOutlined />} note="实时生成">
        <Field label="自定义存档目录名" tip="AltSaveDirectoryName，留空使用默认存档位置"><Input value={config.altSaveDirectoryName ?? ''} onChange={(e) => set('altSaveDirectoryName', e.target.value)} /></Field>
        <Field label="额外启动参数" wide><Input.TextArea rows={3} value={config.customLaunchArgs} onChange={(e) => set('customLaunchArgs', e.target.value)} /></Field>
        <div className="code-preview">
          <span>ArkAscendedServer.exe {mapCode}</span>
          <span>?listen?SessionName={encodeURIComponent(config.sessionName)}?RCONPort={config.rconPort}{config.altSaveDirectoryName && `?AltSaveDirectoryName=${encodeURIComponent(config.altSaveDirectoryName)}`}</span>
          <span>{launchArgs}</span>
        </div>
        <Alert type="warning" showIcon title="性能参数没有通用最优值。禁用冬眠等选项可能显著提高资源占用。" />
      </SectionCard>

      <SectionCard title="高级自定义 INI" icon={<CodeOutlined />} note="保留未结构化配置">
        <Field label="ServerSettings 自定义项" tip="写入 GameUserSettings.ini 的 [ServerSettings]；每行只填 Key=Value，不要填写 section。与表单托管键冲突时以表单设置为准。" wide>
          <Input.TextArea rows={4} value={config.customServerSettings} onChange={(e) => set('customServerSettings', e.target.value)} placeholder={'Key=Value\nAnotherKey=Value'} />
        </Field>
        <Field label="ShooterGameMode 自定义项" tip="写入 Game.ini 的 [/Script/ShooterGame.ShooterGameMode]；每行只填 Key=Value，不要填写 section。与表单托管键冲突时以表单设置为准。" wide>
          <Input.TextArea rows={4} value={config.customGameIniSettings} onChange={(e) => set('customGameIniSettings', e.target.value)} placeholder={'Key=Value\nAnotherKey=Value'} />
        </Field>
        <Field label="IpNetDriver 自定义项" tip="写入 Engine.ini 的 [/Script/OnlineSubsystemUtils.IpNetDriver]；每行只填 Key=Value，不要填写 section。与表单托管键冲突时以表单设置为准。" wide>
          <Input.TextArea rows={4} value={config.customEngineIniSettings} onChange={(e) => set('customEngineIniSettings', e.target.value)} placeholder={'Key=Value\nAnotherKey=Value'} />
        </Field>
      </SectionCard>
    </>
  )

  const renderModsTab = () => (
    <>
      <SectionCard title="MOD 加载列表" icon={<BugOutlined />} note={`已启用 ${mods.filter((m) => m.enabled).length} / ${mods.length}`}>
        <div className="mod-toolbar">
          <div className="mod-toolbar__actions">
            <Button type="primary" icon={<PlusOutlined />} onClick={openModModal}>添加 MOD</Button>
            <Button loading={checkingMods} icon={<ReloadOutlined />} onClick={onCheckModUpdates}>检查更新</Button>
          </div>
          <Text type="secondary">按列表顺序加载，靠上的 MOD 优先加载</Text>
        </div>
        {mods.length === 0 ? <Empty image={Empty.PRESENTED_IMAGE_SIMPLE} description="尚未添加 MOD" /> : (
          <div className="mod-list">
            {mods.map((item, index) => (
              <div className="mod-item" key={item.id}>
                <div className="mod-item__main">
                  <span className="mod-order">#{String(index + 1).padStart(2, '0')}</span>
                  <div className="mod-name"><strong>{item.name}</strong><span>CurseForge ID · {item.id}</span></div>
                  <Switch size="small" checked={item.enabled} onChange={(enabled) => onModsChange(mods.map((mod) => mod.id === item.id ? { ...mod, enabled } : mod))} />
                </div>
                <div className="mod-item__meta">
                  <span>版本 {item.version}</span>
                  {item.updateAvailable && <Tag color="orange">可更新</Tag>}
                  <span>{item.size}</span>
                  <div className="mod-item__actions">
                    <Tooltip title="上移"><Button type="text" size="small" icon={<ArrowUpOutlined />} disabled={index === 0} onClick={() => moveMod(index, -1)} /></Tooltip>
                    <Tooltip title="下移"><Button type="text" size="small" icon={<ArrowDownOutlined />} disabled={index === mods.length - 1} onClick={() => moveMod(index, 1)} /></Tooltip>
                    <Tooltip title="移除"><Button type="text" danger size="small" icon={<DeleteOutlined />} onClick={() => onModsChange(mods.filter((mod) => mod.id !== item.id))} /></Tooltip>
                  </div>
                </div>
              </div>
            ))}
          </div>
        )}
      </SectionCard>
      <SectionCard title="自动更新策略" icon={<CloudSyncOutlined />}>
        <Field label="启动前检查更新"><Switch checked={config.autoUpdateMods} onChange={(v) => set('autoUpdateMods', v)} /></Field>
        <Field label="有更新时自动下载"><Switch checked={config.autoUpdateMods} onChange={(v) => set('autoUpdateMods', v)} /></Field>
        <Field label="运行中仅通知"><Switch defaultChecked /></Field>
      </SectionCard>
      <SectionCard title="生成的 ActiveMods" icon={<CodeOutlined />} note="GameUserSettings.ini">
        <div className="code-preview code-preview--single">ActiveMods={getActiveModIds(mapCode, mods).join(',') || '(未启用 MOD)'}</div>
        {serverMapsByCode.get(mapCode)?.requiredMod && <Paragraph>地图所需 MOD {serverMapsByCode.get(mapCode)?.requiredMod} 随实例启动加载。</Paragraph>}
        <Paragraph type="secondary">ASA 使用 CurseForge MOD ID。管理器保存时会按当前顺序写入 <code>[ServerSettings]</code>。</Paragraph>
      </SectionCard>
    </>
  )

  const renderLogsTab = (fields: IniControls) => (
    <>
      <SectionCard title="服务端日志参数" icon={<FileSearchOutlined />} note="启动参数">
        {fields['服务端日志参数']}
        {commonField('serverGameLog')}
        {commonField('serverGameLogIncludeTribe')}
        {commonField('adminLogging')}
        {commonField('chatLogging')}
      </SectionCard>
      <SectionCard title="轮转与保留" icon={<HistoryOutlined />} note="管理器级设置">
        {commonField('logLevel')}
        {commonField('rotateSizeMb')}
        {commonField('logRetentionDays')}
        <Field label="日志目录" wide><Input value={config.logPath} onChange={(e) => set('logPath', e.target.value)} suffix={<FolderOpenOutlined />} /></Field>
      </SectionCard>
    </>
  )

  function getTabs(searching: boolean): ConfigTab[] {
    const fields = renderIniFieldGroups(iniGroups, config, onConfigChange, searching)
    return [
      { key: 'basic', label: '基础设置', render: () => renderBasicTab(fields) },
      { key: 'advanced', label: '高级设置', render: () => renderAdvancedTab(fields) },
      { key: 'performance', label: '性能设置', render: renderPerformanceTab },
      { key: 'mods', label: 'MOD 设置', className: 'mod-layout', render: renderModsTab },
      { key: 'logs', label: '日志参数', className: 'log-settings-layout', render: () => renderLogsTab(fields) },
    ]
  }

  return (
    <div className="config-panel">
      {contextHolder}
      <div className="config-panel__title">
        <div className="config-title-text"><span className="ark-mark">✣</span><span>实例配置编辑</span><span className="config-title-separator">/</span><strong>{instance.name}</strong><span>·</span><span>{getInstanceMapDisplay(instance, language).name}</span></div>
        <Space>
          <Tag color={statusMeta(instance.status).color}>
            {statusMeta(instance.status).text}
          </Tag>
        </Space>
      </div>
      <SearchableConfigTabs getTabs={getTabs} navigation={navigation} />
      <div className="panel-footer-actions">
        {saveError && (
          <div role="alert" className="config-save-error">
            <Text type="danger">{saveError}</Text>
            <Space size={4}>
              <Button size="small" onClick={onRetry}>{conflict ? '保留本地修改' : '重试'}</Button>
              <Button size="small" onClick={onReload}>{conflict ? '加载另一端配置' : '放弃修改'}</Button>
            </Space>
          </div>
        )}
        <div className="panel-footer-actions__buttons">
          <DirectoryReload key={instance.id} instance={{ map, mapCode, installPath }} config={config} baseline={baseline} mods={mods} savedMods={savedMods} onAdopt={onAdopt} disabled={actionsDisabled || !!saveError}/>
          <span role="status" className="config-save-status">{saveStatus}</span>
          <Button type="primary" icon={<ReloadOutlined />} loading={restarting} disabled={actionsDisabled || !!saveError} onClick={onRestart}>重启</Button>
        </div>
      </div>

      {itemStackModalOpen && (
        <Modal
          title="物品单独叠加覆盖" open centered width={1120} maskClosable={false}
          className="item-stack-modal" loading={!itemCatalog} onCancel={() => setItemStackModalOpen(false)}
          footer={<Button type="primary" onClick={() => setItemStackModalOpen(false)}>完成</Button>}
        >
          {itemCatalog && (
            <ItemStackOverrideEditor
              catalog={itemCatalog} language={language} overrides={itemStackOverrides}
              onChange={updateItemOverrides}
            />
          )}
        </Modal>
      )}
      {modDialog === 'manual' && (
        <ManualModDialog
          existingIds={existingModIds}
          onAdd={ids => addMods(ids.map(id => ({
            id,
            name: `MOD ${id}`,
            version: '等待检测',
            size: '未知大小',
          })))}
          onCancel={closeModModal}
        />
      )}
      <Modal
        className="curseforge-mod-dialog"
        centered
        destroyOnHidden
        open={modDialog === 'catalog'}
        title={(
          <div className="curseforge-mod-dialog__title">
            <BugOutlined />
            <span>添加 CurseForge MOD</span>
            <Tag color="blue">ARK: Survival Ascended</Tag>
          </div>
        )}
        width={860}
        onCancel={closeModModal}
        footer={[
          <Button key="cancel" onClick={closeModModal}>取消</Button>,
          <Button
            key="add"
            type="primary"
            icon={<PlusOutlined />}
            disabled={selectedCatalogMods.length === 0}
            onClick={() => addMods(selectedCatalogMods)}
          >
            添加 {selectedCatalogMods.length > 0 ? `${selectedCatalogMods.length} 个 MOD` : '所选 MOD'}
          </Button>,
        ]}
      >
        <div className="curseforge-mod-dialog__body">
          <Input
            allowClear
            autoFocus
            aria-label="搜索 CurseForge MOD"
            size="large"
            prefix={<SearchOutlined />}
            placeholder="搜索 MOD 名称或关键词"
            value={modSearch}
            onChange={(event) => {
              setModSearch(event.target.value)
              setModSearchPage(1)
            }}
          />

          <div className="curseforge-mod-dialog__toolbar">
            <Checkbox
              checked={allCurrentPageSelected}
              disabled={selectableCatalogMods.length === 0}
              indeterminate={selectedOnCurrentPage > 0 && !allCurrentPageSelected}
              onChange={toggleCurrentCatalogPage}
            >
              选择当前页
            </Checkbox>
            <Text type="secondary">
              已选 {selectedCatalogMods.length} 个 · 共 {modCatalog.totalCount.toLocaleString('zh-CN')} 个结果
            </Text>
          </div>

          <div className="curseforge-mod-dialog__results" aria-busy={modCatalogLoading}>
            {modCatalogError ? (
              <Alert
                showIcon
                type="error"
                message="无法加载 CurseForge 官方 MOD"
                description={modCatalogError}
                action={<Button size="small" onClick={() => setModCatalogReload((value) => value + 1)}>重试</Button>}
              />
            ) : modCatalogLoading && modCatalog.items.length === 0 ? (
              <div className="curseforge-mod-dialog__loading"><Spin /><Text type="secondary">正在获取官方 MOD 数据</Text></div>
            ) : modCatalog.items.length === 0 ? (
              <Empty image={Empty.PRESENTED_IMAGE_SIMPLE} description={modSearch.trim() ? '没有找到匹配的 MOD' : '官方目录暂无可用 MOD'} />
            ) : (
              <div className="curseforge-catalog-list" role="list">
                {modCatalog.items.map((item) => {
                  const alreadyAdded = existingModIds.has(item.id)
                  const selected = selectedCatalogModIds.has(item.id)
                  return (
                    <div
                      className={`curseforge-catalog-item${selected ? ' curseforge-catalog-item--selected' : ''}${alreadyAdded ? ' curseforge-catalog-item--disabled' : ''}`}
                      key={item.id}
                      role="listitem"
                    >
                      <Checkbox
                        aria-label={`选择 ${item.name}`}
                        checked={alreadyAdded || selected}
                        disabled={alreadyAdded}
                        onChange={() => toggleCatalogMod(item)}
                      />
                      <Avatar
                        className="curseforge-catalog-item__image"
                        shape="square"
                        size={52}
                        src={item.thumbnailUrl ?? undefined}
                        icon={<BugOutlined />}
                      />
                      <div className="curseforge-catalog-item__content">
                        <div className="curseforge-catalog-item__heading">
                          <strong title={item.name}>{item.name}</strong>
                          {alreadyAdded && <Tag>已添加</Tag>}
                        </div>
                        <p title={item.summary}>{item.summary || '暂无简介'}</p>
                        <div className="curseforge-catalog-item__meta">
                          <span>{item.author}</span>
                          <span>ID {item.id}</span>
                          <span>{formatDownloadCount(item.downloadCount)} 次下载</span>
                          <span>更新于 {formatModDate(item.dateModified)}</span>
                        </div>
                      </div>
                      <div className="curseforge-catalog-item__release">
                        <strong title={item.version}>{item.version}</strong>
                        <span>{item.size}</span>
                        <Tooltip title="在 CurseForge 查看">
                          <Button
                            aria-label={`在 CurseForge 查看 ${item.name}`}
                            type="text"
                            size="small"
                            icon={<LinkOutlined />}
                            href={item.websiteUrl}
                            target="_blank"
                            onClick={(event) => handleExternalLinkClick(event, item.websiteUrl)}
                          />
                        </Tooltip>
                      </div>
                    </div>
                  )
                })}
              </div>
            )}
            {modCatalogLoading && modCatalog.items.length > 0 && (
              <div className="curseforge-mod-dialog__loading-overlay"><Spin size="small" /></div>
            )}
          </div>

          {modCatalog.totalCount > CURSEFORGE_PAGE_SIZE && !modCatalogError && (
            <Pagination
              align="center"
              current={modSearchPage}
              pageSize={CURSEFORGE_PAGE_SIZE}
              showSizeChanger={false}
              total={Math.min(modCatalog.totalCount, 10_000)}
              onChange={setModSearchPage}
            />
          )}
        </div>
      </Modal>
    </div>
  )
})
