import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { EllipsisOutlined, LinkOutlined, ReloadOutlined, SearchOutlined, UploadOutlined } from '@ant-design/icons'
import { Alert, Button, Dropdown, Input, Modal, Segmented, Select, Space, Table, Tag, Tooltip, Typography, message } from 'antd'
import type { ColumnsType } from 'antd/es/table'
import { open } from '@tauri-apps/plugin-dialog'
import { comparePluginVersions, groupPlugins, type ApiPluginAction, type ApiPluginResource, type PluginGroup } from './apiPlugins'
import { batchManageApiPlugin, listApiPluginCatalog, listInstalledApiPlugins, manageApiPlugin, type BatchOutcome } from './backendApi'
import BatchResults from './BatchResults'
import { isInstanceInactive } from './appShell'
import { openExternalLink } from './externalLinks'
import { isTauriRuntime } from './runtime'
import type { ServerInstance } from './types'

type Inventory = Awaited<ReturnType<typeof listInstalledApiPlugins>>
type StatusFilter = 'all' | 'installed' | 'missing'
type PriceFilter = 'all' | 'free' | 'paid'

async function readWebZip(file: File): Promise<string> {
  if (!/\.zip$/i.test(file.name)) throw new Error('请选择 ZIP 安装包')
  if (file.size > 11 * 1024 * 1024) throw new Error('Web 导入支持最大 11 MiB 的 ZIP，更大的安装包请在桌面端导入。')
  return new Promise((resolve, reject) => {
    const reader = new FileReader()
    reader.onload = () => resolve(String(reader.result).split(',')[1])
    reader.onerror = () => reject(new Error('无法读取所选 ZIP 文件'))
    reader.readAsDataURL(file)
  })
}

export default function ApiPluginManager({ instances, batch = false, onClose }: {
  instances: ServerInstance[]
  batch?: boolean
  onClose: () => void
}) {
  const [ids] = useState(() => instances.map(item => item.id))
  const [inventories, setInventories] = useState(new Map<string, Inventory>())
  const [errors, setErrors] = useState(new Map<string, string>())
  const [outcomes, setOutcomes] = useState<BatchOutcome[]>([])
  const instance = instances[0]
  const inventory = inventories.get(ids[0])
  const inventoryError = errors.get(ids[0])
  const [resources, setResources] = useState<ApiPluginResource[]>([])
  const [catalogWarning, setCatalogWarning] = useState('')
  const [installError, setInstallError] = useState<{ resourceId: number; detail: string } | null>(null)
  const [loadingLocal, setLoadingLocal] = useState(true)
  const [loadingCatalog, setLoadingCatalog] = useState(true)
  const [busy, setBusy] = useState<string | null>(null)
  const [search, setSearch] = useState('')
  const [status, setStatus] = useState<StatusFilter>('all')
  const [price, setPrice] = useState<PriceFilter>('all')
  const [page, setPage] = useState(1)
  const [association, setAssociation] = useState<PluginGroup | null>(null)
  const [resourceId, setResourceId] = useState<number>()
  const [messageApi, context] = message.useMessage()
  const [modal, modalContext] = Modal.useModal()
  const picker = useRef<HTMLInputElement>(null)
  const importTarget = useRef<PluginGroup | undefined>(undefined)
  const localRequest = useRef(0)
  const catalogRequest = useRef(0)

  const loadLocal = useCallback(async () => {
    const request = ++localRequest.current
    setLoadingLocal(true)
    const results = await Promise.allSettled(ids.map(listInstalledApiPlugins))
    if (request !== localRequest.current) return
    const data = new Map<string, Inventory>()
    const failures = new Map<string, string>()
    results.forEach((result, i) => {
      if (result.status === 'fulfilled') data.set(ids[i], result.value)
      else failures.set(ids[i], result.reason instanceof Error ? result.reason.message : String(result.reason))
    })
    setInventories(data)
    setErrors(failures)
    setLoadingLocal(false)
  }, [ids])

  const loadCatalog = useCallback(async (refresh: boolean) => {
    const request = ++catalogRequest.current
    setLoadingCatalog(true)
    try {
      const data = await listApiPluginCatalog(refresh)
      if (request === catalogRequest.current) { setResources(data.items); setCatalogWarning(data.warning ?? '') }
    } catch (error) {
      if (request === catalogRequest.current) setCatalogWarning(String(error))
    } finally {
      if (request === catalogRequest.current) setLoadingCatalog(false)
    }
  }, [])

  useEffect(() => {
    void loadLocal()
    void loadCatalog(false)
    return () => { localRequest.current++; catalogRequest.current++ }
  }, [loadLocal, loadCatalog])

  const rows = useMemo(() => groupPlugins(resources, inventories), [resources, inventories])
  function unavailable(item: ServerInstance) {
    if (errors.has(item.id)) return errors.get(item.id)
    if (!inventories.get(item.id)?.apiReady) return '请先部署或更新 ASA Server API'
    if (!isInstanceInactive(item.status)) return '请先停止实例'
  }
  const available = instances.filter(item => !unavailable(item))
  const query = search.trim().toLowerCase()
  const filtered = rows.filter(({ locals, resource }) => {
    if (status === 'installed' && !locals.size || status === 'missing' && locals.size >= inventories.size) return false
    if (price !== 'all' && (!resource || resource.paid !== (price === 'paid'))) return false
    return !query || [resource?.name, resource?.author, ...[...locals.values()].flatMap(local => [local.name, local.folder])]
      .some(value => value?.toLowerCase().includes(query))
  })
  const canChange = Boolean(available.length && !loadingLocal && !busy)

  function plan(kind: ApiPluginAction['kind'], row?: PluginGroup) {
    const skipped: BatchOutcome[] = []
    const targets: { instanceId: string; folder?: string }[] = []
    for (const item of instances) {
      const local = row?.locals.get(item.id)
      let reason = unavailable(item)
      if (!reason && (kind === 'uninstall' || kind === 'associate') && !local) reason = '未安装'
      if (!reason && kind === 'download' && local) {
        const version = comparePluginVersions(local.version, row?.resource?.latestVersion)
        if (version === 'same') reason = '已是最新版本'
        if (version === 'ahead') reason = '本地版本较新'
      }
      if (reason) skipped.push({ instanceId: item.id, ok: false, skipped: true, message: reason })
      else targets.push({ instanceId: item.id, folder: local?.folder })
    }
    return { targets, skipped }
  }

  async function run(action: ApiPluginAction, row?: PluginGroup) {
    setBusy(row?.key ?? 'import')
    setInstallError(null)
    setOutcomes([])
    try {
      if (batch) {
        const { targets, skipped } = plan(action.kind, row)
        const results = targets.length ? await batchManageApiPlugin(targets, action) : []
        setOutcomes([...results, ...skipped])
      } else {
        messageApi.success(await manageApiPlugin(instance.id, action))
      }
      await loadLocal()
      return true
    } catch (error) {
      if (action.kind === 'download') setInstallError({ resourceId: action.resourceId, detail: String(error) })
      else messageApi.error(String(error), 7)
      return false
    } finally { setBusy(null) }
  }

  function importPackage(row?: PluginGroup) {
    importTarget.current = row
    if (!isTauriRuntime()) { picker.current?.click(); return }
    void open({ title: '选择 ASA API 插件安装包', multiple: false, filters: [{ name: '插件 ZIP 安装包', extensions: ['zip'] }] })
      .then(path => {
        if (typeof path === 'string') return run({ kind: 'import', resourceId: row?.resource?.id, folder: row?.local?.folder, source: { desktopPath: path } }, row)
      }).catch(error => messageApi.error(String(error)))
  }

  function openResource(resource: ApiPluginResource) {
    void openExternalLink(resource.url).catch(error => messageApi.error(String(error)))
  }

  function uninstall(row: PluginGroup) {
    const folder = row.local!.folder
    const { targets } = plan('uninstall', row)
    const names = new Map(instances.map(item => [item.id, item.name]))
    modal.confirm({
      title: `从 ${targets.length} 台实例卸载 ${row.resource?.name ?? folder}？`,
      content: <>
        将删除下列插件目录及其中的配置和数据。
        <div className="batch-results__list themed-scrollbar">
          {targets.map(target => <div key={target.instanceId}>{names.get(target.instanceId)} · {target.folder}</div>)}
        </div>
      </>,
      okText: '卸载', okButtonProps: { danger: true }, cancelText: '取消',
      onOk: () => run({ kind: 'uninstall', folder }, row),
    })
  }

  const columns: ColumnsType<PluginGroup> = [
    { title: '插件', key: 'name', render: (_, { resource, local }) => (
      <div className="api-plugin-name">
        {resource ? <Tooltip title={resource.description || undefined} placement="topLeft">
          <button type="button" className="api-plugin-link" onClick={() => openResource(resource)}>{resource.name}</button>
        </Tooltip> : <strong>{local?.name}</strong>}
        <Typography.Text type="secondary" ellipsis title={local?.folder ?? resource?.author}>{local?.folder ?? resource?.author}</Typography.Text>
      </div>
    ) },
    { title: '状态', width: batch ? 132 : 106, render: (_, { local, resource, locals }) => {
      if (!inventories.size) return <Typography.Text type="secondary">待检测</Typography.Text>
      if (!local) return <Typography.Text type="secondary">未安装</Typography.Text>
      if (batch) {
        const versions = [...locals.values()].map(plugin => comparePluginVersions(plugin.version, resource?.latestVersion))
        const updates = versions.filter(version => version === 'update').length
        const allCurrent = versions.every(version => version === 'same' || version === 'ahead')
        const complete = locals.size === instances.length
        const label = complete && versions.every(version => version === 'same') ? '已是最新'
          : complete && allCurrent ? '无需更新' : '已装'
        return <Tooltip title={instances.map(item => {
          const installed = locals.get(item.id)
          return <div key={item.id}>{item.name} · {installed ? `${installed.folder} ${installed.version ?? '版本未知'}` : inventories.has(item.id) ? '未安装' : '未知'}</div>
        })}>
          <span className="api-plugin-status">
            <Tag color={updates ? 'warning' : complete ? 'success' : 'processing'}>{label} {locals.size}/{instances.length}</Tag>
            {updates > 0 && <Typography.Text type="warning">{updates} 台可更新</Typography.Text>}
            {!updates && resource?.latestVersion && !allCurrent && <Typography.Text type="secondary">版本待核对</Typography.Text>}
          </span>
        </Tooltip>
      }
      const version = comparePluginVersions(local.version, resource?.latestVersion)
      return <Space orientation="vertical" size={2}><Tag color="success">已安装</Tag>
        {version === 'update' && <Typography.Text type="warning">可更新</Typography.Text>}
        {version === 'ahead' && <Typography.Text type="secondary">本地版本较新</Typography.Text>}
        {version === 'different' && <Typography.Text type="secondary">版本不同</Typography.Text>}
      </Space>
    } },
    { title: '价格', width: 106, render: (_, { resource }) => resource
      ? <Tag color={resource.paid ? 'gold' : 'cyan'}>{resource.paid ? ['收费', resource.price].filter(Boolean).join(' · ') : '免费'}</Tag>
      : <Typography.Text type="secondary">未知</Typography.Text> },
    { title: '当前版本', width: 90, render: (_, { locals }) => {
      const versions = new Set([...locals.values()].map(local => local.version || '未识别'))
      return versions.size > 1 ? '多个版本' : [...versions][0] ?? '—'
    } },
    { title: '最新版本', width: 90, render: (_, { resource }) => resource ? (resource.latestVersion || '未公布') : loadingCatalog ? '查询中' : catalogWarning ? '暂不可用' : '未匹配' },
    { title: '操作', width: 204, render: (_, row) => {
      const { resource, local } = row
      const version = comparePluginVersions(local?.version, resource?.latestVersion)
      const targets = batch ? plan('download', row).targets : []
      const downloadLabel = batch ? !available.length ? '分发' : targets.length
        ? `${targets.every(target => target.folder) ? '更新' : '分发'} ${targets.length} 台` : '无需更新'
        : !local ? '安装' : version === 'same' ? '已最新' : version === 'ahead' ? '使用官网版' : '更新'
      const canEditLocal = canChange && available.some(item => row.locals.has(item.id))
      return <Space size={4} wrap>
        {resource?.paid
          ? <Button size="small" type="link" onClick={() => openResource(resource)}>{local ? '官网获取' : '官网购买'}</Button>
          : resource && <Button size="small" disabled={!canChange || (batch ? !targets.length : version === 'same')} loading={busy === row.key}
              onClick={() => void run({ kind: 'download', resourceId: resource.id, folder: local?.folder }, row)}>
              {downloadLabel}
            </Button>}
        {(resource?.paid || !resource) && <Button size="small" disabled={!canChange} onClick={() => importPackage(row)}>导入 ZIP</Button>}
        {local && <Button size="small" type="text" danger disabled={!canEditLocal} onClick={() => uninstall(row)}>卸载</Button>}
        <Dropdown trigger={['click']} menu={{ items: [
          ...(!resource?.paid && resource ? [{ key: 'import', label: local ? '从 ZIP 更新' : '从 ZIP 安装', icon: <UploadOutlined />, disabled: !canChange }] : []),
          ...(local ? [{ key: 'associate', label: '关联官网资源', icon: <LinkOutlined />, disabled: !canEditLocal || !resources.length }] : []),
          ...(resource ? [{ key: 'site', label: '打开资源官网', icon: <LinkOutlined /> }] : []),
        ], onClick: ({ key }) => {
          if (key === 'import') importPackage(row)
          if (key === 'site' && resource) openResource(resource)
          if (key === 'associate') { setResourceId(undefined); setAssociation(row) }
        } }}><Button size="small" type="text" icon={<EllipsisOutlined />} aria-label={`${resource?.name ?? local?.name} 更多操作`} /></Dropdown>
      </Space>
    } },
  ]
  const failedRow = installError && rows.find(row => row.resource?.id === installError.resourceId)
  return <Modal open centered width={1060} footer={null} title={batch ? `批量管理 API 插件 · ${instances.length} 台` : `API 插件管理 · ${instance.name}`} onCancel={onClose}
    closable={!busy} mask={{ closable: !busy }} keyboard={!busy}>
    {context}{modalContext}
    <div className="api-plugin-manager themed-scrollbar">
      {catalogWarning && <Alert type="warning" showIcon title="官网目录暂时无法刷新" description={catalogWarning} />}
      {batch && <div className="batch-targets themed-scrollbar">
        {instances.map(item => {
          const reason = unavailable(item)
          return <Tag key={item.id} color={loadingLocal ? 'default' : reason ? 'warning' : 'success'}>
            {item.name}{!loadingLocal && reason && ` · ${reason}`}
          </Tag>
        })}
      </div>}
      {batch && !loadingLocal && <Typography.Text type="secondary">
        可分发 {available.length} 台。官网分发会跳过版本相同或更高的实例。导入 ZIP 会安装或更新同名插件，保留各实例的配置和数据，下次启动生效。
      </Typography.Text>}
      {outcomes.length > 0 && <BatchResults instances={instances} outcomes={outcomes} />}
      {!batch && inventoryError && <Alert type="error" showIcon title="无法读取实例插件目录" description={inventoryError} />}
      {installError && failedRow?.resource && <Alert type="error" showIcon closable onClose={() => setInstallError(null)}
        title={`${failedRow.resource.name} 安装或更新未完成`} description={installError.detail}
        action={<Space wrap><Button size="small" onClick={() => openResource(failedRow.resource!)}>打开官网</Button>
          <Button size="small" disabled={!canChange} onClick={() => importPackage(failedRow)}>导入 ZIP</Button></Space>} />}
      {!batch && (inventory && !inventory.apiReady
        ? <Alert type="warning" showIcon title="ASA Server API 安装不完整，请在实例的更多菜单中更新 API 后再管理插件。" />
        : !isInstanceInactive(instance.status) && <Alert type="info" showIcon title="当前可浏览插件。安装、更新和卸载前请先停止此实例。" />)}
      <div className="api-plugin-toolbar">
        <Input allowClear prefix={<SearchOutlined />} aria-label="搜索插件" placeholder="搜索插件名称、作者或目录" value={search}
          onChange={e => { setSearch(e.target.value); setPage(1) }} />
        <Segmented<StatusFilter> value={status} options={[{ label: '全部', value: 'all' }, { label: '已安装', value: 'installed' }, { label: batch ? '有实例未安装' : '未安装', value: 'missing' }]}
          onChange={v => { setStatus(v); setPage(1) }} />
        <Select<PriceFilter> aria-label="筛选价格" value={price} popupMatchSelectWidth={false}
          options={[{ label: '全部价格', value: 'all' }, { label: '免费', value: 'free' }, { label: '收费', value: 'paid' }]}
          onChange={v => { setPrice(v); setPage(1) }} />
        <Button type={batch ? 'primary' : 'default'} icon={<UploadOutlined />} disabled={!canChange} loading={busy === 'import'}
          onClick={() => importPackage()}>{batch ? '导入 ZIP 并分发' : '导入 ZIP'}</Button>
        <Button icon={<ReloadOutlined />} loading={loadingLocal || loadingCatalog} disabled={Boolean(busy)}
          onClick={() => { void loadLocal(); void loadCatalog(true) }}>刷新</Button>
      </div>
      <Table<PluginGroup> rowKey="key" columns={columns} dataSource={filtered} size="small" tableLayout="fixed" scroll={{ x: 820 }}
        loading={!inventories.size && loadingLocal} locale={{ emptyText: loadingCatalog ? '正在读取 ASA 插件目录…' : '没有符合条件的插件' }}
        pagination={{ current: Math.min(page, Math.max(1, Math.ceil(filtered.length / 8))), pageSize: 8, showSizeChanger: false, onChange: setPage }} />
      <Typography.Text type="secondary" role="status">
        {batch ? `已读取 ${inventories.size} 台实例` : inventory ? `本实例已安装 ${inventory.plugins.length} 个插件` : loadingLocal ? '正在扫描本地插件…' : '本地状态未知'}
        {' · '}{loadingCatalog ? '正在读取官网目录…' : resources.length ? `官网目录 ${resources.length} 项` : '官网目录暂不可用'}
      </Typography.Text>
    </div>
    <input ref={picker} type="file" accept=".zip" hidden onChange={event => {
      const file = event.currentTarget.files?.[0]
      event.currentTarget.value = ''
      const row = importTarget.current
      if (file) void readWebZip(file).then(zipBase64 => run({ kind: 'import', resourceId: row?.resource?.id, folder: row?.local?.folder, source: { zipBase64 } }, row))
        .catch(error => messageApi.error(String(error)))
    }} />
    {association?.local && <Modal open title={`为 ${association.local.folder} 关联官网资源`} okText="关联" cancelText="取消"
      okButtonProps={{ disabled: !resourceId || !canChange }} confirmLoading={Boolean(busy)} onCancel={() => setAssociation(null)}
      onOk={async () => {
        if (resourceId && await run({ kind: 'associate', resourceId, folder: association.local!.folder }, association)) setAssociation(null)
      }}>
      {batch && <div className="batch-targets themed-scrollbar">
        {plan('associate', association).targets.map(target => <Tag key={target.instanceId}>
          {instances.find(item => item.id === target.instanceId)?.name} · {target.folder}
        </Tag>)}
      </div>}
      <Select aria-label="选择官网资源" className="api-plugin-associate" showSearch={{ optionFilterProp: 'label' }}
        placeholder="搜索对应的官网插件" value={resourceId} onChange={setResourceId}
        options={rows.filter(r => r.resource && available.every(({ id }) =>
          !association.locals.has(id) || !r.locals.get(id)?.resourceId || r.locals.get(id)?.folder === association.locals.get(id)?.folder
        )).map(r => ({ value: r.resource!.id, label: r.resource!.name }))} />
    </Modal>}
  </Modal>
}
