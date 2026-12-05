import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { EllipsisOutlined, LinkOutlined, ReloadOutlined, SearchOutlined, UploadOutlined } from '@ant-design/icons'
import { Alert, Button, Dropdown, Input, Modal, Segmented, Select, Space, Table, Tag, Tooltip, Typography, message } from 'antd'
import type { ColumnsType } from 'antd/es/table'
import { open } from '@tauri-apps/plugin-dialog'
import { comparePluginVersions, pluginRows, type ApiPluginAction, type ApiPluginResource, type ApiPluginRow } from './apiPlugins'
import { listApiPluginCatalog, listInstalledApiPlugins, manageApiPlugin } from './backendApi'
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

export default function ApiPluginManager({ instance, onClose }: { instance: ServerInstance; onClose: () => void }) {
  const [inventory, setInventory] = useState<Inventory | null>(null)
  const [resources, setResources] = useState<ApiPluginResource[]>([])
  const [inventoryError, setInventoryError] = useState('')
  const [catalogWarning, setCatalogWarning] = useState('')
  const [installError, setInstallError] = useState<{ resourceId: number; detail: string } | null>(null)
  const [loadingLocal, setLoadingLocal] = useState(true)
  const [loadingCatalog, setLoadingCatalog] = useState(true)
  const [busy, setBusy] = useState<string | null>(null)
  const [search, setSearch] = useState('')
  const [status, setStatus] = useState<StatusFilter>('all')
  const [price, setPrice] = useState<PriceFilter>('all')
  const [page, setPage] = useState(1)
  const [association, setAssociation] = useState<ApiPluginRow | null>(null)
  const [resourceId, setResourceId] = useState<number>()
  const [messageApi, context] = message.useMessage()
  const [modal, modalContext] = Modal.useModal()
  const picker = useRef<HTMLInputElement>(null)
  const importTarget = useRef<ApiPluginRow | undefined>(undefined)
  const localRequest = useRef(0)
  const catalogRequest = useRef(0)

  const loadLocal = useCallback(async () => {
    const request = ++localRequest.current
    setLoadingLocal(true)
    try {
      const data = await listInstalledApiPlugins(instance.id)
      if (request === localRequest.current) { setInventory(data); setInventoryError('') }
    } catch (error) {
      if (request === localRequest.current) { setInventory(null); setInventoryError(String(error)) }
    } finally {
      if (request === localRequest.current) setLoadingLocal(false)
    }
  }, [instance.id])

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

  const rows = useMemo(() => pluginRows(resources, inventory?.plugins ?? []), [resources, inventory])
  const query = search.trim().toLowerCase()
  const filtered = rows.filter(({ local, resource }) => {
    if (status === 'installed' && !local || status === 'missing' && (local || !inventory)) return false
    if (price !== 'all' && (!resource || resource.paid !== (price === 'paid'))) return false
    return !query || [resource?.name, resource?.author, local?.name, local?.folder].some(value => value?.toLowerCase().includes(query))
  })
  const canChange = Boolean(inventory?.apiReady && !loadingLocal && isInstanceInactive(instance.status) && !busy)

  async function run(action: ApiPluginAction, key: string) {
    setBusy(key)
    setInstallError(null)
    try {
      const result = await manageApiPlugin(instance.id, action)
      messageApi.success(result)
      await loadLocal()
      return true
    } catch (error) {
      if (action.kind === 'download') setInstallError({ resourceId: action.resourceId, detail: String(error) })
      else messageApi.error(String(error), 7)
      return false
    } finally { setBusy(null) }
  }

  function importPackage(row?: ApiPluginRow) {
    importTarget.current = row
    if (!isTauriRuntime()) { picker.current?.click(); return }
    void open({ title: '选择 ASA API 插件安装包', multiple: false, filters: [{ name: '插件 ZIP 安装包', extensions: ['zip'] }] })
      .then(path => {
        if (typeof path === 'string') return run({ kind: 'import', resourceId: row?.resource?.id, folder: row?.local?.folder, source: { desktopPath: path } }, row?.key ?? 'import')
      }).catch(error => messageApi.error(String(error)))
  }

  function openResource(resource: ApiPluginResource) {
    void openExternalLink(resource.url).catch(error => messageApi.error(String(error)))
  }

  function uninstall(row: ApiPluginRow) {
    const folder = row.local!.folder
    modal.confirm({
      title: `卸载 ${folder}？`,
      content: `将从「${instance.name}」移除该插件目录及其中的配置和数据。`,
      okText: '卸载', okButtonProps: { danger: true }, cancelText: '取消',
      onOk: () => run({ kind: 'uninstall', folder }, row.key),
    })
  }

  const columns: ColumnsType<ApiPluginRow> = [
    { title: '插件', key: 'name', render: (_, { resource, local }) => (
      <div className="api-plugin-name">
        {resource ? <Tooltip title={resource.description || undefined} placement="topLeft">
          <button type="button" className="api-plugin-link" onClick={() => openResource(resource)}>{resource.name}</button>
        </Tooltip> : <strong>{local?.name}</strong>}
        <Typography.Text type="secondary" ellipsis title={local?.folder ?? resource?.author}>{local?.folder ?? resource?.author}</Typography.Text>
      </div>
    ) },
    { title: '状态', width: 106, render: (_, { local, resource }) => {
      const version = comparePluginVersions(local?.version, resource?.latestVersion)
      if (!inventory) return <Typography.Text type="secondary">待检测</Typography.Text>
      if (!local) return <Typography.Text type="secondary">未安装</Typography.Text>
      return <Space orientation="vertical" size={2}><Tag color="success">已安装</Tag>
        {version === 'update' && <Typography.Text type="warning">可更新</Typography.Text>}
        {version === 'ahead' && <Typography.Text type="secondary">本地版本较新</Typography.Text>}
        {version === 'different' && <Typography.Text type="secondary">版本不同</Typography.Text>}
      </Space>
    } },
    { title: '价格', width: 106, render: (_, { resource }) => resource
      ? <Tag color={resource.paid ? 'gold' : 'cyan'}>{resource.paid ? ['收费', resource.price].filter(Boolean).join(' · ') : '免费'}</Tag>
      : <Typography.Text type="secondary">未知</Typography.Text> },
    { title: '当前版本', width: 90, render: (_, { local }) => local ? (local.version || '未识别') : '—' },
    { title: '最新版本', width: 90, render: (_, { resource }) => resource ? (resource.latestVersion || '未公布') : loadingCatalog ? '查询中' : catalogWarning ? '暂不可用' : '未匹配' },
    { title: '操作', width: 204, render: (_, row) => {
      const { resource, local } = row
      const version = comparePluginVersions(local?.version, resource?.latestVersion)
      const downloadLabel = !local ? '安装' : version === 'same' ? '已最新' : version === 'ahead' ? '使用官网版' : '更新'
      return <Space size={4} wrap>
        {resource?.paid
          ? <Button size="small" type="link" onClick={() => openResource(resource)}>{local ? '官网获取' : '官网购买'}</Button>
          : resource && <Button size="small" disabled={!canChange || version === 'same'} loading={busy === row.key}
              onClick={() => void run({ kind: 'download', resourceId: resource.id, folder: local?.folder }, row.key)}>
              {downloadLabel}
            </Button>}
        {(resource?.paid || !resource) && <Button size="small" disabled={!canChange} onClick={() => importPackage(row)}>导入 ZIP</Button>}
        {local && <Button size="small" type="text" danger disabled={!canChange} onClick={() => uninstall(row)}>卸载</Button>}
        <Dropdown trigger={['click']} menu={{ items: [
          ...(!resource?.paid && resource ? [{ key: 'import', label: local ? '从 ZIP 更新' : '从 ZIP 安装', icon: <UploadOutlined />, disabled: !canChange }] : []),
          ...(local ? [{ key: 'associate', label: '关联官网资源', icon: <LinkOutlined />, disabled: !canChange || !resources.length }] : []),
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
  return <Modal open width={1060} footer={null} title={`API 插件管理 · ${instance.name}`} onCancel={onClose}
    closable={!busy} mask={{ closable: !busy }} keyboard={!busy}>
    {context}{modalContext}
    <div className="api-plugin-manager">
      {catalogWarning && <Alert type="warning" showIcon title="官网目录暂时无法刷新" description={catalogWarning} />}
      {inventoryError && <Alert type="error" showIcon title="无法读取实例插件目录" description={inventoryError} />}
      {installError && failedRow?.resource && <Alert type="error" showIcon closable onClose={() => setInstallError(null)}
        title={`${failedRow.resource.name} 安装或更新未完成`} description={installError.detail}
        action={<Space wrap><Button size="small" onClick={() => openResource(failedRow.resource!)}>打开官网</Button>
          <Button size="small" disabled={!canChange} onClick={() => importPackage(failedRow)}>导入 ZIP</Button></Space>} />}
      {inventory && !inventory.apiReady
        ? <Alert type="warning" showIcon title="ASA Server API 安装不完整，请在实例的更多菜单中更新 API 后再管理插件。" />
        : !isInstanceInactive(instance.status) && <Alert type="info" showIcon title="当前可浏览插件。安装、更新和卸载前请先停止此实例。" />}
      <div className="api-plugin-toolbar">
        <Input allowClear prefix={<SearchOutlined />} aria-label="搜索插件" placeholder="搜索插件名称、作者或目录" value={search}
          onChange={e => { setSearch(e.target.value); setPage(1) }} />
        <Segmented<StatusFilter> value={status} options={[{ label: '全部', value: 'all' }, { label: '已安装', value: 'installed' }, { label: '未安装', value: 'missing' }]}
          onChange={v => { setStatus(v); setPage(1) }} />
        <Select<PriceFilter> aria-label="筛选价格" value={price} popupMatchSelectWidth={false}
          options={[{ label: '全部价格', value: 'all' }, { label: '免费', value: 'free' }, { label: '收费', value: 'paid' }]}
          onChange={v => { setPrice(v); setPage(1) }} />
        <Button icon={<UploadOutlined />} disabled={!canChange} onClick={() => importPackage()}>导入 ZIP</Button>
        <Button icon={<ReloadOutlined />} loading={loadingLocal || loadingCatalog} disabled={Boolean(busy)}
          onClick={() => { void loadLocal(); void loadCatalog(true) }}>刷新</Button>
      </div>
      <Table<ApiPluginRow> rowKey="key" columns={columns} dataSource={filtered} size="small" tableLayout="fixed" scroll={{ x: 820 }}
        loading={!inventory && loadingLocal} locale={{ emptyText: loadingCatalog ? '正在读取 ASA 插件目录…' : '没有符合条件的插件' }}
        pagination={{ current: Math.min(page, Math.max(1, Math.ceil(filtered.length / 8))), pageSize: 8, showSizeChanger: false, onChange: setPage }} />
      <Typography.Text type="secondary" role="status">
        {inventory ? `本实例已安装 ${inventory.plugins.length} 个插件` : loadingLocal ? '正在扫描本地插件…' : '本地状态未知'}
        {' · '}{loadingCatalog ? '正在读取官网目录…' : resources.length ? `官网目录 ${resources.length} 项` : '官网目录暂不可用'}
      </Typography.Text>
    </div>
    <input ref={picker} type="file" accept=".zip" hidden onChange={event => {
      const file = event.currentTarget.files?.[0]
      event.currentTarget.value = ''
      const row = importTarget.current
      if (file) void readWebZip(file).then(zipBase64 => run({ kind: 'import', resourceId: row?.resource?.id, folder: row?.local?.folder, source: { zipBase64 } }, row?.key ?? 'import'))
        .catch(error => messageApi.error(String(error)))
    }} />
    {association?.local && <Modal open title={`为 ${association.local.folder} 关联官网资源`} okText="关联" cancelText="取消"
      okButtonProps={{ disabled: !resourceId || !canChange }} confirmLoading={Boolean(busy)} onCancel={() => setAssociation(null)}
      onOk={async () => {
        if (resourceId && await run({ kind: 'associate', resourceId, folder: association.local!.folder }, association.key)) setAssociation(null)
      }}>
      <Select aria-label="选择官网资源" className="api-plugin-associate" showSearch={{ optionFilterProp: 'label' }}
        placeholder="搜索对应的官网插件" value={resourceId} onChange={setResourceId}
        options={rows.filter(r => r.resource && (!r.local?.resourceId || r.local.folder === association.local!.folder)).map(r => ({ value: r.resource!.id, label: r.resource!.name }))} />
    </Modal>}
  </Modal>
}
